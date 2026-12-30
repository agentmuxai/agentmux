// Copyright 2025-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Standalone MCP Server primitives (v1 composable model).
//!
//! Agents reference servers via db_agent_mcp_ref. The `config` field stores
//! the full server object JSON (command/args/env for stdio; url/headers for
//! SSE) that gets merged into `.mcp.json` at agent launch.

use std::collections::HashMap;

use rusqlite::params;
use serde::{Deserialize, Serialize};

use super::error::StoreError;
use crate::backend::audience::{Audience, HostCap, RuntimeCaps};
use super::managed::{ManagedResource, Owner};
use super::mcp_origin::{McpBinding, McpOrigin, UNKNOWN};
use super::store::Store;

/// Words that say a value is a secret, wherever they stand in the name of an `env` or `headers` entry.
const SECRET_WORDS: [&str; 25] = [
    "token", "tokens", "key", "keys", "secret", "secrets", "password", "passwords", "passwd", "apikey", "pat",
    "credential", "credentials", "bearer", "cookie", "cookies", "authtoken", "accesstoken", "authorization",
    // Joined words ending in "key", listed one by one: as an ending, "key" would take `hotkey`.
    "secretkey", "secretaccesskey", "accesskey", "privatekey", "signingkey", "authkey",
];

/// A word that ends in one of these says so too (`GITHUBTOKEN`, `X-Clientsecret`).
const SECRET_ENDINGS: [&str; 4] = ["token", "secret", "password", "apikey"];

/// As an `env` name's last word, these say the value is something about a secret and not the secret.
const NOT_THE_SECRET: [&str; 7] = ["url", "email", "path", "file", "name", "id", "layout"];

/// The words of a name, lowercased and without trailing digits: split at `_`, `-` and the like, and where a capital
/// follows a small letter (`githubToken`).
fn words(name: &str) -> Vec<String> {
    let mut words = vec![String::new()];
    let mut after_small = false;
    for c in name.chars() {
        if !c.is_ascii_alphanumeric() || (after_small && c.is_ascii_uppercase()) {
            words.push(String::new());
        }
        if let (true, Some(word)) = (c.is_ascii_alphanumeric(), words.last_mut()) {
            word.push(c.to_ascii_lowercase());
        }
        after_small = c.is_ascii_lowercase();
    }
    let digits = |c: char| c.is_ascii_digit();
    words.iter().map(|w| w.trim_end_matches(digits).to_string()).filter(|w| !w.is_empty()).collect()
}

/// Whether an entry of a config's `env` or `headers` is named as a secret: it has one of [`SECRET_WORDS`] as a whole
/// word (`author` is not `auth`, `keyboard` is not `key`) or a word ending in one of [`SECRET_ENDINGS`]. In `env`,
/// `auth` counts only at the end (`NPM_AUTH`, `OAUTH`, `AUTH_HEADER`), and a last word of [`NOT_THE_SECRET`] rules
/// the name out.
fn names_a_secret(section: &str, name: &str) -> bool {
    let words = words(name);
    let secret = |w: &String| SECRET_WORDS.contains(&w.as_str()) || SECRET_ENDINGS.iter().any(|e| w.ends_with(e));
    if section != "env" {
        return words.iter().any(|w| secret(w) || w == "auth" || w == "oauth");
    }
    let mut from_end = words.iter().rev().map(String::as_str);
    let last = from_end.next().unwrap_or_default();
    let ends_in_auth = matches!(last, "auth" | "oauth") || (last == "header" && from_end.next() == Some("auth"));
    !NOT_THE_SECRET.contains(&last) && (ends_in_auth || words.iter().any(secret))
}

/// A server config's secret `env` and `headers` values ([`names_a_secret`]) are never written into a transcript
/// (`transcript::withhold`). A value that starts with a scheme word (`Bearer abc`) is withheld as it is and without the
/// word.
pub(crate) fn withhold_secrets_of(config: &str) {
    let Ok(config) = serde_json::from_str::<serde_json::Value>(config) else { return };
    for section in ["env", "headers"] {
        let Some(entries) = config.get(section).and_then(|v| v.as_object()) else { continue };
        for (name, value) in entries {
            if !names_a_secret(section, name) {
                continue;
            }
            let Some(value) = value.as_str() else { continue };
            crate::backend::transcript::withhold::register(value);
            if let Some((scheme, rest)) = value.trim().split_once(' ') {
                if scheme.chars().all(|c| c.is_ascii_alphabetic()) {
                    crate::backend::transcript::withhold::register(rest);
                }
            }
        }
    }
}

/// A standalone MCP Server primitive (v1 composable model).
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct McpServer {
    pub id: String,
    pub name: String,
    pub transport: String,
    pub config: String,
    pub is_global: bool,
    #[ts(type = "number")]
    pub created_at: i64,
    #[ts(type = "number")]
    pub updated_at: i64,
}

