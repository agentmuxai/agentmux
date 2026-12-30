// Copyright 2025-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Agent skills — reusable capability records attached to an agent
//! definition.
//!
//! Extracted from `store.rs` in Phase R.4 of the storage
//! modularization plan
//! (`docs/specs/SPEC_STORE_MODULARIZATION_2026_05_27.md`). The
//! method surface is unchanged — `Store::agent_skill_*` still
//! lives on `Store` via this `impl` block; callers stay on
//! `storage::store::AgentSkill` thanks to the re-export.

use rusqlite::params;
use serde::{Deserialize, Serialize};

use super::error::StoreError;
use super::managed::{ManagedResource, Owner};
use super::store::Store;

/// A reusable skill/capability attached to a agent definition.
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct AgentSkill {
    pub id: String,
    pub agent_id: String,
    pub name: String,
    pub trigger: String,
    /// Free-form rather than an enum: rows written by Memory → Skills and
    /// by older builds both land here, so a closed set would fail to read
    /// them back. `createagentskill` defaults it to "prompt".
    pub skill_type: String,
    pub description: String,
    pub content: String,
    #[ts(type = "number")]
    pub created_at: i64,
}

impl Store {
    /// List all skills for an agent, ordered by created_at ascending.
    /// LOCAL channel's skills only — NO cross-channel fallback. Used by the
    /// def-registry mirror (which always operates on a local agent) and by
    /// `agent_skill_list`.
    pub(super) fn agent_skill_list_local(
        &self,
        agent_id: &str,
    ) -> Result<Vec<AgentSkill>, StoreError> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT id, agent_id, name, trigger, skill_type, description, content, created_at
             FROM db_agent_skills WHERE agent_id=?1 ORDER BY created_at ASC",
        )?;
        let rows = stmt.query_map(params![agent_id], |row| {
            Ok(AgentSkill {
                id: row.get(0)?,
                agent_id: row.get(1)?,
                name: row.get(2)?,
                trigger: row.get(3)?,
                skill_type: row.get(4)?,
                description: row.get(5)?,
                content: row.get(6)?,
                created_at: row.get(7)?,
            })
        })?;
        let mut skills = Vec::new();
        for row in rows {
            skills.push(row?);
        }
        Ok(skills)
    }

    pub fn agent_skill_list(&self, agent_id: &str) -> Result<Vec<AgentSkill>, StoreError> {
        let local = self.agent_skill_list_local(agent_id)?;
        if !local.is_empty() {
            return Ok(local);
        }
        // Fall back to the global record ONLY for a cross-channel agent
        // (absent from local SQLite); a locally-known agent with genuinely no
        // skills must return empty, not resurrect them. (reagent P1 on #1385.)
        if self.agent_def_exists_local(agent_id)? {
            return Ok(local);
        }
        if let Some(reg) = self.shared_def_registry() {
            if let Ok(Some(rec)) = reg.get(agent_id) {
                return Ok(rec
                    .data
                    .skills
                    .iter()
                    .map(|s| AgentSkill {
                        id: s.id.clone(),
                        agent_id: agent_id.to_string(),
                        name: s.name.clone(),
                        trigger: s.trigger.clone(),
                        skill_type: s.skill_type.clone(),
                        description: s.description.clone(),
                        content: s.content.clone(),
                        created_at: rec.data.created_at,
                    })
                    .collect());
            }
        }
        Ok(local)
    }

    /// Get a single skill by id.
    pub fn agent_skill_get(&self, id: &str) -> Result<Option<AgentSkill>, StoreError> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT id, agent_id, name, trigger, skill_type, description, content, created_at
             FROM db_agent_skills WHERE id=?1",
        )?;
        let result = stmt.query_row(params![id], |row| {
            Ok(AgentSkill {
                id: row.get(0)?,
                agent_id: row.get(1)?,
                name: row.get(2)?,
                trigger: row.get(3)?,
                skill_type: row.get(4)?,
                description: row.get(5)?,
                content: row.get(6)?,
                created_at: row.get(7)?,
            })
        });
        match result {
            Ok(skill) => Ok(Some(skill)),
            Err(rusqlite::Error::QueryReturnedNoRows) => Ok(None),
            Err(e) => Err(StoreError::Sqlite(e)),
        }
    }

    /// Insert a new skill.
    pub fn agent_skill_insert(&self, skill: &AgentSkill) -> Result<(), StoreError> {
        {
            let conn = self.conn.lock().unwrap();
            conn.execute(
                "INSERT INTO db_agent_skills (id, agent_id, name, trigger, skill_type, description, content, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                params![
                    skill.id,
                    skill.agent_id,
                    skill.name,
                    skill.trigger,
                    skill.skill_type,
                    skill.description,
                    skill.content,
                    skill.created_at
                ],
            )?;
        }
        // Re-mirror the owning definition — only refreshes an EXISTING
        // mirror; never creates one for a bare template-launch row (reagent
        // P1 on #3092; see registry_def_refresh_if_mirrored's doc comment).
        // No-op for seeded templates too. (P0.2b.)
        self.registry_def_refresh_if_mirrored(&skill.agent_id);
        Ok(())
    }

    /// Update an existing skill (all fields except id, agent_id, created_at).
    pub fn agent_skill_update(&self, skill: &AgentSkill) -> Result<bool, StoreError> {
        let rows = {
            let conn = self.conn.lock().unwrap();
            conn.execute(
                "UPDATE db_agent_skills SET name=?1, trigger=?2, skill_type=?3, description=?4, content=?5
                 WHERE id=?6",
                params![
                    skill.name,
                    skill.trigger,
                    skill.skill_type,
                    skill.description,
                    skill.content,
                    skill.id
                ],
            )?
        };
        // conn dropped — re-mirror the definition (no-op for seeded, and
        // for a bare template-launch row — see registry_def_refresh_if_mirrored).
        // (P0.2b.)
        if rows > 0 {
            self.registry_def_refresh_if_mirrored(&skill.agent_id);
        }
        Ok(rows > 0)
    }

    /// Delete a legacy skill by id. Returns true if a row was deleted.
    pub fn agent_skill_delete(&self, id: &str) -> Result<bool, StoreError> {
        let (rows, agent_id) = {
            let conn = self.conn.lock().unwrap();
            // Capture the owning agent_id before the delete so we can
            // re-mirror its definition afterwards.
            let agent_id: Option<String> = match conn.query_row(
                "SELECT agent_id FROM db_agent_skills WHERE id=?1",
                params![id],
                |row| row.get(0),
            ) {
                Ok(v) => Some(v),
                Err(rusqlite::Error::QueryReturnedNoRows) => None,
                Err(e) => return Err(StoreError::Sqlite(e)),
            };
            let rows = conn.execute("DELETE FROM db_agent_skills WHERE id=?1", params![id])?;
            (rows, agent_id)
        };
        // conn dropped — re-mirror the definition so the global record drops
        // the removed skill (no-op for seeded templates, and for a bare
        // template-launch row — see registry_def_refresh_if_mirrored). (P0.2b.)
        if rows > 0 {
            if let Some(aid) = agent_id {
                self.registry_def_refresh_if_mirrored(&aid);
            }
        }
        Ok(rows > 0)
    }
}

// ---------------------------------------------------------------------------
// v1 standalone Skill primitive
// ---------------------------------------------------------------------------

/// Standalone skill primitive (v1 composable model).
/// Not bound to a specific agent at rest — agents reference via db_agent_skills_ref.
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct Skill {
    pub id: String,
    pub name: String,
    pub trigger: String,
    pub skill_type: String,
    pub description: String,
    pub content: String,
    pub is_global: bool,
    #[ts(type = "number")]
    pub created_at: i64,
    #[ts(type = "number")]
    pub updated_at: i64,
}

