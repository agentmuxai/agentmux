// Copyright 2025-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Slugs and the name-keyed rows (`KEY_NAME`s) an agent's names map to:
//! collision-free slugs, tombstoning a renamed agent's keys, and finding
//! agents by name.

use super::*;

/// One row `agents_matching_name` found (identity M3).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentNameMatch {
    pub id: String,
    pub name: String,
    pub slug: String,
    pub instance_name: String,
}

/// The first of `base`, `base-2`, `base-3`, … that no `db_agents` row holds.
///
/// Shared by `agent_def_insert_local_only` and `instance_create` so the two
/// write paths cannot drift: `db_agents.slug` carries no `UNIQUE` constraint
/// (deliberately — see `migrations.rs`), so uniqueness is only ever as good as
/// the agreement between every path that inserts one. It held in only one of
/// them until #3497 §4.
///
/// Callers must already hold the connection lock — the scan and the INSERT
/// have to be one critical section, or two concurrent inserts race to the
/// same candidate.
///
/// There is deliberately no option to exclude a local row by id. It looks necessary
/// for `instance_create`'s `ON CONFLICT(id) DO UPDATE` path — a row
/// re-resolving its own slug would otherwise collide with itself — but that
/// clause does not assign `slug` at all, so on the conflict path the computed
/// value is discarded and an exclusion could never be observed (ReAgent P2 on
/// #3514). On the insert path the row does not exist yet, so there is nothing
/// to exclude either. If `slug` is ever added to that `DO UPDATE SET`, this
/// becomes real and needs revisiting.
///
/// A slug the shared definitions hold is taken too (`shared`, read before the
/// lock): every other agent's current slug, which may not have reached this
/// channel's row yet, and every former slug, which is never handed out again
/// (`SPEC_FORK_SLUG_MIGRATION_2026_10_22.md` §4). So is a display name another
/// agent was renamed from, by its route (`former_names`): it still addresses
/// that agent. `own_id` is the row being inserted, whose own shared record (a
/// cross-channel backfill) doesn't count.
///
/// `host`, when given, is every other `objects.db` on this host and every
/// live registration (`slug_migration::HostSlugs`): a row only another
/// channel or version holds (an agent from before the shared definitions, a
/// template launch, a copy never published) is taken too. Two agents got one
/// slug in two channels when only this channel's rows were checked.
pub(super) fn resolve_slug_collision(
    conn: &rusqlite::Connection,
    base: &str,
    own_id: &str,
    shared: &SharedSlugs,
    host: Option<&crate::backend::slug_migration::HostSlugs>,
) -> rusqlite::Result<String> {
    let mut candidate = base.to_string();
    let mut n: u32 = 2;
    loop {
        let count: i64 = conn.query_row(
            // Case-insensitive: every per-name key table folds the name, so
            // `Victim` beside `victim` would get victim's keys. Slugs are
            // ASCII (`slug::is_valid_agent_id`), so NOCASE folds all of them.
            // This channel's copy of the former slugs counts too (`former_slugs`).
            "SELECT (SELECT COUNT(*) FROM db_agents WHERE slug = ?1 COLLATE NOCASE)
                  + (SELECT COUNT(*) FROM db_agent_former_slugs WHERE slug = ?1 COLLATE NOCASE)",
            params![candidate],
            |row| row.get(0),
        )?;
        let held = |s: &String| s.eq_ignore_ascii_case(&candidate);
        if count == 0
            && !shared.others(own_id).any(|names| held(&names.slug) || names.former.iter().any(held))
            && !former_display_name_of_another(conn, &candidate.to_lowercase(), own_id)?
            && host.is_none_or(|h| h.holder(&candidate, own_id).is_none())
        {
            return Ok(candidate);
        }
        // Trimmed so the suffixed slug stays a valid agent id (at most 64
        // chars); an over-long one fails every registration.
        let suffix = format!("-{n}");
        let room = agentmux_common::slug::AGENT_ID_MAX_LEN.saturating_sub(suffix.len());
        let stem: String = base.chars().take(room).collect();
        candidate = format!("{}{suffix}", stem.trim_end_matches('-'));
        n += 1;
    }
}