/// Held across a write of a server, a bind or an unbind and the record of who made it. The two are separate statements
/// on stores with their own connections, so without this two callers can interleave and leave the record naming the
/// one whose write did not win. One srv owns each database, so a lock in the process is the whole of it. Taken before
/// any connection lock, never after.
static WRITE_AND_RECORD: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn write_and_record() -> std::sync::MutexGuard<'static, ()> {
    WRITE_AND_RECORD.lock().unwrap_or_else(|e| e.into_inner())
}

impl Store {
    /// Drop every skill and MCP ref belonging to `bundle_id`. Bundles no
    /// longer carry MCP servers (`m0036_drop_bundle_mcp`), but an older build
    /// sharing the channel can still write a bundle MCP ref, so those go too.
    ///
    /// Call after deleting the bundle itself. `bundle_delete` lives on the
    /// store that owns `db_bundles`, which does not have the ref tables at all
    /// — they sit beside the catalog tables they key into — so the cleanup
    /// cannot happen inside it and has to be driven from the handler, where
    /// both stores are in scope. Without it a deleted bundle leaves its refs
    /// behind, and a future bundle reusing that id would inherit them.
    ///
    /// Returns `(skill_refs_removed, mcp_refs_removed)`.
    pub fn bundle_unbind_all_components(&self, bundle_id: &str) -> Result<(usize, usize), StoreError> {
        let skills = self
            .managed_unbind_all_for_bundle::<super::skills::Skill>(bundle_id)?;
        let mcp = self.managed_unbind_all_for_bundle::<McpServer>(bundle_id)?;
        Ok((skills, mcp))
    }
}

impl ManagedResource for McpServer {
    const TABLE: &'static str = "db_mcp_servers";
    const REF_COL: &'static str = "mcp_id";
    const AGENT_REF_TABLE: &'static str = "db_agent_mcp_ref";
    // Still defined, so an older build on the same channel finds it, but
    // nothing reads it: bundles don't carry MCP servers
    // (`SPEC_BUNDLE_CONTENTS_MEMORY_NOT_MCP_2026_10_07.md` §3.1).
    const BUNDLE_REF_TABLE: &'static str = "db_bundle_mcp_ref";
    const COLUMNS: &'static [&'static str] =
        &["id", "name", "transport", "config", "is_global", "created_at", "updated_at"];
    const UPDATE_COLUMNS: &'static [&'static str] = &["name", "transport", "config", "updated_at"];
    const NAME_NOUN: &'static str = "server";
    const ARTICLE_NOUN: &'static str = "an MCP server";
    const KIND: &'static str = "MCP server";

    fn from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<Self> {
        Ok(McpServer {
            id: row.get(0)?,
            name: row.get(1)?,
            transport: row.get(2)?,
            config: row.get(3)?,
            is_global: row.get::<_, i64>(4)? != 0,
            created_at: row.get(5)?,
            updated_at: row.get(6)?,
        })
    }
    fn values(&self) -> Vec<rusqlite::types::Value> {
        use rusqlite::types::Value;
        vec![
            Value::Text(self.id.clone()),
            Value::Text(self.name.clone()),
            Value::Text(self.transport.clone()),
            Value::Text(self.config.clone()),
            Value::Integer(if self.is_global { 1 } else { 0 }),
            Value::Integer(self.created_at),
            Value::Integer(self.updated_at),
        ]
    }
    fn id(&self) -> &str {
        &self.id
    }
    fn name(&self) -> &str {
        &self.name
    }
    fn is_global(&self) -> bool {
        self.is_global
    }
    fn updated_at(&self) -> i64 {
        self.updated_at
    }
}

/// `mcp_server_list`'s response shape: the server plus whether the requesting
/// agent specifically holds a `db_agent_mcp_ref` row for it. A global server
/// is always visible to every agent (see the query below), but `is_global`
/// alone can't tell the UI whether *this* agent has bound it — without
/// `bound_to_agent`, bind/unbind in the per-agent modal has no way to render
/// as a stateful toggle (see docs/specs, "bound to me" gap tracked in #1960).
#[derive(Debug, Clone, Serialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct McpServerListItem {
    #[serde(flatten)]
    pub server: McpServer,
    #[serde(flatten)]
    pub origin: McpOrigin,
    pub bound_to_agent: bool,
    /// Who bound it to this agent (`unknown` when not recorded); empty when this agent has not bound it.
    pub bound_by: String,
    /// When, epoch milliseconds; 0 when not bound or not recorded.
    #[ts(type = "number")]
    pub bound_at: i64,
}

/// `mcp_server_list_global`'s response shape: the server plus how many
/// agents currently hold a `db_agent_mcp_ref` to it — Connectors → MCP servers'
/// "used by N agents" count (gap #2 of #1960).
#[derive(Debug, Clone, Serialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct McpServerCatalogItem {
    #[serde(flatten)]
    pub server: McpServer,
    #[serde(flatten)]
    pub origin: McpOrigin,
    /// The agents it is bound to, with who bound each and when.
    pub bindings: Vec<McpBinding>,
    #[ts(type = "number")]
    pub bound_count: i64,
    /// Reaches every agent, not only the bound ones (`McpServerReach`).
    pub all_agents: bool,
    /// Container agents get it too.
    pub in_containers: bool,
}