impl ManagedResource for Skill {
    const TABLE: &'static str = "db_skills";
    const REF_COL: &'static str = "skill_id";
    const AGENT_REF_TABLE: &'static str = "db_agent_skills_ref";
    const BUNDLE_REF_TABLE: &'static str = "db_bundle_skills_ref";
    const COLUMNS: &'static [&'static str] = &[
        "id", "name", "trigger", "skill_type", "description", "content", "is_global", "created_at", "updated_at",
    ];
    const UPDATE_COLUMNS: &'static [&'static str] =
        &["name", "trigger", "skill_type", "description", "content", "updated_at"];
    const NAME_NOUN: &'static str = "skill";
    const ARTICLE_NOUN: &'static str = "a skill";
    const KIND: &'static str = "skill";

    fn from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<Self> {
        Ok(Skill {
            id: row.get(0)?,
            name: row.get(1)?,
            trigger: row.get(2)?,
            skill_type: row.get(3)?,
            description: row.get(4)?,
            content: row.get(5)?,
            is_global: row.get::<_, i64>(6)? != 0,
            created_at: row.get(7)?,
            updated_at: row.get(8)?,
        })
    }
    fn values(&self) -> Vec<rusqlite::types::Value> {
        use rusqlite::types::Value;
        vec![
            Value::Text(self.id.clone()),
            Value::Text(self.name.clone()),
            Value::Text(self.trigger.clone()),
            Value::Text(self.skill_type.clone()),
            Value::Text(self.description.clone()),
            Value::Text(self.content.clone()),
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

/// `skill_list`'s response shape: the skill plus whether the requesting agent
/// specifically holds a `db_agent_skills_ref` row for it. Mirrors
/// `McpServerListItem` — see its doc comment for why `is_global` alone isn't
/// enough to render bind/unbind as a stateful toggle (tracked in #1960).
#[derive(Debug, Clone, Serialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct SkillListItem {
    #[serde(flatten)]
    pub skill: Skill,
    pub bound_to_agent: bool,
    /// Gets the skill through its reach (`skill_reach`), not a bind; only `skill_list_global_for_agent` says so.
    #[serde(default)]
    pub reached: bool,
    /// Opted out of the skill's reach (`skill_optout`), so `reached` is false.
    pub opted_out: bool,
    /// One of the agent's bundles holds the skill, so it gets it whatever its reach or opt-out says.
    pub via_bundle: bool,
}

/// `skill_list_global`'s response shape: the skill plus how many agents
/// currently hold a `db_agent_skills_ref` to it — Memory → Skills'
/// "used by N agents" count (gap #2 of #1960).
#[derive(Debug, Clone, Serialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct SkillCatalogItem {
    #[serde(flatten)]
    pub skill: Skill,
    #[ts(type = "number")]
    pub bound_count: i64,
    /// Reaches every agent, not only the bound ones (`skill_reach::SkillReach`).
    pub all_agents: bool,
    /// Reaches every agent created from now on (`skill_reach::SkillReach`).
    pub new_agents: bool,
    /// Where it was imported from (`skill_source`); `None` for one written by hand.
    pub source: Option<super::skill_source::SkillSource>,
    /// The manifest, files and pass records, for a computer-use skill (`skill_app`); `None` for a plain one.
    pub app: Option<super::skill_app::SkillApp>,
}

/// `bundle_skill_list`'s response shape — mirrors `SkillListItem`, but
/// "bound" means a `db_bundle_skills_ref` row for this bundle, not an
/// agent's `db_agent_skills_ref` row. Composable model v2,
/// docs/specs/SPEC_BUNDLE_AS_CONTAINER_V2_2026_08_17.md.
#[derive(Debug, Clone, Serialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct SkillBundleListItem {
    #[serde(flatten)]
    pub skill: Skill,
    pub bound_to_bundle: bool,
}

impl Store {
    /// List all skills visible to an agent: own (referenced) + global, each
    /// annotated with whether this specific agent holds the bind ref.
    /// `catalog` is where `db_skills` is authoritative — `identity_store` in
    /// production (Phase 2 of SPEC_DURABLE_BINDINGS_2026_09_10.md §5.4).
    pub fn skill_list(&self, catalog: &Store, agent_id: &str) -> Result<Vec<SkillListItem>, StoreError> {
        Ok(self
            .managed_list::<Skill>(catalog, Owner::Agent, agent_id)?
            .into_iter()
            .map(|(skill, bound_to_agent)| SkillListItem { skill, bound_to_agent, reached: false, opted_out: false, via_bundle: false })
            .collect())
    }

    /// Effective skills for an agent at launch/config-materialization time:
    /// this agent's own private skills take over *entirely* when present,
    /// otherwise fall back to the legacy `db_agent_skills` table. Either way
    /// the global skills the agent (or its bundle) holds a bind to are layered
    /// on top, and no others: an unbound global skill is catalog content only,
    /// so what is written to the agent matches the count Memory → Skills and
    /// the agent's Skills tab show. The fallback decision is gated on *own*
    /// private skills only, so binding a global skill never discards a
    /// legacy-only agent's skills.
    ///
    /// Single source of truth for two call sites that must stay consistent:
    /// `write_agent_config_files` (the authoritative Rust materialization
    /// path) and the `listagentskills` RPC handler, which the frontend's
    /// pre-launch `ListAgentSkillsCommand` call depends on. Before this was extracted, `listagentskills`
    /// returned only legacy skills — silently hiding every standalone/Memory →
    /// Skills skill (including any Agent-Skills-format one, see
    /// SKILL_TYPE_AGENT_SKILL) from the actual "click Launch" flow, since
    /// that RPC is window-scoped (no `check_s1`) and can't call the
    /// agent-scoped `skill.list` RPC the way an already-running, authenticated
    /// agent connection could (reagent P0 on PR #2322 — the launch UI is not
    /// an authenticated agent connection, so it was never able to reach the
    /// standalone Skill primitive via the RPC layer at all).
    pub fn effective_skills(&self, catalog: &Store, bundle_store: &Store, agent_id: &str) -> Vec<AgentSkill> {
        let legacy_skills = self.agent_skill_list(agent_id).unwrap_or_default();
        let (reach, optout) = (catalog.skill_reach_map().unwrap_or_default(), catalog.skill_optout_set_all().unwrap_or_default());
        let agent_created_at = self.agent_def_get(agent_id).ok().flatten().map_or(0, |d| d.created_at);
        let mut visible_skills: Vec<Skill> = self
            .skill_list(catalog, agent_id)
            .unwrap_or_default()
            .into_iter()
            .filter(|item| {
                item.bound_to_agent
                    || !item.skill.is_global
                    || (reach.get(&item.skill.id).is_some_and(|r| r.reaches(agent_created_at))
                        && !optout.contains(&(item.skill.id.clone(), agent_id.to_string())))
            })
            .map(|item| item.skill)
            .collect();
        // reagentx P1 on PR #2639: `has_own_skill_refs` must be decided
        // BEFORE unioning in the bundle's referenced skills below — it
        // reflects only the agent's OWN direct binds. Mandatory ABF means
        // every agent has a bundle, so if a bundle's private skill alone
        // could flip this flag, a legacy-only agent bound to any bundle
        // that happens to reference one private skill would silently lose
        // every `db_agent_skills` entry, with no action taken on the agent
        // itself. The "own refs are authoritative" path is meant strictly
        // for the agent's own binds (see `own_refs_take_over_entirely_and_discard_legacy_skills`).
        let has_own_skill_refs = visible_skills.iter().any(|s| !s.is_global);
        // Composable model v2 (docs/specs/SPEC_BUNDLE_AS_CONTAINER_V2_2026_08_17.md,
        // GH issue #2024 item 3): union in the agent's bound bundle's own
        // referenced skills too — without this, db_bundle_skills_ref would
        // be exactly as inert at launch as the bundle's old inline `skills`
        // JSON column always was. Deduped by id since a global skill is
        // already visible via both `skill_list` above and
        // `bundle_skill_list` below. Happens AFTER the has_own decision —
        // bundle-referenced skills still appear in the final list, they
        // just never trigger the "discard legacy" path on their own.
        self.managed_union_bundle_refs(catalog, bundle_store, agent_id, &mut visible_skills);
        // An archived learned skill leaves every index, whoever is bound to it.
        let archived = catalog.learned_skill_archived_ids().unwrap_or_default();
        visible_skills.retain(|skill| !archived.contains(&skill.id));
        if has_own_skill_refs {
            crate::backend::agent_config::skills_to_agent_skills(&visible_skills, agent_id)
        } else {
            let mut merged = legacy_skills;
            merged.extend(crate::backend::agent_config::skills_to_agent_skills(&visible_skills, agent_id));
            merged
        }
    }