/// Every table keyed to an agent id that a deleted `db_agents` row leaves
/// behind, purged explicitly (docs/specs/SPEC_AGENT_DELETE_2026_09_16.md
/// §5.1). Called with the caller's connection lock already held, inside the
/// same critical section as the `db_agents` DELETE. Returns rows removed.
///
/// Six of these declare `ON DELETE CASCADE` on `db_agents(id)` and do fire
/// on their own — `configure_and_migrate` sets `PRAGMA foreign_keys=ON` on
/// the production connection, contrary to §5.1's premise (and to
/// `managed.rs`'s "only ever set in tests" comment, which is stale for this
/// store). They are listed anyway: the rest carry no FK at all —
/// `db_agent_credentials` and the two signing-key tables hold live secret
/// material, so leaving them behind is a security-hygiene gap, not just
/// clutter — and one obviously-complete list beats two half-lists where a
/// reader has to know which half a new table belongs in to tell whether it
/// was handled.
///
/// **Runs against either physical database.** Four of these
/// (`db_agent_identity_links`, `db_agent_credentials`,
/// `db_agent_native_memory`, `db_agent_native_memory_versions`) are created
/// by BOTH `run_object_schema` and `run_identity_store_schema`, and per
/// `SPEC_IDENTITY_STORE_SPLIT_2026_08_17.md` the identity store holds the
/// live rows — `listrecentsessions` reads links from
/// `identity_store.agent_identity_list_all()`, not from the object store's
/// same-named table. Purging only the object store would leave an agent's
/// real credentials and account links on disk after a delete that promises
/// to remove them. Tables absent from whichever connection this runs on are
/// skipped, so one list serves both.
///
/// `db_work_queue.target_agent` is deliberately absent: releasing work
/// claimed against a deleted agent is a state change, not a row to drop —
/// open question §8.3 of the spec above.
/// Record the lowercased names `id` is known by — the keys its legacy
/// name-keyed signing keys may sit under — in `db_agent_key_tombstones`,
/// before its row is deleted (identity M4a, spec §6.5.4). A template row is
/// skipped: templates are never deleted through here as agents, and their
/// names are shared by design. Idempotent. `shared` adds the slug and former
/// slugs its shared definition holds ([`deleted_agent_key_names`]); with no
/// row (an agent only the shared registry knows, or a retry after the row
/// went) those are the names ([`deleting_row_names`]).
pub(super) fn tombstone_key_names(
    conn: &rusqlite::Connection,
    id: &str,
    shared: &SharedSlugs,
) -> Result<(), StoreError> {
    let Some((slug, name, instance_name)) = deleting_row_names(conn, id)? else {
        return Ok(());
    };
    let now = agentmux_common::time::now_secs();
    // The same names, and the same "another agent may sign under it" rule,
    // as the key purge (M4d-1): a tombstone records a name whose keys were
    // the dead agent's, so it must never be planted against a live agent's
    // (ReAgent on #3633). Folded as the key tables fold (`to_lowercase`);
    // compared in Rust, never with SQLite's ASCII-only `lower()`. Deleting
    // the second "AgentY" must not tombstone the first one's `agenty`
    // (adversarial review of #3571).
    for n in deleted_agent_key_names(conn, id, (&slug, &name, &instance_name), shared)? {
        let n = n.trim().to_string();
        if n.is_empty() || key_name_used_by_another(conn, id, &n, shared)? {
            continue;
        }
        conn.execute(
            "INSERT OR REPLACE INTO db_agent_key_tombstones (name, deleted_uid, deleted_at) VALUES (?1, ?2, ?3)",
            params![n, id, now],
        )?;
    }
    // The names just recorded are also how the dead agent is known in Chat.
    super::super::chat_departed::end_deleted_agents_memberships(conn, Some(id))?;
    Ok(())
}