/// Who a catalog (global) server reaches beyond its binds, from
/// `db_mcp_server_reach`. The default, no row, is "only the agents it is
/// bound to, and no container agent".
/// `SPEC_CONNECTORS_MCP_WHAT_AGENTS_RUN_2026_10_10.md` §2.1.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct McpServerReach {
    pub all_agents: bool,
    pub in_containers: bool,
}

impl McpServerReach {
    /// Which runtimes get the server: a catalog server is usually a host command, so unless it is
    /// switched on for containers it is for agents that can run one.
    pub fn audience(&self) -> Audience {
        if self.in_containers {
            Audience::Everyone
        } else {
            Audience::NativeOnly(HostCap::Exec, "a catalog server is usually a host command; switch it on for container agents in Connectors")
        }
    }
}

/// A server with who added it and, when `bound_to_agent`, who bound it to this agent.
fn list_item(
    server: McpServer,
    bound_to_agent: bool,
    origins: &HashMap<String, McpOrigin>,
    bindings: &HashMap<String, (String, i64)>,
) -> McpServerListItem {
    let origin = origins.get(&server.id).cloned().unwrap_or_default();
    let (bound_by, bound_at) = match bindings.get(&server.id) {
        Some((by, at)) if bound_to_agent => (by.clone(), *at),
        _ => (String::new(), 0),
    };
    McpServerListItem { server, origin, bound_to_agent, bound_by, bound_at }
}

impl Store {
    /// List all MCP servers visible to an agent: own (referenced) + global,
    /// each annotated with whether this specific agent holds the bind ref.
    pub fn mcp_server_list(&self, catalog: &Store, agent_id: &str) -> Result<Vec<McpServerListItem>, StoreError> {
        let origins = catalog.mcp_origin_all()?;
        let bindings = self.mcp_bindings_of_agent(agent_id)?;
        Ok(self
            .managed_list::<McpServer>(catalog, Owner::Agent, agent_id)?
            .into_iter()
            .map(|(server, bound_to_agent)| list_item(server, bound_to_agent, &origins, &bindings))
            .collect())
    }

    /// Every MCP server an agent launches with, on both launch paths
    /// (`agent.open` and the picker's `writeagentconfig`): its own private
    /// servers, plus the catalog servers bound to it or switched on for all
    /// agents. A container agent gets only the catalog servers switched on
    /// for containers: a catalog server is usually a host command. Its own
    /// servers are delivered as configured. Not its bundles': a bundle
    /// carries no MCP servers
    /// (`SPEC_BUNDLE_CONTENTS_MEMORY_NOT_MCP_2026_10_07.md` §3.1).
    /// `SPEC_CONNECTORS_MCP_WHAT_AGENTS_RUN_2026_10_10.md` §2.1.
    pub fn effective_mcp_servers(&self, catalog: &Store, agent_id: &str, container: bool) -> Vec<McpServer> {
        let reach = catalog.mcp_server_reach_all().unwrap_or_default();
        self.mcp_server_list(catalog, agent_id)
            .unwrap_or_default()
            .into_iter()
            .filter(|item| {
                if !item.server.is_global {
                    return true;
                }
                let r = reach.get(&item.server.id).copied().unwrap_or_default();
                (item.bound_to_agent || r.all_agents) && r.audience().permits(RuntimeCaps::of(container))
            })
            .map(|item| item.server)
            .inspect(|server| withhold_secrets_of(&server.config))
            .collect()
    }