    /// List every GLOBAL skill — Memory → Skills. Unlike
    /// `skill_list`, this takes no `agent_id` and never includes an agent's
    /// private skills; it backs the window-scoped `skill.catalog.*` MuxAPI
    /// (no `check_s1`, so there is no agent context to scope by). Each row
    /// carries `bound_count` — how many agents currently hold a
    /// `db_agent_skills_ref` to it — per
    /// SPEC_V1_MCP_SKILLS_PRIMITIVES_2026_06_30.md §8 ("used by N agents"),
    /// tracked as gap #2 of #1960.
    pub fn skill_list_global(&self, catalog: &Store) -> Result<Vec<SkillCatalogItem>, StoreError> {
        let (reach, sources, apps) = (catalog.skill_reach_map()?, catalog.skill_source_map()?, catalog.skill_app_map()?);
        Ok(self
            .managed_list_global::<Skill>(catalog)?
            .into_iter()
            .map(|(skill, bound_count)| {
                let r = reach.get(&skill.id).copied().unwrap_or_default();
                let (source, app) = (sources.get(&skill.id).cloned(), apps.get(&skill.id).cloned());
                SkillCatalogItem { skill, bound_count, all_agents: r.all_agents, new_agents: r.new_agents_since > 0, source, app }
            })
            .collect())
    }

    /// Catalog-tier sibling of `skill_list` (above) — same `bound_to_agent` shape, but deliberately GLOBAL ROWS ONLY, unlike `skill_list`'s UNION
    /// with `agent_id`'s own private skills. Backs `skill.catalog.list_for_agent`,
    /// which — like every other `skill.catalog.*` command — has no
    /// `check_s1`, so `agent_id` here is caller-supplied and unverified.
    /// Returning private skill rows (whose `content`/`description`/`trigger`
    /// can carry sensitive agent-authored material) for an arbitrary
    /// caller-chosen `agent_id` would let any window connection read any
    /// agent's private skills. Global rows carry nothing per-agent-secret —
    /// they're already fully visible via `skill_list_global` (Memory →
    /// Skills) — so exposing them alongside a caller-chosen agent's bind
    /// status is safe. reagentx P0 on PR #2329.
    pub fn skill_list_global_for_agent(&self, catalog: &Store, bundle_store: &Store, agent_id: &str) -> Result<Vec<SkillListItem>, StoreError> {
        let (reach, optout, via) = (catalog.skill_reach_map()?, catalog.skill_optout_set_all()?, self.skill_ids_via_bundles(catalog, bundle_store, agent_id));
        let agent_created_at = self.agent_def_get(agent_id).ok().flatten().map_or(0, |d| d.created_at);
        Ok(self
            .managed_list_global_for_agent::<Skill>(catalog, agent_id)?
            .into_iter()
            .map(|(skill, bound_to_agent)| {
                let reaches = reach.get(&skill.id).is_some_and(|r| r.reaches(agent_created_at));
                let opted_out = reaches && optout.contains(&(skill.id.clone(), agent_id.to_string()));
                SkillListItem { via_bundle: via.contains(&skill.id), skill, bound_to_agent, reached: reaches && !opted_out, opted_out }
            })
            .collect())
    }

    /// Get a standalone skill by id.
    pub fn skill_get(&self, id: &str) -> Result<Option<Skill>, StoreError> {
        self.managed_get::<Skill>(id)
    }

    /// Delete a standalone skill and purge its ref rows (both agent- and
    /// bundle-level). Returns true if deleted.
    pub fn skill_delete(&self, catalog: &Store, id: &str) -> Result<bool, StoreError> {
        let deleted = self.managed_delete::<Skill>(catalog, id)?;
        // Its reach, source, computer-use files and opt-outs go with it.
        catalog.skill_catalog_forget(id)?;
        Ok(deleted)
    }

    /// Bind a skill to an agent (insert ref row). Idempotent — binding an
    /// already-bound pair is a silent no-op success.
    ///
    /// Errors if `agent_id` isn't a LOCAL agent:
    /// `db_agent_skills_ref.agent_id` has an ON-enforced FK to
    /// `db_agents(id)` (store.rs; was `db_agent_definitions(id)` before
    /// Phase 3c, #3088), but Memory's agent
    /// picker (`ListAgentDefinitionsCommand` → `agent_def_list()`) also
    /// lists cross-channel agents that only exist in another channel's
    /// local database. Binding one of those would otherwise have the FK
    /// silently swallow the `INSERT OR IGNORE` — indistinguishable, by
    /// affected-row-count alone, from the equally-silent "already bound"
    /// case — reporting success while creating nothing. reagentx P1, PR
    /// #2315.
    pub fn skill_bind(&self, catalog: &Store, agent_id: &str, skill_id: &str) -> Result<(), StoreError> {
        self.managed_bind_agent::<Skill>(catalog, agent_id, skill_id)
    }

    /// Unbind a skill from an agent. Returns true if a row was removed.
    pub fn skill_unbind(&self, agent_id: &str, skill_id: &str) -> Result<bool, StoreError> {
        self.managed_unbind::<Skill>(Owner::Agent, agent_id, skill_id)
    }

    /// Atomically upsert a skill enforcing per-agent name uniqueness, and (when
    /// `bind_new`) bind it to the agent — all in one transaction so concurrent
    /// `skill.upsert` calls for the same name can't both pass a separate check
    /// and insert duplicates (the check+write is not split across lock releases).
    /// Returns `StoreError::Other` ("… already bound to this agent") if another
    /// skill visible to the agent (bound or global) already uses the name.
    pub fn skill_upsert_unique(
        &self,
        catalog: &Store,
        agent_id: &str,
        skill: &Skill,
        bind_new: bool,
    ) -> Result<(), StoreError> {
        self.managed_upsert_unique(catalog, Owner::Agent, agent_id, skill, bind_new, None)
    }

    /// Atomically upsert a GLOBAL skill enforcing catalog-wide name
    /// uniqueness (no `agent_id` — unlike `skill_upsert_unique`, this checks
    /// for a duplicate name among *every* global row, not just those visible
    /// to one agent). Same defense-in-depth as
    /// `McpServer::mcp_server_upsert_unique_global` (reagent P1 on #1948) —
    /// two same-named global skills would at minimum produce a confusing
    /// duplicate bullet in the assembled CLAUDE.md skills index.
    /// `skill.is_global` must already be `true`; caller's job.
    pub fn skill_upsert_unique_global(&self, skill: &Skill) -> Result<(), StoreError> {
        self.managed_upsert_unique_global(skill)
    }

    // ── Migration-only raw access (Phase 2 of SPEC_DURABLE_BINDINGS_2026_09_10.md) ──
    // Bypasses the ordinary uniqueness/ownership validation on purpose: the
    // carry-across migration has already made its own dedup decision (which
    // survives, which gets a fresh id) before calling these, and re-running
    // that validation here would both be redundant and, for a private row,
    // actively wrong — `skill_upsert_unique_global` hardcodes `is_global = 1`,
    // which a private row must not get. Not for use outside a migration.