/// Delete the signing keys filed under every name `id` may have signed as —
/// its jekt HMAC key and its LAN and WAN keypairs, which are keyed by name,
/// not UID. M4a-3 (spec §6.5.4) deleted them under the slug; M4d-1
/// (§6.5.10) also under the display name, `instance_name` and the fallback
/// ids ([`key_names_of`]). Without this a later agent that takes a name is
/// handed the dead agent's keys by `ensure`'s `INSERT OR IGNORE`, and signs
/// as it. Read before the row is deleted; a name another row may sign under
/// ([`key_name_used_by_another`]) is that agent's key and is left alone.
/// Folded as the key tables fold (`to_lowercase`). A template row is
/// skipped, as in [`tombstone_key_names`]. Idempotent.
///
/// W3-S (`SPEC_WAN_JEKT_VERIFICATION_2026_09_24.md` §2.2): agent WAN keys now
/// live in the channel-wide `wan.db`, so the same names are deleted there
/// too — otherwise a new agent of the name would inherit the key across an
/// upgrade. A `wan.db` failure fails the delete rather than being skipped:
/// every statement here is idempotent, so a retry converges, whereas a skipped
/// purge would hand the key to the next agent of that name. Lock order is
/// `objects.db` (held by the caller) → `wan.db`, as `wan_identity.rs`
/// documents. The names include its shared slug and former slugs
/// ([`deleted_agent_key_names`]).
pub(super) fn purge_name_keyed_keys(
    conn: &rusqlite::Connection,
    id: &str,
    wan: Option<&super::super::wan_identity::WanIdentityStore>,
    host: Option<&super::super::host_lan_keys::HostLanKeys>,
    shared: &SharedSlugs,
) -> Result<usize, StoreError> {
    let Some((slug, name, instance_name)) = deleting_row_names(conn, id)? else {
        return Ok(0);
    };
    let mut removed = 0;
    let candidates = deleted_agent_key_names(conn, id, (&slug, &name, &instance_name), shared)?;
    let mut purged_names = Vec::new();
    for key_name in candidates {
        if key_name_used_by_another(conn, id, &key_name, shared)? {
            continue;
        }
        removed += delete_key_rows(conn, &key_name)?;
        purged_names.push(key_name);
    }
    if let Some(wan) = wan {
        removed += wan.agent_keys_delete(&purged_names)?;
        // What was typed or delivered to it is also filed under its own id (the pane's `agentId`), which names no key.
        wan.agent_words_delete(id)?;
    }
    // The host's LAN keys for the dead agent go too, and a failure fails the delete like the WAN purge
    // above: a key left there would be adopted by the next agent of the name. A channel that still has
    // the agent publishes its own key again when it next asks, so this is not a key change for it.
    if let Some(host) = host {
        use super::super::host_lan_keys::HostKeyKind;
        removed += host.forget(HostKeyKind::Name, &purged_names)?;
        removed += host.forget(HostKeyKind::Uid, &[id.to_string()])?;
    }
    if removed > 0 {
        tracing::info!(
            agent = id,
            removed,
            "identity M4d-1: deleted the dead agent's name-keyed signing keys"
        );
    }
    Ok(removed)
}

/// Every name a key row could be filed under for this agent, folded as the
/// key tables fold (`to_lowercase`) — identity M4d-1 (spec §6.5.10). The
/// slug exactly as sent (M4a-3); the display name and `instance_name`,
/// trimmed, as the tombstone records them; and `agent.open`'s fallback id,
/// the display name lowercased with non-alphanumerics made `-` (used when a
/// definition has no slug: `Zed Bot` is keyed `zed-bot`).
pub(super) fn key_names_of(slug: &str, name: &str, instance_name: &str) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    let mut push = |n: String| {
        if !n.trim().is_empty() && !names.contains(&n) {
            names.push(n);
        }
    };
    push(slug.to_lowercase());
    push(name.trim().to_lowercase());
    push(instance_name.trim().to_lowercase());
    // Both fallbacks of the display name and of `instance_name`: an agent
    // renamed after its first launch keeps its launch name there, and that
    // name's fallback may still key its signing material (Codex P1 on #3633).
    for n in [name, instance_name] {
        if !n.trim().is_empty() {
            push(agent_open_fallback_id(n));
            push(frontend_fallback_id(n));
        }
    }
    names
}