    /// Every catalog server's reach switches, by server id. Call on the
    /// catalog store (the identity store), where `db_mcp_server_reach` sits
    /// beside `db_mcp_servers`.
    pub fn mcp_server_reach_all(&self) -> Result<HashMap<String, McpServerReach>, StoreError> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare("SELECT mcp_id, all_agents, in_containers FROM db_mcp_server_reach")?;
        let rows = stmt.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                McpServerReach { all_agents: row.get::<_, i64>(1)? != 0, in_containers: row.get::<_, i64>(2)? != 0 },
            ))
        })?;
        let mut out = HashMap::new();
        for r in rows {
            let (id, reach) = r?;
            out.insert(id, reach);
        }
        Ok(out)
    }

    /// Set a catalog server's reach switches. Call on the catalog store; the
    /// caller checks the server is a global row.
    pub fn mcp_server_set_reach(&self, mcp_id: &str, reach: McpServerReach, now_ms: i64) -> Result<(), StoreError> {
        self.conn.lock().unwrap().execute(
            "INSERT INTO db_mcp_server_reach (mcp_id, all_agents, in_containers, updated_at)
             VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(mcp_id) DO UPDATE SET
                all_agents = excluded.all_agents,
                in_containers = excluded.in_containers,
                updated_at = excluded.updated_at",
            params![mcp_id, reach.all_agents as i64, reach.in_containers as i64, now_ms],
        )?;
        Ok(())
    }

    /// List every GLOBAL MCP server — Connectors → MCP servers. Unlike
    /// `mcp_server_list`, this takes no `agent_id` and never includes an
    /// agent's private servers; it backs the window-scoped `mcp.catalog.*`
    /// MuxAPI (no `check_s1`, so there is no agent context to scope by).
    /// Each row carries `bound_count` — how many agents currently hold a
    /// `db_agent_mcp_ref` to it — per SPEC_V1_MCP_SKILLS_PRIMITIVES_2026_06_30.md
    /// §8 ("used by N agents"), tracked as gap #2 of #1960.
    pub fn mcp_server_list_global(&self, catalog: &Store) -> Result<Vec<McpServerCatalogItem>, StoreError> {
        let reach = catalog.mcp_server_reach_all()?;
        let origins = catalog.mcp_origin_all()?;
        let mut bindings = self.mcp_bindings_by_server()?;
        Ok(self
            .managed_list_global::<McpServer>(catalog)?
            .into_iter()
            .map(|(server, bound_count)| {
                let r = reach.get(&server.id).copied().unwrap_or_default();
                let origin = origins.get(&server.id).cloned().unwrap_or_default();
                let bindings = bindings.remove(&server.id).unwrap_or_default();
                McpServerCatalogItem { server, origin, bindings, bound_count, all_agents: r.all_agents, in_containers: r.in_containers }
            })
            .collect())
    }

    /// Catalog-tier sibling of `mcp_server_list` (above) — same
    /// `bound_to_agent` shape, but deliberately GLOBAL ROWS ONLY, unlike
    /// `mcp_server_list`'s UNION with `agent_id`'s own private servers.
    /// Backs `mcp.catalog.list_for_agent`, which — like every other
    /// `mcp.catalog.*` command — has no `check_s1`, so `agent_id` here is
    /// caller-supplied and unverified. Returning private server rows (whose
    /// `config` can carry secrets: API keys, auth headers, env vars) for an
    /// arbitrary caller-chosen `agent_id` would let any window connection
    /// read any agent's private server config. Global rows carry no
    /// per-agent secret — they're already fully visible via
    /// `mcp_server_list_global` (Connectors → MCP servers) — so exposing them
    /// alongside a caller-chosen agent's bind status is safe.
    /// reagentx P0 on PR #2329.
    pub fn mcp_server_list_global_for_agent(&self, catalog: &Store, agent_id: &str) -> Result<Vec<McpServerListItem>, StoreError> {
        let origins = catalog.mcp_origin_all()?;
        let bindings = self.mcp_bindings_of_agent(agent_id)?;
        Ok(self
            .managed_list_global_for_agent::<McpServer>(catalog, agent_id)?
            .into_iter()
            .map(|(server, bound_to_agent)| list_item(server, bound_to_agent, &origins, &bindings))
            .collect())
    }

    /// Get a standalone MCP server by id.
    pub fn mcp_server_get(&self, id: &str) -> Result<Option<McpServer>, StoreError> {
        self.managed_get::<McpServer>(id)
    }

    /// Delete a standalone MCP server and purge ref rows (both agent- and
    /// bundle-level — FK cascades may be off on some builds, same reasoning
    /// as `skill_delete`). Returns true if deleted.
    pub fn mcp_server_delete(&self, catalog: &Store, id: &str) -> Result<bool, StoreError> {
        let _guard = write_and_record();
        let deleted = self.managed_delete::<McpServer>(catalog, id)?;
        // Its reach switches go with it.
        catalog
            .conn
            .lock()
            .unwrap()
            .execute("DELETE FROM db_mcp_server_reach WHERE mcp_id = ?1", params![id])?;
        // So do who added it and who bound it.
        catalog.mcp_origin_delete(id)?;
        self.mcp_binding_delete_server(id)?;
        Ok(deleted)
    }

    /// Bind an MCP server to an agent (insert ref row). Idempotent —
    /// binding an already-bound pair is a silent no-op success.
    ///
    /// Errors if `agent_id` isn't a LOCAL agent:
    /// `db_agent_mcp_ref.agent_id` has an ON-enforced FK to
    /// `db_agents(id)` (store.rs; was `db_agent_definitions(id)` before
    /// Phase 3c, #3088), but Connectors' agent
    /// picker (`ListAgentDefinitionsCommand` → `agent_def_list()`) also
    /// lists cross-channel agents that only exist in another channel's
    /// local database. Binding one of those would otherwise have the FK
    /// silently swallow the `INSERT OR IGNORE` — indistinguishable, by
    /// affected-row-count alone, from the equally-silent "already bound"
    /// case — reporting success while creating nothing. Same fix as
    /// skill_bind — see
    /// docs/reports/REPORT_ARMORY_SKILLS_MARKDOWN_AND_BIND_BUG_2026_07_27.md.
    ///
    /// Records `by` (an actor label, `rpc::actor::Actor::label`) as who bound it, at `at` epoch ms,
    /// when this is the bind that makes the pair; binding again changes nothing.
    pub fn mcp_server_bind(&self, catalog: &Store, agent_id: &str, mcp_id: &str, by: &str, at: i64) -> Result<(), StoreError> {
        let _guard = write_and_record();
        let was_bound = self.mcp_server_is_bound_to(agent_id, mcp_id)?;
        self.managed_bind_agent::<McpServer>(catalog, agent_id, mcp_id)?;
        if !was_bound {
            self.mcp_binding_record(agent_id, mcp_id, by, at)?;
        }
        Ok(())
    }

    /// Unbind an MCP server from an agent. Returns true if a row was removed.
    ///
    /// Who bound it is dropped first and the bind after, under the lock a bind takes: a write that stops between the two
    /// leaves a bind that reads as unknown, never one that names the earlier actor.
    pub fn mcp_server_unbind(&self, agent_id: &str, mcp_id: &str) -> Result<bool, StoreError> {
        let _guard = write_and_record();
        self.mcp_binding_delete(agent_id, mcp_id)?;
        self.managed_unbind::<McpServer>(Owner::Agent, agent_id, mcp_id)
    }

    /// Atomically upsert an MCP server enforcing per-agent name uniqueness, and
    /// (when `bind_new`) bind it — all in one transaction so concurrent
    /// `mcp.upsert` calls for the same name can't both pass a check and insert
    /// duplicate-named bindings. Returns an error if another server visible to
    /// the agent (bound or global) already uses the name.
    ///
    /// Records `by` (an actor label) as who added the server (a new one) or last changed it, and, when it
    /// binds, as who bound it.
    pub fn mcp_server_upsert_unique(
        &self,
        catalog: &Store,
        agent_id: &str,
        server: &McpServer,
        bind_new: bool,
        by: &str,
    ) -> Result<(), StoreError> {
        let _guard = write_and_record();
        let existed = catalog.mcp_server_get(&server.id)?.is_some();
        catalog.with_origin_recorded(&server.id, existed, by, || self.managed_upsert_unique(catalog, Owner::Agent, agent_id, server, bind_new, None))?;
        if bind_new {
            self.mcp_binding_record(agent_id, &server.id, by, server.updated_at)?;
        }
        Ok(())
    }

    /// Atomically upsert a GLOBAL MCP server enforcing catalog-wide name
    /// uniqueness (no `agent_id` — unlike `mcp_server_upsert_unique`, this
    /// checks for a duplicate name among *every* global row, not just those
    /// visible to one agent). Reagent P1 on #1948: `agent_config.rs`'s
    /// `build_mcp_config_from_refs` merges servers into a JSON object keyed
    /// by `server.name` — two same-named global servers would silently
    /// clobber each other's config for every agent that has either bound.
    /// `server.is_global` must already be `true`; caller's job.
    ///
    /// Records `by` (an actor label) as who added the server (a new one) or last changed it.
    pub fn mcp_server_upsert_unique_global(&self, server: &McpServer, by: &str) -> Result<(), StoreError> {
        let _guard = write_and_record();
        let existed = self.mcp_server_get(&server.id)?.is_some();
        self.with_origin_recorded(&server.id, existed, by, || self.managed_upsert_unique_global(server))
    }

    // ── Migration-only raw access — see skills.rs's identical trio (same
    // Phase 2 of SPEC_DURABLE_BINDINGS_2026_09_10.md, same reasoning). ──

    pub(crate) fn mcp_server_list_all_raw(&self) -> Result<Vec<McpServer>, StoreError> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT id, name, transport, config, is_global, created_at, updated_at FROM db_mcp_servers",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok(McpServer {
                id: row.get(0)?,
                name: row.get(1)?,
                transport: row.get(2)?,
                config: row.get(3)?,
                is_global: row.get::<_, i64>(4)? != 0,
                created_at: row.get(5)?,
                updated_at: row.get(6)?,
            })
        })?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        Ok(out)
    }

    /// Returns 1 if a row was actually inserted, 0 if `OR IGNORE` found one
    /// already there — see `Skill::skill_insert_raw`'s doc comment.
    pub fn mcp_server_insert_raw(&self, server: &McpServer) -> Result<usize, StoreError> {
        let conn = self.conn.lock().unwrap();
        let rows = conn.execute(
            "INSERT OR IGNORE INTO db_mcp_servers
                (id, name, transport, config, is_global, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                server.id,
                server.name,
                server.transport,
                server.config,
                server.is_global as i64,
                server.created_at,
                server.updated_at,
            ],
        )?;
        Ok(rows)
    }

    pub(crate) fn mcp_server_find_global_by_name(&self, name: &str) -> Result<Option<McpServer>, StoreError> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT id, name, transport, config, is_global, created_at, updated_at
             FROM db_mcp_servers
             WHERE is_global = 1 AND name = ?1
             LIMIT 1",
        )?;
        let result = stmt.query_row(params![name], |row| {
            Ok(McpServer {
                id: row.get(0)?,
                name: row.get(1)?,
                transport: row.get(2)?,
                config: row.get(3)?,
                is_global: row.get::<_, i64>(4)? != 0,
                created_at: row.get(5)?,
                updated_at: row.get(6)?,
            })
        });
        match result {
            Ok(s) => Ok(Some(s)),
            Err(rusqlite::Error::QueryReturnedNoRows) => Ok(None),
            Err(e) => Err(e.into()),
        }
    }

    /// Mirrors `Skill::skill_rewrite_ref_id` exactly, for the MCP ref tables
    /// — including its insert-then-delete merge semantics (Codex P2, PR
    /// #3183). Returns the number of ref rows actually repointed — see
    /// `Skill::skill_rewrite_ref_id`'s doc comment.
    pub(crate) fn mcp_server_rewrite_ref_id(&self, old_id: &str, new_id: &str) -> Result<usize, StoreError> {
        if old_id == new_id {
            return Ok(0);
        }
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT OR IGNORE INTO db_agent_mcp_ref (agent_id, mcp_id)
                SELECT agent_id, ?2 FROM db_agent_mcp_ref WHERE mcp_id = ?1",
            params![old_id, new_id],
        )?;
        let agent = conn.execute("DELETE FROM db_agent_mcp_ref WHERE mcp_id = ?1", params![old_id])?;
        conn.execute(
            "INSERT OR IGNORE INTO db_agent_mcp_binding (agent_id, mcp_id, bound_by, bound_at)
                SELECT agent_id, ?2, bound_by, bound_at FROM db_agent_mcp_binding WHERE mcp_id = ?1",
            params![old_id, new_id],
        )?;
        conn.execute("DELETE FROM db_agent_mcp_binding WHERE mcp_id = ?1", params![old_id])?;
        conn.execute(
            "INSERT OR IGNORE INTO db_bundle_mcp_ref (bundle_id, mcp_id)
                SELECT bundle_id, ?2 FROM db_bundle_mcp_ref WHERE mcp_id = ?1",
            params![old_id, new_id],
        )?;
        let bundle = conn.execute("DELETE FROM db_bundle_mcp_ref WHERE mcp_id = ?1", params![old_id])?;
        Ok(agent + bundle)
    }

    /// Return true if the given MCP server is accessible to the agent (global or bound).
    /// Used for read and mutation access checks.
    pub fn mcp_server_is_accessible_to(&self, catalog: &Store, agent_id: &str, mcp_id: &str) -> Result<bool, StoreError> {
        self.managed_is_accessible_to::<McpServer>(catalog, Owner::Agent, agent_id, mcp_id)
    }

    /// The agents that hold a direct ref binding to this MCP server (`db_agent_mcp_ref`).
    pub fn mcp_server_bound_agent_ids(&self, mcp_id: &str) -> Result<Vec<String>, StoreError> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare("SELECT agent_id FROM db_agent_mcp_ref WHERE mcp_id = ?1 ORDER BY agent_id")?;
        let rows = stmt.query_map(params![mcp_id], |row| row.get::<_, String>(0))?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        Ok(out)
    }

    /// Return true if the agent has a direct ref binding to this MCP server.
    /// Used for delete access — an agent may only delete servers it directly bound.
    pub fn mcp_server_is_bound_to(&self, agent_id: &str, mcp_id: &str) -> Result<bool, StoreError> {
        self.managed_is_bound_to::<McpServer>(Owner::Agent, agent_id, mcp_id)
    }

}