    /// Every row in this store's `db_skills`, global and private alike, with
    /// no accessibility filtering. Ordinary app code never needs this — it is
    /// always scoped by agent/bundle accessibility — which is exactly why no
    /// such method existed before the carry-across migration needed one.
    pub(crate) fn skill_list_all_raw(&self) -> Result<Vec<Skill>, StoreError> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT id, name, trigger, skill_type, description, content, is_global, created_at, updated_at
             FROM db_skills",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok(Skill {
                id: row.get(0)?,
                name: row.get(1)?,
                trigger: row.get(2)?,
                skill_type: row.get(3)?,
                description: row.get(4)?,
                content: row.get(5)?,
                is_global: row.get::<_, i64>(6)? != 0,
                created_at: row.get(7)?,
                updated_at: row.get(8)?,
            })
        })?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        Ok(out)
    }

    /// Insert `skill` verbatim — including its `is_global` flag, which
    /// `skill_upsert_unique_global` would otherwise force to `true`. `INSERT
    /// OR IGNORE`: idempotent against a re-run migrating the same row twice
    /// (by id), never overwrites an existing row.
    /// Returns 1 if a row was actually inserted, 0 if `OR IGNORE` found one
    /// already there under this id — the caller's signal for whether this
    /// was a genuinely new carry or an idempotent re-run no-op.
    pub(crate) fn skill_insert_raw(&self, skill: &Skill) -> Result<usize, StoreError> {
        let conn = self.conn.lock().unwrap();
        let rows = conn.execute(
            "INSERT OR IGNORE INTO db_skills
                (id, name, trigger, skill_type, description, content, is_global, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![
                skill.id,
                skill.name,
                skill.trigger,
                skill.skill_type,
                skill.description,
                skill.content,
                skill.is_global as i64,
                skill.created_at,
                skill.updated_at,
            ],
        )?;
        Ok(rows)
    }

    /// The first existing GLOBAL row matching `name` alone, for the
    /// migration's first-wins dedup among global skills that aren't a
    /// recognized starter (those converged on a fixed id derived from their
    /// trigger instead — see `0031_carry_skills_and_mcp_servers_to_identity_store`).
    ///
    /// Name-only, not `(name, skill_type)` — matching `idx_ids_skills_global_name`
    /// (`IDENTITY_STORE_SCHEMA_VERSION` v8, `SPEC_DURABLE_BINDINGS_2026_09_10.md`
    /// §5.4, Codex P1 on PR #3183): a `(name, skill_type)`-scoped re-query
    /// would miss the actual winner whenever two channels' carries collide on
    /// name but not type — the insert that failed did so because of the
    /// name-only constraint, so the re-query must match the constraint that
    /// actually fired, or it finds nothing, falls through to the
    /// unrelated-PK-collision branch, and mints a fresh id whose insert
    /// SILENTLY no-ops against the same name constraint (`INSERT OR IGNORE`),
    /// leaving a local ref rewritten to an id the identity store never
    /// actually holds — the skill vanishes the moment reads redirect there.
    pub(crate) fn skill_find_global_by_name(&self, name: &str) -> Result<Option<Skill>, StoreError> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT id, name, trigger, skill_type, description, content, is_global, created_at, updated_at
             FROM db_skills
             WHERE is_global = 1 AND name = ?1
             LIMIT 1",
        )?;
        let result = stmt.query_row(params![name], |row| {
            Ok(Skill {
                id: row.get(0)?,
                name: row.get(1)?,
                trigger: row.get(2)?,
                skill_type: row.get(3)?,
                description: row.get(4)?,
                content: row.get(5)?,
                is_global: row.get::<_, i64>(6)? != 0,
                created_at: row.get(7)?,
                updated_at: row.get(8)?,
            })
        });
        match result {
            Ok(s) => Ok(Some(s)),
            Err(rusqlite::Error::QueryReturnedNoRows) => Ok(None),
            Err(e) => Err(e.into()),
        }
    }

    /// Repoint every ref row (agent- and bundle-level) naming `old_id` to
    /// `new_id` instead, on THIS store only. Called by the carry-across
    /// migration after it decides a skill's row must live under a different
    /// id in the identity store than it does locally — without this, the ref
    /// row would name an id that no longer resolves anywhere once catalog
    /// reads redirect to the identity store (Phase 2's whole point).
    ///
    /// INSERT-survivor-then-DELETE-old, not a blind `UPDATE`: the PK
    /// `(agent_id, skill_id)`/`(bundle_id, skill_id)` collides whenever this
    /// exact owner already independently held a ref to `new_id` too — not
    /// vanishingly unlikely once two DIFFERENT catalog rows (not just two
    /// copies of the same one) can converge onto one survivor, which is
    /// exactly what `m0033_narrow_skill_global_uniqueness_index`'s dedup
    /// does (an owner can easily have bound BOTH of two same-name,
    /// different-`skill_type` skills before the collision was discovered).
    /// A plain `UPDATE OR IGNORE` left that case's old-id row untouched
    /// (documented at the time as an acceptable no-op — ReAgent P1, PR
    /// #3181, round 2) — but a caller that then deletes the OLD catalog row
    /// (as `m0033` does, right after this rewrite) turns that "no-op" into a
    /// permanently dangling ref pointing at an id nothing resolves anymore,
    /// even within the current channel (Codex P2, PR #3183). Insert-then-
    /// delete instead: `INSERT OR IGNORE` the survivor binding for every
    /// owner who held `old_id` (already-bound owners no-op harmlessly, same
    /// as before), then unconditionally `DELETE` every `old_id` row — so the
    /// owner ends up bound to the survivor either way, never left pointing
    /// at a name that's about to stop existing. Returns the number of
    /// `old_id` ref rows resolved (0 if none named `old_id`, distinct from
    /// "the call itself no-oped").
    pub(crate) fn skill_rewrite_ref_id(&self, old_id: &str, new_id: &str) -> Result<usize, StoreError> {
        if old_id == new_id {
            return Ok(0);
        }
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT OR IGNORE INTO db_agent_skills_ref (agent_id, skill_id)
                SELECT agent_id, ?2 FROM db_agent_skills_ref WHERE skill_id = ?1",
            params![old_id, new_id],
        )?;
        let agent = conn.execute("DELETE FROM db_agent_skills_ref WHERE skill_id = ?1", params![old_id])?;
        conn.execute(
            "INSERT OR IGNORE INTO db_bundle_skills_ref (bundle_id, skill_id)
                SELECT bundle_id, ?2 FROM db_bundle_skills_ref WHERE skill_id = ?1",
            params![old_id, new_id],
        )?;
        let bundle = conn.execute("DELETE FROM db_bundle_skills_ref WHERE skill_id = ?1", params![old_id])?;
        Ok(agent + bundle)
    }

    /// Return true if the given skill is accessible to the agent (global or bound).
    /// Used for read and delete access checks.
    pub fn skill_is_accessible_to(&self, catalog: &Store, agent_id: &str, skill_id: &str) -> Result<bool, StoreError> {
        self.managed_is_accessible_to::<Skill>(catalog, Owner::Agent, agent_id, skill_id)
    }

    /// Return true if the agent has a direct ref binding to this skill (for delete/mutation).
    /// Global skills are excluded — use the is_global guard separately.
    pub fn skill_is_bound_to(&self, agent_id: &str, skill_id: &str) -> Result<bool, StoreError> {
        self.managed_is_bound_to::<Skill>(Owner::Agent, agent_id, skill_id)
    }

    // ── Bundle-level references (composable model v2) ──────────────────
    // docs/specs/SPEC_BUNDLE_AS_CONTAINER_V2_2026_08_17.md, GH issue #2024
    // item 3. Mirror the agent-level methods above exactly, keyed by
    // bundle_id via db_bundle_skills_ref instead of agent_id/db_agent_skills_ref.

    /// Bundle-level sibling of `skill_list` — this bundle's own (referenced)
    /// and global skills, each annotated with whether this specific bundle
    /// holds the `db_bundle_skills_ref` row.
    pub fn bundle_skill_list(&self, catalog: &Store, bundle_id: &str) -> Result<Vec<SkillBundleListItem>, StoreError> {
        Ok(self
            .managed_list::<Skill>(catalog, Owner::Bundle, bundle_id)?
            .into_iter()
            .map(|(skill, bound_to_bundle)| SkillBundleListItem { skill, bound_to_bundle })
            .collect())
    }

    /// Bind a skill to a bundle (insert ref row). Idempotent.
    ///
    /// `id_store` (NOT `self`) is where bundle existence is checked: bundles
    /// are written through the shared store, and `self`'s own `db_bundles`
    /// copy is essentially always empty in production, so checking there made
    /// "bundle not found" fire for every real bundle (PR #2639). `catalog` is where
    /// `db_skills` is authoritative — see `managed_bind_bundle`'s doc
    /// comment for why it now ALSO checks skill existence there (Part A of
    /// SPEC_DURABLE_BINDINGS_2026_09_10.md §5.4 dropped this table's
    /// `skill_id` FK).
    pub fn bundle_skill_bind(&self, catalog: &Store, id_store: &Store, bundle_id: &str, skill_id: &str) -> Result<(), StoreError> {
        self.managed_bind_bundle::<Skill>(catalog, id_store, bundle_id, skill_id)
    }

    /// Atomically create a NEW, PRIVATE (never global) skill scoped and
    /// bound directly to a bundle, enforcing bundle-scoped name uniqueness
    /// — the bundle-level analog of `skill_upsert_unique`. Binding can only
    /// reference global skills (binding another entity's private one would
    /// hand this bundle read access to it); a bundle can bind a global skill,
    /// or hold a private skill of its own (PR #2639).
    pub fn bundle_skill_upsert_unique(
        &self,
        catalog: &Store,
        id_store: &Store,
        bundle_id: &str,
        skill: &Skill,
        bind_new: bool,
    ) -> Result<(), StoreError> {
        self.managed_upsert_unique_for_bundle(catalog, id_store, bundle_id, skill, bind_new)
    }

    /// Unbind a skill from a bundle. Returns true if a row was removed.
    pub fn bundle_skill_unbind(&self, bundle_id: &str, skill_id: &str) -> Result<bool, StoreError> {
        self.managed_unbind::<Skill>(Owner::Bundle, bundle_id, skill_id)
    }

    /// Return true if the given skill is accessible to the bundle (global or
    /// bundle-bound). Mirrors `skill_is_accessible_to`.
    pub fn bundle_skill_is_accessible_to(&self, catalog: &Store, bundle_id: &str, skill_id: &str) -> Result<bool, StoreError> {
        self.managed_is_accessible_to::<Skill>(catalog, Owner::Bundle, bundle_id, skill_id)
    }

    /// Return true if the bundle has a direct ref binding to this skill
    /// (global excluded). Mirrors `skill_is_bound_to` — used for
    /// edit/delete-ownership checks, as opposed to
    /// `bundle_skill_is_accessible_to`'s broader read-access check.
    pub fn bundle_skill_is_bound_to(&self, bundle_id: &str, skill_id: &str) -> Result<bool, StoreError> {
        self.managed_is_bound_to::<Skill>(Owner::Bundle, bundle_id, skill_id)
    }
}