/// Every name a deleted agent's keys may be filed under: its row's names
/// ([`key_names_of`]), its former display names, and — P0.4 of
/// `SPEC_FORK_SLUG_MIGRATION_2026_10_22.md` — the slug and every former slug
/// its shared definition holds, since a renamed agent signed under each in
/// turn. Folded as the key tables fold; no duplicates.
pub(super) fn deleted_agent_key_names(
    conn: &rusqlite::Connection,
    id: &str,
    (slug, name, instance_name): (&str, &str, &str),
    shared: &SharedSlugs,
) -> Result<Vec<String>, StoreError> {
    let mut names = key_names_of(slug, name, instance_name);
    let mut push = |n: String| {
        if !n.trim().is_empty() && !names.contains(&n) {
            names.push(n);
        }
    };
    for former in former_names(conn, id)? {
        key_names_of("", &former, "").into_iter().for_each(&mut push);
    }
    if let Some(own) = shared.names(id) {
        std::iter::once(&own.slug).chain(&own.former).for_each(|s| push(s.trim().to_lowercase()));
    }
    // And this channel's copy of its former slugs (`former_slugs`).
    local_former_slugs(conn, id)?.into_iter().for_each(|f| push(f.slug));
    Ok(names)
}

/// The names on `id`'s row, read for its delete before the row goes. `None`
/// for a template, which is never deleted as an agent. A row that isn't
/// there reads as no names, not as nothing to do: the agent may exist only in
/// the shared registry, or an earlier attempt may have deleted the row and
/// failed before retiring the shared record, and the slugs that record holds
/// still need purging and tombstoning (P0.4).
fn deleting_row_names(conn: &rusqlite::Connection, id: &str) -> Result<Option<(String, String, String)>, StoreError> {
    let row = conn.query_row(
        "SELECT is_template, COALESCE(slug, ''), name, COALESCE(instance_name, '') FROM db_agents WHERE id = ?1",
        params![id],
        |r| Ok((r.get::<_, i64>(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
    );
    match row {
        Ok((template, ..)) if template != 0 => Ok(None),
        Ok((_, slug, name, instance_name)) => Ok(Some((slug, name, instance_name))),
        Err(rusqlite::Error::QueryReturnedNoRows) => Ok(Some(Default::default())),
        Err(e) => Err(e.into()),
    }
}

/// `agent.open`'s id for a definition with no slug (`agent_open.rs`).
pub(super) fn agent_open_fallback_id(name: &str) -> String {
    agentmux_common::slug::path_slug(name)
}

/// The frontend's id for a launch with no slug — a template-created agent's
/// first session. ASCII only, one dash per UTF-16 code unit
/// (`agentmux_common::slug::js_ascii_slug`, Codex P1 on #3633).
pub(super) fn frontend_fallback_id(name: &str) -> String {
    agentmux_common::slug::js_ascii_slug(name)
}

/// A fork's name is its `branch_label`, so renaming a fork records the old
/// label too, as `trg_agents_former_name` does for a root's `name`
/// (`migrations.rs`). Applied after `db_agents` and `db_agent_former_names`
/// exist.
pub(in crate::backend::storage) const FORMER_BRANCH_LABEL_TRIGGER: &str = "
    CREATE TRIGGER IF NOT EXISTS trg_agents_former_branch_label
        AFTER UPDATE OF branch_label ON db_agents
        WHEN old.is_template = 0 AND old.branch_label <> new.branch_label
         AND trim(old.branch_label) <> ''
    BEGIN
        INSERT OR IGNORE INTO db_agent_former_names (agent_id, name, recorded_at)
        VALUES (old.id, old.branch_label, CAST(strftime('%s', 'now') AS INTEGER) * 1000);
    END;";

/// Every display / instance name `id` has had before its current ones
/// (`db_agent_former_names`, recorded by trigger on every rename path).
pub(super) fn former_names(conn: &rusqlite::Connection, id: &str) -> Result<Vec<String>, StoreError> {
    let mut stmt = conn.prepare("SELECT name FROM db_agent_former_names WHERE agent_id = ?1")?;
    let rows = stmt.query_map(params![id], |r| r.get::<_, String>(0))?;
    Ok(rows.collect::<Result<Vec<_>, _>>()?)
}

/// Whether another row may sign under `folded`: holds it as its slug, or its
/// display name or `instance_name` gives that fallback id (`agent.open`'s or
/// the frontend's).
/// Any row, whatever its slug: a template-created agent's first session
/// signs under the fallback id although its row has a derived slug (review
/// of #3633), so two same-named agents share that key. Such a key is left.
/// **Templates count**: `agent.open` of a template and template-based
/// continuations sign under the template's slug. Folded as the key tables
/// fold (`to_lowercase`), not SQLite's ASCII-only `lower()`: slugs `Ä` and
/// `ä` share the key filed under `ä` (Codex P2 on #3575).
/// Another agent's shared slug and former slugs count too (`shared`).
pub(super) fn key_name_used_by_another(
    conn: &rusqlite::Connection,
    id: &str,
    folded: &str,
    shared: &SharedSlugs,
) -> Result<bool, StoreError> {
    let names_it = |s: &String| s.trim().to_lowercase() == folded;
    if shared.others(id).any(|n| names_it(&n.slug) || n.former.iter().any(names_it)) {
        return Ok(true);
    }
    let mut stmt =
        conn.prepare("SELECT slug, name, COALESCE(instance_name, '') FROM db_agents WHERE id != ?1")?;
    let rows = stmt.query_map(params![id], |r| {
        Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?))
    })?;
    for row in rows {
        let (slug, name, instance_name) = row?;
        let fallback_of = |n: &str| {
            !n.trim().is_empty() && (agent_open_fallback_id(n) == folded || frontend_fallback_id(n) == folded)
        };
        if slug.to_lowercase() == folded || fallback_of(&name) || fallback_of(&instance_name) {
            return Ok(true);
        }
    }
    // Another agent's former slug, in this channel's copy.
    let other_former: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM db_agent_former_slugs WHERE agent_uid != ?1 AND slug = ?2)",
        params![id, folded],
        |r| r.get(0),
    )?;
    if other_former {
        return Ok(true);
    }
    // A live agent's former names too: its running session may still sign
    // under an earlier name's fallback until it relaunches.
    let mut stmt = conn.prepare("SELECT name FROM db_agent_former_names WHERE agent_id != ?1")?;
    let formers = stmt.query_map(params![id], |r| r.get::<_, String>(0))?;
    for n in formers {
        let n = n?;
        if n.trim().to_lowercase() == folded
            || agent_open_fallback_id(&n) == folded
            || frontend_fallback_id(&n) == folded
        {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Delete one name's rows from the three name-keyed key tables.
pub(super) fn delete_key_rows(conn: &rusqlite::Connection, name: &str) -> Result<usize, StoreError> {
    let mut removed = 0;
    for table in [
        "db_agent_jekt_keys",
        "db_agent_lan_keys",
        "db_agent_wan_keys",
    ] {
        let present = crate::migrations::table_exists(conn, table)?;
        if present {
            // Table names are the constants above, never caller input.
            removed += conn.execute(
                &format!("DELETE FROM {table} WHERE agent_id = ?1"),
                params![name],
            )?;
        }
    }
    Ok(removed)
}

/// Tombstoned names, for tests (M4d is the production reader).
#[cfg(test)]
pub(crate) fn key_tombstones_for_tests(conn: &rusqlite::Connection) -> Vec<(String, String)> {
    let mut stmt = conn
        .prepare("SELECT name, deleted_uid FROM db_agent_key_tombstones ORDER BY name")
        .unwrap();
    stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

impl Store {
    /// The names deleted agents were known by, lowercased as they were
    /// tombstoned before each delete. A fork's automatic number counts them,
    /// so a deleted fork's number is never handed out again, even the
    /// highest one (`suggest_fork_name`).
    pub fn retired_agent_names(&self) -> Result<Vec<String>, StoreError> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare("SELECT name FROM db_agent_key_tombstones")?;
        let names = stmt.query_map([], |r| r.get::<_, String>(0))?.collect::<Result<Vec<_>, _>>()?;
        Ok(names)
    }

    /// The names agent `id` had before its renames. A lineage root's former
    /// names keep its deleted forks' numbers counted after it is renamed
    /// (`suggest_fork_name`).
    pub fn agent_former_names(&self, id: &str) -> Result<Vec<String>, StoreError> {
        let conn = self.conn.lock().unwrap();
        former_names(&conn, id)
    }

    /// The (canonical) slugs of every row whose slug equals `name` trimmed and
    /// folded (identity M4d-3's drift count). New slugs collide
    /// case-insensitively (`resolve_slug_collision`), so only rows from before
    /// that can differ by case alone.
    pub fn agent_slugs_folded(&self, name: &str) -> Result<Vec<String>, StoreError> {
        Ok(self.rows_with_slug_folded(name)?.into_iter().map(|r| r.slug).collect())
    }

    /// Rows whose canonical slug is non-empty and equals `name`, trimmed and
    /// folded in Rust as the key tables fold, never SQLite's ASCII-only lower().
    fn rows_with_slug_folded(&self, name: &str) -> Result<Vec<AgentNameMatch>, StoreError> {
        let folded = name.trim().to_lowercase();
        let shared = self.shared_slugs();
        let conn = self.conn.lock().unwrap();
        let rows = rows_with_canonical_slugs(&conn, "", &shared)?;
        Ok(rows
            .into_iter()
            .filter(|r| !r.slug.is_empty() && r.slug.trim().to_lowercase() == folded)
            .collect())
    }
}

impl Store {
    /// The ids of every row whose (canonical) slug is `name`, trimmed and
    /// folded with Rust's `to_lowercase` (identity M4d-6: which agent this
    /// instance knows by a name a jekt claims).
    pub fn agent_ids_for_slug_folded(&self, name: &str) -> Result<Vec<String>, StoreError> {
        Ok(self.rows_with_slug_folded(name)?.into_iter().map(|r| r.id).collect())
    }
}

impl Store {
    /// The definitions a message's target names: the one whose slug it is,
    /// else every one whose display name routes to it (`agent_route_name`: a
    /// fork "Loap #3" is `Loap-3`, and a root `Claude` may hold the slug
    /// `claude-2`) (#4744), else the one it was renamed from, by a former
    /// slug or display name (`former_name_owner`). Folded like the key tables.
    pub fn agent_defs_for_target(&self, target: &str) -> Result<Vec<AgentDefinition>, StoreError> {
        let fold = |s: &str| s.trim().to_lowercase();
        let target = fold(target);
        let defs = self.agent_def_list()?;
        if let Some(def) = defs.iter().find(|d| fold(&d.slug) == target) {
            return Ok(vec![def.clone()]);
        }
        let by_route: Vec<AgentDefinition> =
            defs.iter().filter(|d| fold(&agentmux_common::slug::agent_route_name(&d.name)) == target).cloned().collect();
        if !by_route.is_empty() {
            return Ok(by_route);
        }
        let Some(owner) = self.former_name_owner(&target)? else {
            return Ok(Vec::new());
        };
        Ok(defs.into_iter().filter(|d| d.id == owner.uid).collect())
    }

    /// The one agent whose current display name routes to `name` ("Naki-2"
    /// or "Naki #2" for "Naki #2", the form agents sign with), in any
    /// channel, for a message's delivery only (#1459): a registry entry is
    /// filed under the slug it runs as, so a message sent to the route form is
    /// looked for under this slug. `None` when a definition holds the name as
    /// its slug (its holder is found by that), when two display names route
    /// to it (logged: never a guess), and for templates and deleted agents.
    /// Asked on every name nothing is registered under, inside the reactive
    /// handler's lock, so it answers from an in-memory index
    /// (`FormerSlugSet::routes`), re-read only when older than `KNOWN_FOR` or
    /// cleared by a write through this store.
    pub fn display_route_owner(&self, name: &str) -> Result<Option<super::FormerSlugOwner>, StoreError> {
        let Some(key) = super::former_names::route_key(name) else {
            return Ok(None);
        };
        let cached = {
            let routes = self.former_slugs.routes.lock().unwrap_or_else(|e| e.into_inner());
            routes
                .as_ref()
                .filter(|(at, _)| at.elapsed() < super::former_slugs::KNOWN_FOR)
                .map(|(_, map)| map.get(&key).cloned())
        };
        let hit = match cached {
            Some(hit) => hit,
            None => {
                self.former_slugs.read();
                let map = display_routes(&self.agent_def_list()?);
                let hit = map.get(&key).cloned();
                *self.former_slugs.routes.lock().unwrap_or_else(|e| e.into_inner()) =
                    Some((std::time::Instant::now(), map));
                hit
            }
        };
        if matches!(hit, Some(None)) {
            tracing::info!(name = %name, "two agents' display names route to this name; not delivering by it");
        }
        Ok(hit.flatten())
    }
}

/// The index behind `Store::display_route_owner`: each current display
/// name's route key to the one agent holding it, `None` for a key two hold,
/// and none for a key some agent holds as its slug. Templates, forgotten
/// agents (`user_hidden`) and agents with no slug are left out;
/// `agent_def_list` holds no deleted agent.
fn display_routes(defs: &[AgentDefinition]) -> std::collections::HashMap<String, Option<super::FormerSlugOwner>> {
    let fold = |s: &str| s.trim().to_lowercase();
    let slugs: std::collections::HashSet<String> = defs.iter().map(|d| fold(&d.slug)).filter(|s| !s.is_empty()).collect();
    let mut map: std::collections::HashMap<String, Option<super::FormerSlugOwner>> = std::collections::HashMap::new();
    for d in defs.iter().filter(|d| d.is_seeded == 0 && d.user_hidden == 0 && !d.slug.trim().is_empty()) {
        let Some(key) = super::former_names::route_key(current_title(d)) else { continue };
        if slugs.contains(&key) {
            continue;
        }
        map.entry(key)
            .and_modify(|owner| *owner = None)
            .or_insert_with(|| Some(super::FormerSlugOwner { uid: d.id.clone(), slug: d.slug.clone() }));
    }
    map
}

/// The title an agent goes by now: a fork's is its `branch_label`, which a
/// rename updates (`renameagentdefinitiontitle`) while `name` keeps the
/// title it was forked with; a root's is its `name`.
fn current_title(d: &AgentDefinition) -> &str {
    if d.parent_id.trim().is_empty() || d.branch_label.trim().is_empty() {
        &d.name
    } else {
        &d.branch_label
    }
}

impl Store {
    /// The title agent `uid` goes by now (a fork's current `branch_label`, else its `name`), or `None` for an agent
    /// with no record. The identity check of a delivery reads it as the pane's own record of its name.
    pub fn current_title_of(&self, uid: &str) -> Option<String> {
        self.agent_def_get(uid).ok().flatten().map(|d| current_title(&d).to_string())
    }
}

#[cfg(test)]
#[path = "unique_slugs_tests.rs"]
mod unique_slugs_tests;