#[cfg(test)]
mod effective_tests {
    use super::*;
    use crate::backend::storage::bundles::Bundle;

    fn server(id: &str, name: &str, is_global: bool) -> McpServer {
        McpServer {
            id: id.to_string(),
            name: name.to_string(),
            transport: "stdio".to_string(),
            config: "{}".to_string(),
            is_global,
            created_at: 1,
            updated_at: 1,
        }
    }

    fn agent(store: &Store, id: &str, memory_id: &str) {
        let mut def = crate::backend::storage::store::AgentDefinition {
            seat: None,
            steward: None,
            conversation_visibility: crate::backend::storage::agents::default_conversation_visibility(),
            id: id.to_string(),
            slug: String::new(),
            name: id.to_string(),
            icon: String::new(),
            provider: "claude".to_string(),
            description: String::new(),
            working_directory: String::new(),
            shell: String::new(),
            provider_flags: String::new(),
            auto_start: 0,
            restart_on_crash: 0,
            idle_timeout_minutes: 0,
            created_at: 1,
            agent_type: "host".to_string(),
            environment: String::new(),
            agent_bus_id: String::new(),
            is_seeded: 0,
            accounts: String::new(),
            parent_id: String::new(),
            branch_label: String::new(),
            updated_at: 1,
            user_hidden: 0,
            container_image: String::new(),
            container_volumes: "[]".to_string(),
            container_name: String::new(),
            use_ambient_login: 0,
            model_vendor_base_url: String::new(),
            memory_id: memory_id.to_string(),
        };
        store.agent_def_insert(&mut def).unwrap();
    }