#[cfg(test)]
mod effective_skills_tests {
    use super::*;
    use crate::backend::storage::store::AgentDefinition;

    pub(super) fn make_store() -> Store {
        Store::open_in_memory().unwrap()
    }

    fn insert_agent(store: &Store, id: &str) {
        let mut def = AgentDefinition {
            slug: String::new(),
            ..crate::backend::storage::agents::test_agent_def(id, "Test Agent", "claude", "host", 1_700_000_000_000, "")
        };
        store.agent_def_insert(&mut def).unwrap();
    }

    pub(super) fn global_skill(id: &str, name: &str) -> Skill {
        Skill {
            id: id.to_string(),
            name: name.to_string(),
            trigger: String::new(),
            skill_type: "prompt".to_string(),
            description: format!("{name} description"),
            content: format!("{name} content"),
            is_global: true,
            created_at: 1_700_000_000_000,
            updated_at: 1_700_000_000_000,
        }
    }

    #[test]
    fn falls_back_to_legacy_plus_globals_when_agent_has_no_own_refs() {
        let store = make_store();
        insert_agent(&store, "agent-1");

        store.agent_skill_insert(&AgentSkill {
            id: "legacy-1".to_string(),
            agent_id: "agent-1".to_string(),
            name: "Legacy Skill".to_string(),
            trigger: "legacy".to_string(),
            skill_type: "prompt".to_string(),
            description: "legacy description".to_string(),
            content: "legacy content".to_string(),
            created_at: 1_700_000_000_000,
        }).unwrap();

        store.skill_upsert_unique_global(&global_skill("global-1", "Global Skill")).unwrap();
        store.skill_bind(&store, "agent-1", "global-1").unwrap();
        // A bound global is not an own skill -- has_own_skill_refs must stay false.

        let effective = store.effective_skills(&store, &store, "agent-1");
        let names: Vec<&str> = effective.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(names.len(), 2, "expected legacy + global, got: {names:?}");
        assert!(names.contains(&"Legacy Skill"));
        assert!(names.contains(&"Global Skill"));
    }

    #[test]
    fn own_refs_take_over_entirely_and_discard_legacy_skills() {
        let store = make_store();
        insert_agent(&store, "agent-1");

        store.agent_skill_insert(&AgentSkill {
            id: "legacy-1".to_string(),
            agent_id: "agent-1".to_string(),
            name: "Legacy Skill".to_string(),
            trigger: "legacy".to_string(),
            skill_type: "prompt".to_string(),
            description: "legacy description".to_string(),
            content: "legacy content".to_string(),
            created_at: 1_700_000_000_000,
        }).unwrap();

        store.skill_upsert_unique_global(&global_skill("global-1", "Global Skill")).unwrap();
        store.skill_bind(&store, "agent-1", "global-1").unwrap();

        // Bind a NEW (non-global) skill to agent-1 -- this must flip
        // has_own_skill_refs to true and discard the legacy skill entirely.
        let own_skill = Skill {
            id: "own-1".to_string(),
            name: "Own Skill".to_string(),
            trigger: String::new(),
            skill_type: "agent-skill".to_string(),
            description: "own description".to_string(),
            content: "own content".to_string(),
            is_global: false,
            created_at: 1_700_000_000_000,
            updated_at: 1_700_000_000_000,
        };
        store.skill_upsert_unique(&store, "agent-1", &own_skill, true).unwrap();

        let effective = store.effective_skills(&store, &store, "agent-1");
        let names: Vec<&str> = effective.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(names.len(), 2, "expected own + global, legacy discarded, got: {names:?}");
        assert!(names.contains(&"Own Skill"));
        assert!(names.contains(&"Global Skill"));
        assert!(!names.contains(&"Legacy Skill"), "legacy skill must be discarded once own refs exist");
    }

    #[test]
    fn agent_skill_format_survives_the_merge_with_correct_skill_type() {
        // Regression for PR #2322: an agent-skill-format skill materialized
        // via effective_skills must retain skill_type == "agent-skill" so
        // build_config_files still branches it to SKILL.md, not a slash
        // command.
        let store = make_store();
        insert_agent(&store, "agent-1");

        let own_skill = Skill {
            id: "own-1".to_string(),
            name: "Deploy Checklist".to_string(),
            trigger: String::new(),
            skill_type: "agent-skill".to_string(),
            description: "checklist".to_string(),
            content: "1. test\n2. deploy".to_string(),
            is_global: false,
            created_at: 1_700_000_000_000,
            updated_at: 1_700_000_000_000,
        };
        store.skill_upsert_unique(&store, "agent-1", &own_skill, true).unwrap();

        let effective = store.effective_skills(&store, &store, "agent-1");
        assert_eq!(effective.len(), 1);
        assert_eq!(effective[0].skill_type, "agent-skill");
    }

    pub(super) fn insert_agent_with_bundle(store: &Store, id: &str, memory_id: &str) {
        let mut def = AgentDefinition {
            slug: String::new(),
            ..crate::backend::storage::agents::test_agent_def(id, "Test Agent", "claude", "host", 1_700_000_000_000, "")
        };
        store.agent_def_insert(&mut def).unwrap();
        store.agent_bundles_set(id, &[memory_id.to_string()]).unwrap();
    }

    pub(super) fn insert_test_bundle(store: &Store, id: &str) {
        store
            .bundle_upsert(&crate::backend::storage::bundles::Bundle {
                id: id.to_string(),
                name: format!("Bundle {id}"),
                description: String::new(),
                is_blank: false,
                is_global: false,
                provider: "claude".to_string(),
                model: "anthropic".to_string(),
                instructions: String::new(),
                instructions_by_provider: "{}".to_string(),
                context_files: "[]".to_string(),
                mcp_servers: "[]".to_string(),
                skills: "[]".to_string(),
                sort_order: 0,
                created_at: 1_700_000_000_000,
                updated_at: 1_700_000_000_000,
                is_system: false,
            })
            .unwrap();
    }

    /// Composable model v2 (docs/specs/SPEC_BUNDLE_AS_CONTAINER_V2_2026_08_17.md,
    /// GH issue #2024 item 3): a skill referenced by the agent's OWN bound
    /// bundle (not the agent itself) must show up in effective_skills —
    /// otherwise the new bundle-level ref tables are inert at launch, same
    /// as the bug this whole feature exists to fix (see
    /// `write_agent_config_files`'s doc comment on why this must be a
    /// single source of truth shared with the RPC handler).
    #[test]
    fn effective_skills_includes_the_bound_bundles_referenced_skills() {
        let store = make_store();
        insert_test_bundle(&store, "bundle-1");
        insert_agent_with_bundle(&store, "agent-1", "bundle-1");

        let bundle_skill = Skill {
            id: "bundle-skill-1".to_string(),
            name: "Bundle Skill".to_string(),
            trigger: String::new(),
            skill_type: "prompt".to_string(),
            description: String::new(),
            content: "content".to_string(),
            is_global: false,
            created_at: 1_700_000_000_000,
            updated_at: 1_700_000_000_000,
        };
        // Upserted under an unrelated agent context, then bound to the
        // BUNDLE (not to agent-1 directly) — simulates a skill added via
        // the bundle editor, not the agent's own Stash.
        store.skill_upsert_unique(&store, "some-other-context", &bundle_skill, false).unwrap();
        store.bundle_skill_bind(&store, &store, "bundle-1", "bundle-skill-1").unwrap();

        let effective = store.effective_skills(&store, &store, "agent-1");
        let names: Vec<&str> = effective.iter().map(|s| s.name.as_str()).collect();
        assert!(
            names.contains(&"Bundle Skill"),
            "a skill referenced only by the agent's bound bundle must still be effective: {names:?}"
        );
    }

    /// The channel that deletes an entry drops its picks and refs; another channel still has both.
    #[test]
    fn a_deleted_bundles_skills_reach_no_agent_in_any_channel_until_it_is_restored() {
        let (channel, bundles) = (make_store(), make_store());
        insert_test_bundle(&channel, "g1");
        insert_agent_with_bundle(&channel, "agent-1", "g1");
        insert_test_bundle(&bundles, "g1");
        let live = crate::backend::storage::bundles::Bundle { is_global: true, ..bundles.bundle_get("g1").unwrap().unwrap() };
        bundles.bundle_upsert_with_version(&live, "armory-ui", "", "human", "{}").unwrap();
        let skill = Skill {
            id: "s1".to_string(),
            name: "Going".to_string(),
            trigger: String::new(),
            skill_type: "prompt".to_string(),
            description: String::new(),
            content: "content".to_string(),
            is_global: false,
            created_at: 1,
            updated_at: 1,
        };
        channel.skill_upsert_unique(&channel, "some-other-context", &skill, false).unwrap();
        channel.bundle_skill_bind(&channel, &bundles, "g1", "s1").unwrap();
        let reaches = || {
            let effective = channel.effective_skills(&channel, &bundles, "agent-1").iter().any(|s| s.name == "Going");
            assert_eq!(channel.skill_ids_via_bundles(&channel, &bundles, "agent-1").contains("s1"), effective);
            effective
        };
        assert!(reaches());

        assert!(bundles.bundle_delete("g1").unwrap());
        assert!(!reaches(), "nothing of a deleted entry");
        let refused = channel.bundle_skill_bind(&channel, &bundles, "g1", "s1").unwrap_err().to_string();
        assert!(refused.contains("bundle g1 not found"), "{refused}");

        bundles.bundle_upsert_with_version(&live, "armory-ui", "", "revert", "{}").unwrap();
        assert!(reaches(), "restored, they are back");
    }

    /// End-to-end proof of the reagentx P1 fix, mirrored from
    /// mcp_servers.rs's identical test: a skill created via
    /// `bundle_skill_upsert_unique` reaches a spawned agent's effective
    /// skill list.
    #[test]
    fn effective_skills_includes_a_bundle_owned_private_skill_created_via_upsert_unique() {
        let store = make_store();
        insert_test_bundle(&store, "bundle-1");
        insert_agent_with_bundle(&store, "agent-1", "bundle-1");

        let bundle_skill = Skill {
            id: "bundle-own-skill".to_string(),
            name: "Bundle-Owned Skill".to_string(),
            trigger: String::new(),
            skill_type: "prompt".to_string(),
            description: String::new(),
            content: "content".to_string(),
            is_global: true, // ignored — upsert_unique forces is_global=false
            created_at: 1_700_000_000_000,
            updated_at: 1_700_000_000_000,
        };
        store.bundle_skill_upsert_unique(&store, &store, "bundle-1", &bundle_skill, true).unwrap();

        let effective = store.effective_skills(&store, &store, "agent-1");
        let names: Vec<&str> = effective.iter().map(|s| s.name.as_str()).collect();
        assert!(
            names.contains(&"Bundle-Owned Skill"),
            "a bundle-owned private skill created via bundle_skill_upsert_unique must reach the agent's effective skills: {names:?}"
        );
    }

    /// reagentx P1 on PR #2639: `has_own_skill_refs` must reflect ONLY the
    /// agent's own direct binds, never a bundle-referenced skill — mandatory
    /// ABF means every agent has a bundle, so if a bundle's private skill
    /// alone could flip this flag, a legacy-only agent bound to ANY bundle
    /// that happens to reference one private skill would silently lose all
    /// of its `db_agent_skills` entries the moment someone edits that
    /// bundle, with no action taken on the agent itself. The bundle's
    /// referenced skill must still appear in the result (it's not excluded)
    /// — it just must not trigger the "own refs are authoritative, discard
    /// legacy" path on its own.
    #[test]
    fn a_bundle_referenced_private_skill_does_not_discard_the_agents_own_legacy_skills() {
        let store = make_store();
        insert_test_bundle(&store, "bundle-1");
        insert_agent_with_bundle(&store, "agent-1", "bundle-1");

        store.agent_skill_insert(&AgentSkill {
            id: "legacy-1".to_string(),
            agent_id: "agent-1".to_string(),
            name: "Legacy Skill".to_string(),
            trigger: "legacy".to_string(),
            skill_type: "prompt".to_string(),
            description: "legacy description".to_string(),
            content: "legacy content".to_string(),
            created_at: 1_700_000_000_000,
        }).unwrap();

        let bundle_private_skill = Skill {
            id: "bundle-private-1".to_string(),
            name: "Bundle Private Skill".to_string(),
            trigger: String::new(),
            skill_type: "prompt".to_string(),
            description: String::new(),
            content: "content".to_string(),
            is_global: false,
            created_at: 1_700_000_000_000,
            updated_at: 1_700_000_000_000,
        };
        store.skill_upsert_unique(&store, "some-other-context", &bundle_private_skill, false).unwrap();
        store.bundle_skill_bind(&store, &store, "bundle-1", "bundle-private-1").unwrap();
        // agent-1 itself has NO own db_skills ref — only its bundle does.

        let effective = store.effective_skills(&store, &store, "agent-1");
        let names: Vec<&str> = effective.iter().map(|s| s.name.as_str()).collect();
        assert!(
            names.contains(&"Legacy Skill"),
            "a bundle-referenced private skill must not silently discard the agent's own legacy skills: {names:?}"
        );
        assert!(
            names.contains(&"Bundle Private Skill"),
            "the bundle-referenced skill must still be included, just not treated as agent-authoritative: {names:?}"
        );
    }