    fn bundle_row(id: &str) -> Bundle {
        Bundle {
            id: id.to_string(),
            name: id.to_string(),
            description: String::new(),
            is_blank: false,
            is_global: false,
            provider: String::new(),
            model: String::new(),
            instructions: String::new(),
            instructions_by_provider: "{}".to_string(),
            context_files: "[]".to_string(),
            mcp_servers: "[]".to_string(),
            skills: "[]".to_string(),
            sort_order: 0,
            created_at: 1,
            updated_at: 1,
            is_system: false,
        }
    }

    fn bundle(store: &Store, id: &str) {
        store
            .bundle_upsert(&Bundle {
                id: id.to_string(),
                name: id.to_string(),
                description: String::new(),
                is_blank: false,
                is_global: false,
                provider: String::new(),
                model: String::new(),
                instructions: String::new(),
                instructions_by_provider: "{}".to_string(),
                context_files: "[]".to_string(),
                mcp_servers: "[]".to_string(),
                skills: "[]".to_string(),
                sort_order: 0,
                created_at: 1,
                updated_at: 1,
                is_system: false,
            })
            .unwrap();
    }

    fn bundle_ref(store: &Store, bundle_id: &str, mcp_id: &str) {
        store
            .conn
            .lock()
            .unwrap()
            .execute(
                "INSERT INTO db_bundle_mcp_ref (bundle_id, mcp_id) VALUES (?1, ?2)",
                params![bundle_id, mcp_id],
            )
            .unwrap();
    }

    /// A bundle ref left by an older build reaches no agent: an agent launches
    /// with its own and the global servers only.
    #[test]
    fn an_agent_launches_with_its_own_and_global_servers_not_its_bundles() {
        let store = Store::open_in_memory().unwrap();
        bundle(&store, "own");
        bundle(&store, "picked");
        agent(&store, "agent-1", "own");
        store.agent_bundles_set("agent-1", &["picked".to_string()]).unwrap();

        store.mcp_server_upsert_unique_global(&server("g", "Global", true), "test").unwrap();
        store.mcp_server_upsert_unique(&store, "agent-1", &server("a", "Agent's", false), true, "test").unwrap();
        for (bundle_id, id, name) in [("own", "b1", "Own bundle's"), ("picked", "b2", "Picked bundle's")] {
            store.mcp_server_insert_raw(&server(id, name, false)).unwrap();
            bundle_ref(&store, bundle_id, id);
        }

        store.mcp_server_set_reach("g", McpServerReach { all_agents: true, in_containers: false }, 1).unwrap();
        assert_eq!(effective(&store, "agent-1", false), vec!["Agent's", "Global"]);
    }

    fn effective(store: &Store, agent_id: &str, container: bool) -> Vec<String> {
        let mut names: Vec<String> =
            store.effective_mcp_servers(store, agent_id, container).into_iter().map(|s| s.name).collect();
        names.sort();
        names
    }

    /// A catalog server reaches the agents it is bound to, and every agent
    /// once switched on for all; being in the catalog alone reaches no one.
    #[test]
    fn a_catalog_server_reaches_its_bound_agents_or_all_when_switched_on() {
        let store = Store::open_in_memory().unwrap();
        bundle(&store, "own");
        agent(&store, "agent-1", "own");
        agent(&store, "agent-2", "own");
        store.mcp_server_upsert_unique_global(&server("g", "Catalog", true), "test").unwrap();
        assert!(effective(&store, "agent-1", false).is_empty(), "in the catalog, bound to no one");

        store.mcp_server_bind(&store, "agent-1", "g", "test", 1).unwrap();
        assert_eq!(effective(&store, "agent-1", false), vec!["Catalog"]);
        assert!(effective(&store, "agent-2", false).is_empty());

        store.mcp_server_set_reach("g", McpServerReach { all_agents: true, in_containers: false }, 1).unwrap();
        assert_eq!(effective(&store, "agent-2", false), vec!["Catalog"]);
        let item = store.mcp_server_list_global(&store).unwrap().pop().unwrap();
        assert_eq!((item.bound_count, item.all_agents, item.in_containers), (1, true, false));
    }

    /// A container agent gets a catalog server only when it is switched on
    /// for containers; its own servers always.
    #[test]
    fn a_container_agent_gets_catalog_servers_only_when_switched_on_for_containers() {
        let store = Store::open_in_memory().unwrap();
        bundle(&store, "own");
        agent(&store, "agent-1", "own");
        store.mcp_server_upsert_unique_global(&server("g", "Catalog", true), "test").unwrap();
        store.mcp_server_upsert_unique(&store, "agent-1", &server("a", "Own", false), true, "test").unwrap();
        store.mcp_server_set_reach("g", McpServerReach { all_agents: true, in_containers: false }, 1).unwrap();
        assert_eq!(effective(&store, "agent-1", true), vec!["Own"]);
        store.mcp_server_set_reach("g", McpServerReach { all_agents: true, in_containers: true }, 2).unwrap();
        assert_eq!(effective(&store, "agent-1", true), vec!["Catalog", "Own"]);
    }

    /// Deleting a server drops its reach switches.
    #[test]
    fn deleting_a_server_drops_its_reach() {
        let store = Store::open_in_memory().unwrap();
        store.mcp_server_upsert_unique_global(&server("g", "Catalog", true), "test").unwrap();
        store.mcp_server_set_reach("g", McpServerReach { all_agents: true, in_containers: true }, 1).unwrap();
        assert!(store.mcp_server_delete(&store, "g").unwrap());
        assert!(store.mcp_server_reach_all().unwrap().is_empty());
    }