    #[test]
    fn effective_skills_does_not_duplicate_a_global_skill_visible_via_both_agent_and_bundle() {
        let store = make_store();
        insert_test_bundle(&store, "bundle-1");
        insert_agent_with_bundle(&store, "agent-1", "bundle-1");
        store.skill_upsert_unique_global(&global_skill("global-1", "Global Skill")).unwrap();
        store.skill_bind(&store, "agent-1", "global-1").unwrap();
        store.bundle_skill_bind(&store, &store, "bundle-1", "global-1").unwrap();

        let effective = store.effective_skills(&store, &store, "agent-1");
        let matches: Vec<_> = effective.iter().filter(|s| s.name == "Global Skill").collect();
        assert_eq!(matches.len(), 1, "a global skill visible via both the agent and its bundle must not be duplicated: {effective:?}");
    }
}

#[cfg(test)]
mod bundle_ref_tests {
    use super::*;
    use crate::backend::storage::bundles::Bundle;

    fn make_store() -> Store {
        Store::open_in_memory().unwrap()
    }

    fn insert_bundle(store: &Store, id: &str) {
        store
            .bundle_upsert(&Bundle {
                id: id.to_string(),
                name: format!("Bundle {id}"),
                description: String::new(),
                is_blank: false,
                is_global: false,
                provider: "claude".to_string(),
                model: "anthropic".to_string(),
                instructions: String::new(),
                instructions_by_provider: "{}".to_string(),
                context_files: "[]".to_string(),
                mcp_servers: "[]".to_string(),
                skills: "[]".to_string(),
                sort_order: 0,
                created_at: 1_700_000_000_000,
                updated_at: 1_700_000_000_000,
                is_system: false,
            })
            .unwrap();
    }

    fn skill(id: &str, name: &str, is_global: bool) -> Skill {
        Skill {
            id: id.to_string(),
            name: name.to_string(),
            trigger: String::new(),
            skill_type: "prompt".to_string(),
            description: String::new(),
            content: "content".to_string(),
            is_global,
            created_at: 1_700_000_000_000,
            updated_at: 1_700_000_000_000,
        }
    }

    #[test]
    fn bind_makes_a_private_skill_visible_in_bundle_skill_list() {
        let store = make_store();
        insert_bundle(&store, "bundle-1");
        store.skill_upsert_unique_global(&skill("skill-global", "Global", true)).unwrap();
        store
            .skill_upsert_unique(&store, "some-other-agent-context", &skill("skill-private", "Private", false), false)
            .unwrap_or(());

        let before = store.bundle_skill_list(&store, "bundle-1").unwrap();
        assert_eq!(before.len(), 1, "only the global skill should be visible before any bind: {before:?}");

        store.bundle_skill_bind(&store, &store, "bundle-1", "skill-private").unwrap();
        let after = store.bundle_skill_list(&store, "bundle-1").unwrap();
        assert_eq!(after.len(), 2, "private skill must now be visible after binding: {after:?}");
        let private_item = after.iter().find(|i| i.skill.id == "skill-private").expect("private skill present");
        assert!(private_item.bound_to_bundle);
    }

    #[test]
    fn bind_is_not_visible_to_a_different_bundle() {
        let store = make_store();
        insert_bundle(&store, "bundle-1");
        insert_bundle(&store, "bundle-2");
        store
            .skill_upsert_unique(&store, "ctx", &skill("skill-private", "Private", false), false)
            .unwrap_or(());
        store.bundle_skill_bind(&store, &store, "bundle-1", "skill-private").unwrap();

        let bundle2_list = store.bundle_skill_list(&store, "bundle-2").unwrap();
        assert!(
            bundle2_list.is_empty(),
            "a private skill bound to bundle-1 must not leak into bundle-2's list: {bundle2_list:?}"
        );
    }

    #[test]
    fn bind_errors_when_the_bundle_does_not_exist() {
        let store = make_store();
        store.skill_upsert_unique_global(&skill("skill-1", "S", true)).unwrap();
        let result = store.bundle_skill_bind(&store, &store, "no-such-bundle", "skill-1");
        assert!(result.is_err(), "binding to a nonexistent bundle must error, not silently no-op");
    }

    #[test]
    fn unbind_removes_the_ref_and_is_idempotent() {
        let store = make_store();
        insert_bundle(&store, "bundle-1");
        store
            .skill_upsert_unique(&store, "ctx", &skill("skill-private", "Private", false), false)
            .unwrap_or(());
        store.bundle_skill_bind(&store, &store, "bundle-1", "skill-private").unwrap();

        let removed = store.bundle_skill_unbind("bundle-1", "skill-private").unwrap();
        assert!(removed);
        assert!(store.bundle_skill_list(&store, "bundle-1").unwrap().is_empty());

        let removed_again = store.bundle_skill_unbind("bundle-1", "skill-private").unwrap();
        assert!(!removed_again, "unbinding an already-unbound pair returns false, not an error");
    }

    #[test]
    fn deleting_a_skill_purges_its_bundle_ref_too() {
        let store = make_store();
        insert_bundle(&store, "bundle-1");
        store
            .skill_upsert_unique(&store, "ctx", &skill("skill-private", "Private", false), false)
            .unwrap_or(());
        store.bundle_skill_bind(&store, &store, "bundle-1", "skill-private").unwrap();
        assert_eq!(store.bundle_skill_list(&store, "bundle-1").unwrap().len(), 1);

        store.skill_delete(&store, "skill-private").unwrap();
        assert!(
            store.bundle_skill_list(&store, "bundle-1").unwrap().is_empty(),
            "the bundle ref row must be purged when the underlying skill is deleted"
        );
    }

    /// reagentx P0 review on PR #2639: bundle existence must be checked
    /// against `id_store`, not `self` — see the identical test in
    /// mcp_servers.rs for the full reasoning, mirrored here for skills.
    #[test]
    fn bind_checks_bundle_existence_in_id_store_not_self() {
        let mstore = make_store();
        let id_store = make_store();
        insert_bundle(&id_store, "bundle-1");
        mstore.skill_upsert_unique_global(&skill("skill-1", "S", true)).unwrap();

        let result = mstore.bundle_skill_bind(&mstore, &id_store, "bundle-1", "skill-1");
        assert!(result.is_ok(), "must check bundle existence against id_store, not self: {result:?}");
    }

    #[test]
    fn bind_fails_when_bundle_exists_only_in_self_not_id_store() {
        let mstore = make_store();
        let id_store = make_store();
        insert_bundle(&mstore, "bundle-1");
        mstore.skill_upsert_unique_global(&skill("skill-1", "S", true)).unwrap();

        let result = mstore.bundle_skill_bind(&mstore, &id_store, "bundle-1", "skill-1");
        assert!(
            result.is_err(),
            "a bundle only present in self's non-authoritative copy must not satisfy the id_store check: {result:?}"
        );
    }

    /// reagentx P1 review on PR #2639: the missing "give this bundle its
    /// own skill" path — see the identical test in mcp_servers.rs.
    #[test]
    fn upsert_unique_creates_a_new_private_skill_bound_to_the_bundle() {
        let store = make_store();
        insert_bundle(&store, "bundle-1");

        store
            .bundle_skill_upsert_unique(&store, &store, "bundle-1", &skill("new-skill", "Bundle-Only Skill", true), true)
            .unwrap();

        let list = store.bundle_skill_list(&store, "bundle-1").unwrap();
        let item = list.iter().find(|i| i.skill.id == "new-skill").expect("newly created skill present");
        assert!(item.bound_to_bundle);
        assert!(!item.skill.is_global, "upsert_unique must force is_global=false regardless of the input struct");
    }

    #[test]
    fn upsert_unique_rejects_a_duplicate_name_already_bound_to_the_bundle() {
        let store = make_store();
        insert_bundle(&store, "bundle-1");
        store.bundle_skill_upsert_unique(&store, &store, "bundle-1", &skill("skill-a", "Dup Name", true), true).unwrap();

        let result = store.bundle_skill_upsert_unique(&store, &store, "bundle-1", &skill("skill-b", "Dup Name", true), true);
        assert!(result.is_err(), "a second skill with the same name bound to the same bundle must be rejected");
    }