    /// A bundle write never stores MCP configs, whatever the caller sends, and
    /// a read never returns any (see `bundles::NO_INLINE_MCP_SERVERS`).
    #[test]
    fn a_bundle_write_never_stores_mcp_servers_and_a_read_never_returns_them() {
        let store = Store::open_in_memory().unwrap();
        let inline = r#"[{"name":"gh","env":{"GITHUB_TOKEN":"secret"}}]"#;
        let mut user = Bundle { mcp_servers: inline.to_string(), ..bundle_row("user") };
        store.bundle_upsert(&user).unwrap();
        user.id = "system".to_string();
        user.name = "system".to_string();
        user.is_system = true;
        store.bundle_upsert_system(&user).unwrap();

        let stored: i64 = store
            .conn
            .lock()
            .unwrap()
            .query_row("SELECT COUNT(*) FROM db_bundles WHERE mcp_servers != '[]'", [], |r| r.get(0))
            .unwrap();
        assert_eq!(stored, 0);

        // Left by an older build: still not read back.
        store.conn.lock().unwrap().execute("UPDATE db_bundles SET mcp_servers = ?1", params![inline]).unwrap();
        for id in ["user", "system"] {
            assert_eq!(store.bundle_get(id).unwrap().unwrap().mcp_servers, "[]");
        }
    }

    #[test]
    fn deleting_a_bundle_still_clears_a_leftover_bundle_ref() {
        let store = Store::open_in_memory().unwrap();
        store.mcp_server_insert_raw(&server("b1", "Leftover", false)).unwrap();
        bundle_ref(&store, "gone", "b1");
        assert_eq!(store.bundle_unbind_all_components("gone").unwrap(), (0, 1));
    }

    /// Two edits of one server at the same time: the last changer recorded is the one whose config is stored.
    #[test]
    fn two_edits_at_once_record_the_changer_whose_config_is_stored() {
        let store = Store::open_in_memory().unwrap();
        for round in 0..40 {
            let id = format!("race-{round}");
            let mut first = server(&id, &format!("Race {round}"), true);
            first.config = r#"{"who":"first"}"#.to_string();
            store.mcp_server_upsert_unique_global(&first, "actor-first").unwrap();
            let (a, b) = (McpServer { config: r#"{"who":"a"}"#.to_string(), ..first.clone() }, McpServer { config: r#"{"who":"b"}"#.to_string(), ..first.clone() });
            std::thread::scope(|scope| {
                scope.spawn(|| store.mcp_server_upsert_unique_global(&a, "actor-a").unwrap());
                scope.spawn(|| store.mcp_server_upsert_unique_global(&b, "actor-b").unwrap());
            });
            let stored = store.mcp_server_get(&id).unwrap().unwrap().config;
            let who = if stored.contains("\"a\"") { "actor-a" } else { "actor-b" };
            let origin = store.mcp_origin_of(&id).unwrap();
            assert_eq!(origin.changed_by, who, "round {round}: config {stored}");
            assert_eq!(origin.added_by, "actor-first", "the one who added it stays");
        }
    }

    /// A refused edit changes nothing, the record of who last changed the server included.
    #[test]
    fn a_refused_edit_leaves_the_record_of_who_changed_it() {
        let store = Store::open_in_memory().unwrap();
        store.mcp_server_upsert_unique_global(&server("one", "Same name", true), "actor-one").unwrap();
        store.mcp_server_upsert_unique_global(&server("two", "Other name", true), "actor-two").unwrap();
        // The name of "one" is taken by "two": refused.
        assert!(store.mcp_server_upsert_unique_global(&server("two", "Same name", true), "actor-intruder").is_err());
        assert_eq!(store.mcp_origin_of("two").unwrap().changed_by, "actor-two");
        // A new server that is refused leaves no record.
        assert!(store.mcp_server_upsert_unique_global(&server("three", "Same name", true), "actor-three").is_err());
        assert!(store.mcp_origin_all().unwrap().get("three").is_none());
    }

    /// A bind against an unbind: when the pair ends bound, it names the one that bound it last, never the earlier binder.
    #[test]
    fn a_bind_against_an_unbind_never_leaves_the_earlier_binder_named() {
        let store = Store::open_in_memory().unwrap();
        bundle(&store, "own");
        agent(&store, "agent-1", "own");
        store.mcp_server_upsert_unique_global(&server("g", "Global", true), "test").unwrap();
        for round in 0..60 {
            store.mcp_server_bind(&store, "agent-1", "g", "binder-old", 1).unwrap();
            std::thread::scope(|scope| {
                scope.spawn(|| store.mcp_server_unbind("agent-1", "g").unwrap());
                scope.spawn(|| store.mcp_server_bind(&store, "agent-1", "g", "binder-new", 2).unwrap());
            });
            let bound = store.mcp_bindings_of_agent("agent-1").unwrap();
            if let Some((by, _)) = bound.get("g") {
                assert_eq!(by, "binder-new", "round {round}");
            }
            store.mcp_server_unbind("agent-1", "g").unwrap();
        }
    }
}