    #[test]
    fn is_accessible_to_reflects_global_and_bound_state() {
        let store = make_store();
        insert_bundle(&store, "bundle-1");
        store.skill_upsert_unique_global(&skill("skill-global", "Global", true)).unwrap();
        store
            .skill_upsert_unique(&store, "ctx", &skill("skill-private", "Private", false), false)
            .unwrap_or(());

        assert!(store.bundle_skill_is_accessible_to(&store, "bundle-1", "skill-global").unwrap());
        assert!(!store.bundle_skill_is_accessible_to(&store, "bundle-1", "skill-private").unwrap());
        store.bundle_skill_bind(&store, &store, "bundle-1", "skill-private").unwrap();
        assert!(store.bundle_skill_is_accessible_to(&store, "bundle-1", "skill-private").unwrap());
    }
}

#[cfg(test)]
mod rewrite_ref_id_and_delete_ordering_tests {
    use super::*;
    use crate::backend::storage::bundles::Bundle;

    fn make_store() -> Store {
        Store::open_in_memory().unwrap()
    }

    fn skill(id: &str, name: &str, is_global: bool) -> Skill {
        Skill {
            id: id.to_string(),
            name: name.to_string(),
            trigger: String::new(),
            skill_type: "prompt".to_string(),
            description: String::new(),
            content: "content".to_string(),
            is_global,
            created_at: 1_700_000_000_000,
            updated_at: 1_700_000_000_000,
        }
    }

    fn insert_agent(store: &Store, id: &str) {
        store
            .conn()
            .lock()
            .unwrap()
            .execute("INSERT INTO db_agents (id, name, provider) VALUES (?1, 'A', 'claude')", params![id])
            .unwrap();
    }

    fn insert_bundle(store: &Store, id: &str) {
        store
            .bundle_upsert(&Bundle {
                id: id.to_string(),
                name: format!("Bundle {id}"),
                description: String::new(),
                is_blank: false,
                is_global: false,
                provider: "claude".to_string(),
                model: "anthropic".to_string(),
                instructions: String::new(),
                instructions_by_provider: "{}".to_string(),
                context_files: "[]".to_string(),
                mcp_servers: "[]".to_string(),
                skills: "[]".to_string(),
                sort_order: 0,
                created_at: 1_700_000_000_000,
                updated_at: 1_700_000_000_000,
                is_system: false,
            })
            .unwrap();
    }

    fn raw_bind_agent(store: &Store, agent_id: &str, skill_id: &str) {
        store
            .conn()
            .lock()
            .unwrap()
            .execute(
                "INSERT INTO db_agent_skills_ref (agent_id, skill_id) VALUES (?1, ?2)",
                params![agent_id, skill_id],
            )
            .unwrap();
    }

    fn raw_bind_bundle(store: &Store, bundle_id: &str, skill_id: &str) {
        store
            .conn()
            .lock()
            .unwrap()
            .execute(
                "INSERT INTO db_bundle_skills_ref (bundle_id, skill_id) VALUES (?1, ?2)",
                params![bundle_id, skill_id],
            )
            .unwrap();
    }

    /// Codex P2, PR #3183: when an owner already holds a ref to BOTH the
    /// loser id and the survivor id (e.g. an agent independently bound two
    /// same-name-different-type skills before `m0033` discovered the
    /// collision), the old `UPDATE OR IGNORE` left the loser's ref row
    /// untouched — a caller that then deletes the loser catalog row (as
    /// `m0033` does) turns that into a permanently dangling ref. The fixed
    /// insert-then-delete version must leave the owner bound to ONLY the
    /// survivor.
    #[test]
    fn rewrite_resolves_a_ref_row_even_when_the_owner_already_holds_the_survivor_too() {
        let store = make_store();
        insert_agent(&store, "agent-1");
        raw_bind_agent(&store, "agent-1", "loser-id");
        raw_bind_agent(&store, "agent-1", "survivor-id");

        let rewritten = store.skill_rewrite_ref_id("loser-id", "survivor-id").unwrap();
        assert_eq!(rewritten, 1, "the loser ref row must be resolved (deleted, since the survivor was already bound)");

        assert!(store.skill_is_bound_to("agent-1", "survivor-id").unwrap());
        assert!(
            !store.skill_is_bound_to("agent-1", "loser-id").unwrap(),
            "no ref may still name the loser id after the rewrite — that id is about to be deleted from the catalog"
        );
    }

    /// Same scenario, bundle-level ref table.
    #[test]
    fn rewrite_resolves_a_bundle_ref_row_even_when_the_bundle_already_holds_the_survivor_too() {
        let store = make_store();
        insert_bundle(&store, "bundle-1");
        raw_bind_bundle(&store, "bundle-1", "loser-id");
        raw_bind_bundle(&store, "bundle-1", "survivor-id");

        let rewritten = store.skill_rewrite_ref_id("loser-id", "survivor-id").unwrap();
        assert_eq!(rewritten, 1);

        assert!(store.bundle_skill_is_bound_to("bundle-1", "survivor-id").unwrap());
        assert!(!store.bundle_skill_is_bound_to("bundle-1", "loser-id").unwrap());
    }

    /// The ordinary case (no pre-existing survivor ref) must still behave
    /// like a plain rename.
    #[test]
    fn rewrite_behaves_like_a_plain_rename_when_the_owner_has_no_prior_survivor_ref() {
        let store = make_store();
        insert_agent(&store, "agent-1");
        raw_bind_agent(&store, "agent-1", "old-id");

        let rewritten = store.skill_rewrite_ref_id("old-id", "new-id").unwrap();
        assert_eq!(rewritten, 1);
        assert!(store.skill_is_bound_to("agent-1", "new-id").unwrap());
        assert!(!store.skill_is_bound_to("agent-1", "old-id").unwrap());
    }

    /// Codex P1, PR #3183: `managed_delete` (via `skill_delete`) must delete
    /// the catalog row BEFORE purging refs, not after — so a catalog-delete
    /// failure never leaves a private row's refs already gone (which would
    /// make it permanently inaccessible and un-retryable, since the ordinary
    /// delete RPC's own pre-check depends on the very ref this would have
    /// already destroyed). Forces a real SQL error the same way
    /// `managed_upsert_unique_compensates_by_deleting_the_catalog_row_when_the_bind_fails`
    /// does (`managed.rs`'s own test) — dropping the catalog table, since
    /// `DELETE ... WHERE id = ?` on a missing row is not itself an error.
    #[test]
    fn skill_delete_leaves_refs_intact_when_the_catalog_delete_itself_fails() {
        let store = make_store();
        insert_agent(&store, "agent-1");
        store
            .skill_upsert_unique(&store, "agent-1", &skill("private-1", "Deploy", false), true)
            .unwrap();
        assert!(store.skill_is_bound_to("agent-1", "private-1").unwrap());

        store.conn().lock().unwrap().execute_batch("DROP TABLE db_skills;").unwrap();

        let result = store.skill_delete(&store, "private-1");
        assert!(result.is_err(), "the catalog delete must fail now that its table is gone");

        // Re-create db_skills (empty) so the ref-table read below works —
        // the point being verified is that the ref row was NEVER purged in
        // the first place, i.e. the failure above happened before any ref
        // mutation, not that the schema self-heals.
        store
            .conn()
            .lock()
            .unwrap()
            .execute_batch(
                "CREATE TABLE db_skills (
                    id TEXT PRIMARY KEY, name TEXT NOT NULL, trigger TEXT NOT NULL DEFAULT '',
                    skill_type TEXT NOT NULL DEFAULT 'prompt', description TEXT NOT NULL DEFAULT '',
                    content TEXT NOT NULL DEFAULT '', is_global INTEGER NOT NULL DEFAULT 0,
                    created_at INTEGER NOT NULL DEFAULT 0, updated_at INTEGER NOT NULL DEFAULT 0
                );",
            )
            .unwrap();
        assert!(
            store.skill_is_bound_to("agent-1", "private-1").unwrap(),
            "the ref row must still exist — a failed catalog delete must never strand a row with its bindings already purged"
        );
    }
}

#[cfg(test)]
#[path = "skills_scope_tests.rs"]
mod skills_scope_tests;
