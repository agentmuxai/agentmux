// Copyright 2025-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Agent subsystem — definitions, instances, and their lifecycle CRUD.
//!
//! Covers `agent_def_*` methods (template + user-clone definitions),
//! `instance_*` methods (per-launch instance rows, named-agent
//! continuation, identity-bound active-for-block resolution), the
//! `AgentDefinition` / `AgentInstance` structs, and the `InstanceStatus` enum.
//!
//! This file holds the types and defaults; the methods are in `definition`
//! (`agent_def_*`) and `instance` (`instance_*`), the shared column lists and
//! row mappers in `row`, slugs and name-keyed rows in `name_keys`, which of
//! an agent's two stored slugs is its slug in `canonical_slug`, the slugs it
//! answered to before a rename in `former_slugs`, the display names it was
//! renamed from (and the one resolver for both kinds) in `former_names`, and
//! the delete cascade in `purge`.
//!
//! Every method in both groups reads and writes `db_agents` only, as of the
//! agent-concept consolidation's definition flip
//! (`docs/specs/SPEC_AGENT_ARCHITECTURE_2026_05_27.md` Phase 3d) — the
//! instance side flipped first (Phase 3b, PR 2 of 4, #3080), the definition
//! side followed once the six agent-child tables' FK re-pointed to
//! `db_agents` (Phase 3c, PR 3 of 4, #3088) removed the reason
//! `agent_def_get` had to stay scoped to `db_agent_definitions`. Neither
//! legacy table has a live writer left in this file; the old `dual_write` module, which
//! used to mirror definition writes into `db_agents`, is gone — there is no
//! second table left to mirror into one from.
//!
//! `db_agent_definitions` and `db_agent_instances` are still physically
//! present in the schema (dropped in a later PR) — do not read either as a
//! live source anywhere in this file; every read here is `db_agents`.

use rusqlite::params;
use serde::{Deserialize, Serialize};

use super::error::StoreError;
use super::store::Store;
use crate::registry::RecordScope;

pub mod canonical_slug;
pub mod definition;
pub mod former_names;
pub mod former_slugs;
pub mod instance;
pub mod name_keys;
pub mod purge;
pub mod row;

pub(in crate::backend::storage) use canonical_slug::{canonical_slug, rows_with_canonical_slugs, SharedSlugs};
pub use former_slugs::FormerSlugOwner;
pub(super) use former_slugs::FormerSlugSet;
pub(crate) use former_slugs::FORMER_SLUGS_SCHEMA;
pub(super) use name_keys::FORMER_BRANCH_LABEL_TRIGGER;
pub use name_keys::AgentNameMatch;
#[cfg(test)]
pub(super) use name_keys::key_tombstones_for_tests;
#[cfg(test)]
pub(super) use purge::purge_agent_dependents_for_tests;
#[allow(unused_imports)]
use self::{canonical_slug::*, former_names::*, former_slugs::*, name_keys::*, purge::*, row::*};

/// A user-defined AI agent in the user's agent-definition catalog.
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct AgentDefinition {
    pub id: String,
    /// Stable, filesystem-safe identifier. Drives working directory,
    /// env var keys (AGENTMUX_AGENT_ID), and cross-references.
    /// NEVER changes after creation — distinct from `name` which is
    /// the renameable display. See
    /// docs/specs/SPEC_AGENT_IDENTITY_RESTRUCTURE_2026_04_14.md.
    #[serde(default)]
    pub slug: String,
    pub name: String,
    pub icon: String,
    pub provider: String,
    pub description: String,
    #[serde(default)]
    pub working_directory: String,
    #[serde(default)]
    pub shell: String,
    #[serde(default)]
    pub provider_flags: String,
    #[serde(default)]
    #[ts(type = "number")]
    pub auto_start: i64,
    #[serde(default)]
    #[ts(type = "number")]
    pub restart_on_crash: i64,
    #[serde(default)]
    #[ts(type = "number")]
    pub idle_timeout_minutes: i64,
    #[ts(type = "number")]
    pub created_at: i64,
    #[serde(default = "default_agent_type")]
    pub agent_type: String,
    #[serde(default)]
    pub environment: String,
    #[serde(default)]
    pub agent_bus_id: String,
    #[serde(default)]
    #[ts(type = "number")]
    pub is_seeded: i64,
    /// JSON-encoded per-provider account assignments
    /// (`{"github":"acct-id", …}`). Written by the Agent pane's Identity
    /// tab (`AgentIdentityPanel`) via `updateagent`, read back by
    /// `parseAgentAccounts` and consumed by startup credential
    /// resolution. (An older v6 comment called this deprecated in favour
    /// of `db_agent_identity_links`; that migration never completed — the
    /// JSON blob is still the live store, so the schema flatten keeps the
    /// column.)
    #[serde(default)]
    pub accounts: String,
    /// Parent definition id (db_agent_definitions.id). Empty string = root
    /// definition; non-empty = this agent was forked from another.
    /// Added in v6. See spec §Phase 1.
    #[serde(default)]
    pub parent_id: String,
    /// Label describing the branch (e.g. `"pr-422-review"`,
    /// `"experiment-refactor"`). Empty for root definitions and for
    /// branches that didn't set a label. Added in v6.
    #[serde(default)]
    pub branch_label: String,
    /// Last-modified timestamp (epoch ms). Set to `created_at` on insert
    /// and refreshed on every `agent_def_update`. Schema v2. `0` for
    /// rows written before v2 (until next update).
    #[serde(default)]
    #[ts(type = "number")]
    pub updated_at: i64,
    /// Per-user hide flag for seeded templates. `1` = the user clicked
    /// "Hide template" on the picker's `+ New from template` tier; the
    /// row stays on disk (templates are manifest-managed; deletion would
    /// fight re-seed) but the default `listagents` view filters it out.
    /// Reset to `0` by the agent-seed re-sync flow for any NEW template
    /// id newly added to the manifest, so a fresh template surfaces once
    /// even if a same-named one was previously hidden. Schema v3 (Phase
    /// 2 of `SPEC_AGENT_PICKER_TWO_TIER_2026_05_24.md` — Q2 Decision Y).
    /// User-owned rows (`is_seeded = 0`) MUST stay at `0` here; their
    /// removal path is `deleteagent`, not hide.
    #[serde(default)]
    #[ts(type = "number")]
    pub user_hidden: i64,
    /// Docker image to use when `agent_type == "container"`.
    /// e.g. `"ghcr.io/agentmuxai/agent-base:latest"`.
    /// Empty string for host agents. Schema v6.
    #[serde(default)]
    pub container_image: String,
    /// JSON array of volume mount specs for container agents.
    /// Each element is a string in Docker bind-mount format:
    /// `"source:target"` or `"source:target:options"`.
    /// Empty JSON array (`"[]"`) for host agents. Schema v6.
    #[serde(default = "default_container_volumes")]
    pub container_volumes: String,
    /// Stable Docker container name managed by the server.
    /// Set to `"agentmux-<slug>"` on first container spawn;
    /// empty for host agents. Schema v6.
    #[serde(default)]
    pub container_name: String,
    /// Inert. It was a per-agent opt-in to the CLI's global login when no
    /// account resolved at spawn; the spawn gate no longer reads it (an
    /// oauth-class agent with no bound account is always refused), no RPC
    /// sets it and no UI shows it. The column and this field stay only so
    /// the shared definition registry keeps the value older builds read
    /// (linkless agents were grandfathered to `1` there by migrations since retired).
    /// SPEC_MY_AGENTS_TILES_AUTH_AND_HISTORY_2026_10_03.md R10.
    #[serde(default)]
    #[ts(type = "number")]
    pub use_ambient_login: i64,
    /// Redirects this agent's harness (CLI) at a non-default model vendor
    /// backend — e.g. `"https://my-proxy.example.com"` for a `claude`-provider
    /// agent, injected into `ANTHROPIC_BASE_URL` at spawn time. Empty string
    /// (default) = use the harness's default vendor endpoint. Only settable
    /// when the resolved provider declares `ProviderConfig::base_url_env_var`
    /// (validated in `agent_define_core`) — see docs/specs for the harness
    /// vs. model-vendor concept this formalizes. Schema v15. Channel-local:
    /// does not currently survive a cross-channel reopen of the same agent
    /// (known limitation, not wired into the registry mirror).
    #[serde(default)]
    pub model_vendor_base_url: String,
    /// Legacy: the agent's own dedicated ABF bundle (`db_bundles.id`). An agent
    /// has no bundle of its own now: `m0047` moved any into the agent's picks
    /// (`db_agent_bundles`) and emptied this. It stays set only for an agent
    /// with no provider of its own, whose provider is read from the bundle
    /// (`Store::resolve_effective_provider_id`). Distinct from
    /// `AgentInstance.memory_id` (a specific *launch*'s bundle). Stored in `db_agents.default_memory_id`
    /// — a separate column from `db_agents.memory_id`, which is the
    /// instance-scoped field this doc paragraph opens by distinguishing it
    /// from. Schema v19; the two-column split dates to
    /// ARCHITECTURE_MANDATORY_ABF_RETHINK_2026_08_14.md §3.1.
    #[serde(default)]
    pub memory_id: String,
    /// This agent's own disclosure policy for an incoming cross-tier
    /// `transcript_request` jekt (`muxspect` Phase B/C — LAN/WAN
    /// conversation visibility, `SPEC_MUXSPECT_CROSS_TIER_CONVERSATION_VISIBILITY_2026_08_21.md`,
    /// jekt tier rules confirmed in `SPEC_JEKT_TRANSCRIPT_REQUEST_TIER_RULES_2026_08_22.md`).
    /// One of `"private"` (default — auto-deny, fail-closed), `"trusted_peers"`
    /// (auto-approve only a requester in `db_conversation_trust_grants`), or
    /// `"ask"` (force human escalation, never auto-respond). Schema v26.
    /// Channel-local only, like `model_vendor_base_url`/`memory_id` above —
    /// deliberately NOT added to `DefinitionRecordV1`'s cross-channel wire
    /// format yet; a cross-channel-reopened agent starts back at the safe
    /// `"private"` default rather than carrying a stale value. Known
    /// limitation, not a bug — same precedent as those two fields.
    #[serde(default = "default_conversation_visibility")]
    pub conversation_visibility: String,
    /// The agent's seat: role, lead and area
    /// (`SPEC_AGENT_SEATS_IN_THE_UI_2026_10_23.md`). It lives on the shared
    /// definition record, not in `db_agents`, so it's filled where the record
    /// is read: `agent_def_list`'s overlay and a cross-channel agent's
    /// `agent_def_get`. `agent_def_get` of a local row leaves it `None`; read
    /// it with `Store::agent_seat_get`. Written only by `agent.setSeat`
    /// (`Store::agent_seat_set`); every other definition write leaves the
    /// stored seat alone. `listagents` gives a spawned worker with no seat its
    /// effective one (`backend::agent_seat::effective_seat`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub seat: Option<crate::registry::AgentSeat>,
    /// `true`: the agent holds this computer's steward duty (`Store::agent_steward_get`). From the shared record, filled where
    /// `seat` is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub steward: Option<bool>,
}

impl AgentDefinition {
    /// Where this agent runs: the one place `agent_type` is read as host or container.
    pub fn runtime(&self) -> crate::backend::runtime_adapter::RuntimeKind {
        crate::backend::runtime_adapter::RuntimeKind::of_agent_type(&self.agent_type)
    }
}

/// `AgentDefinition::conversation_visibility`'s serde default — the safe,
/// fail-closed value for any row/context that doesn't specify one
/// (including every pre-existing row before this column existed).
pub fn default_conversation_visibility() -> String {
    "private".to_string()
}

/// The working directory `agent.open` substitutes when an
/// `AgentDefinition`'s own `working_directory` is blank —
/// `~/.agentmux/agents/<name-derived-slug>`.
///
/// Blank is the DEFAULT for a newly defined agent, so this is the path most
/// agents actually run in. Extracted so `agent.open` (which creates and uses
/// it) and native-memory resolution (which must find the memories written
/// inside it) share one definition and cannot drift — they previously
/// disagreed, and the resolver simply gave up on a blank field, breaking
/// Memory → Personal for the common case. See
/// `docs/specs/SPEC_FIX_PERSONAL_MEMORY_EMPTY_WORKDIR_2026_09_01.md`.
///
/// NOTE: deliberately NOT `derive_slug` above. `agent.open`'s own inline
/// derivation is `name.to_lowercase()` with a Unicode-aware
/// `char::is_alphanumeric()` filter (keeping `-`/`_`), which differs from
/// `derive_slug`'s ASCII-only rule, dash-collapsing, 64-char trim and
/// `"agent"` fallback. Reusing `derive_slug` here would silently point at a
/// DIFFERENT directory than the one the agent is really running in for any
/// non-ASCII or dash-heavy name. This mirrors the real behaviour exactly.
pub fn default_agent_working_dir(agent_name: &str) -> String {
    format!("~/.agentmux/agents/{}", agentmux_common::slug::path_slug(agent_name))
}

/// Agent content only srv writes: the fallback folder that a rename or an open stored for an agent that had none, written
/// out from the name it had. Every launch under that name uses it. An import or a launch from the picker stores folders of
/// the same shape that are the agent's own, so this is recorded and never read off a path.
pub const FALLBACK_FOLDER_CONTENT: &str = "agent:fallback_folder";

impl crate::backend::storage::store::Store {
    /// Record `folder` as the fallback folder this agent was given: it stays one that every same-name launch shares. To be
    /// called before the folder is stored on the agent.
    pub fn record_fallback_folder(&self, agent_id: &str, folder: &str) -> Result<(), crate::backend::storage::error::StoreError> {
        self.agent_content_set(&crate::backend::storage::store::AgentContent {
            agent_id: agent_id.to_string(),
            content_type: FALLBACK_FOLDER_CONTENT.to_string(),
            content: folder.to_string(),
            updated_at: agentmux_common::time::now_ms(),
        })
    }

    /// A launch is about to run the agent in `work_dir` and save that on it. When the agent has no folder yet and this is the
    /// default one of its name, it is recorded as that: another agent of the same name can run there too, and saved without
    /// the record it would pass for the agent's own at the next launch. Not for a folder that was allocated for this launch.
    pub fn note_default_folder(&self, agent_id: &str, work_dir: &str) -> Result<(), crate::backend::storage::error::StoreError> {
        use crate::backend::base::expand_home_dir_safe;
        let Some(agent) = self.agent_def_get(agent_id)?.filter(|a| a.working_directory.trim().is_empty()) else { return Ok(()) };
        let default = default_agent_working_dir(&agent.name);
        if expand_home_dir_safe(work_dir) != expand_home_dir_safe(&default) {
            return Ok(());
        }
        self.record_fallback_folder(agent_id, &default)
    }

    /// Whether `folder` is the fallback folder recorded for the agent, however it is spelled: written out under
    /// `~`, or resolved on disk.
    pub fn is_recorded_fallback_folder(&self, agent_id: &str, folder: &str) -> bool {
        let Ok(Some(recorded)) = self.agent_content_get(agent_id, FALLBACK_FOLDER_CONTENT) else { return false };
        let name = std::path::Path::new(&recorded.content).file_name();
        name.is_some_and(|name| std::path::Path::new(folder).ends_with(std::path::Path::new("agents").join(name)))
    }
}

/// Derive a filesystem-safe slug from a display name
/// (`agentmux_common::slug::definition_slug`).
pub fn derive_slug(name: &str) -> String {
    agentmux_common::slug::definition_slug(name)
}

fn default_agent_type() -> String {
    "standalone".to_string()
}

fn default_container_volumes() -> String {
    "[]".to_string()
}

/// Instance lifecycle status. Serialised lowercase to match the DB text.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum InstanceStatus {
    Running,
    Paused,
    Stopped,
    Crashed,
    Detached,
}

impl InstanceStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Running => "running",
            Self::Paused => "paused",
            Self::Stopped => "stopped",
            Self::Crashed => "crashed",
            Self::Detached => "detached",
        }
    }
}

/// Partial-update payload for [`Store::instance_update_partial`]. Each
/// `Some` field is written; `None` leaves the column untouched. Mirrors
/// the mutable subset of `CommandUpdateAgentInstanceData`
/// (`block_id`/`session_id`/`status`/`github_context`/`ended_at`) — the
/// only columns `instance_update` ever wrote. `Some("")` for a string
/// field explicitly clears it.
#[derive(Debug, Clone, Default)]
pub struct InstanceUpdate {
    pub block_id: Option<String>,
    pub session_id: Option<String>,
    pub status: Option<String>,
    pub github_context: Option<String>,
    pub ended_at: Option<i64>,
}

/// One row per running/historical execution of an agent definition.
/// `block_id` / `session_id` / `github_context` are modelled as empty
/// strings on the wire rather than `Option<String>` to match the
/// existing schema conventions (`NOT NULL DEFAULT ''`). Callers
/// that need structured absence can use `.is_empty()`.
#[derive(Debug, Clone, Default, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct AgentInstance {
    pub id: String,
    pub definition_id: String,
    #[serde(default)]
    pub parent_instance_id: String,
    #[serde(default)]
    pub block_id: String,
    #[serde(default)]
    pub session_id: String,
    pub status: String,
    /// JSON-encoded `GitHubContext`, or empty string.
    #[serde(default)]
    pub github_context: String,
    #[ts(type = "number")]
    pub started_at: i64,
    #[serde(default)]
    #[ts(type = "number")]
    pub ended_at: i64,
    #[ts(type = "number")]
    pub created_at: i64,
    /// Legacy Identity-bundle id column — `db_identity_bundles` was
    /// dropped in Phase 4c of SPEC_PRESET_TO_BUNDLE_REFACTOR_2026_07_02.md.
    /// A launch now writes an account_id here instead; credential
    /// resolution and display names both go through
    /// `db_agent_identity_links`/`db_accounts`. Empty string means no
    /// account was picked at launch.
    #[serde(default)]
    pub identity_id: String,
    /// FK to `db_bundles.id`. Empty string means "use the blank
    /// singleton" (= vanilla CLI, no instructions). Set at
    /// instantiation from the agent's first bundle.
    #[serde(default)]
    pub memory_id: String,
    /// User-chosen instance name (becomes `AGENTMUX_AGENT_ID` in the
    /// spawn env). Empty for pre-v8 rows and for un-named launches.
    /// Drives `listnamedagents` (My Agents).
    #[serde(default)]
    pub instance_name: String,
    /// Absolute path returned by `allocate_agent_workdir` at spawn.
    /// Stored explicitly (rather than re-derived from the slug at
    /// continue-time) so the continue flow is robust against
    /// slug-rule changes and user-side renames.
    #[serde(default)]
    pub working_directory: String,
    /// Soft-delete flag for the "Forget agent" affordance. Hidden
    /// rows stay on disk for audit + recovery.
    #[serde(default)]
    pub display_hidden: bool,
}

/// Shared test fixture: an `AgentDefinition` with every field defaulted to
/// an empty/zero value except the ones callers actually vary. Originally
/// shared to avoid `tests::bare_agent_def` and
/// `bundle_provisioning_store_separation_tests::base_agent` each hardcoding
/// this 30-field struct literal independently (reagentx P2 on PR #2602);
/// `bare_agent_def` is gone (its only caller pinned pre-flip behavior this
/// module no longer has), leaving `base_agent` as the remaining caller —
/// kept as one definition here regardless, so a future field addition only
/// needs updating once.
#[cfg(any(test, feature = "test-support"))]
pub fn test_agent_def(
    id: &str,
    name: &str,
    provider: &str,
    agent_type: &str,
    timestamp: i64,
    model_vendor_base_url: &str,
) -> AgentDefinition {
    AgentDefinition {
        id: id.to_string(),
        slug: id.to_string(),
        name: name.to_string(),
        icon: String::new(),
        provider: provider.to_string(),
        description: String::new(),
        working_directory: String::new(),
        shell: String::new(),
        provider_flags: String::new(),
        auto_start: 0,
        restart_on_crash: 0,
        idle_timeout_minutes: 0,
        created_at: timestamp,
        agent_type: agent_type.to_string(),
        environment: String::new(),
        agent_bus_id: String::new(),
        is_seeded: 0,
        accounts: String::new(),
        parent_id: String::new(),
        branch_label: String::new(),
        updated_at: timestamp,
        user_hidden: 0,
        container_image: String::new(),
        container_volumes: "[]".to_string(),
        container_name: String::new(),
        use_ambient_login: 0,
        model_vendor_base_url: model_vendor_base_url.to_string(),
        memory_id: String::new(),
        seat: None,
        steward: None,
        conversation_visibility: default_conversation_visibility(),
    }
}

/// Shared test fixture: a running `AgentInstance` of `definition_id` on `block_id`, started and
/// created at `started_at`, with every other field empty. A test names only the fields it is about:
/// `AgentInstance { session_id: "s".to_string(), ..test_agent_instance("i", "def", "block", 1000) }`.
#[cfg(any(test, feature = "test-support"))]
pub fn test_agent_instance(id: &str, definition_id: &str, block_id: &str, started_at: i64) -> AgentInstance {
    AgentInstance {
        id: id.to_string(),
        definition_id: definition_id.to_string(),
        parent_instance_id: String::new(),
        block_id: block_id.to_string(),
        session_id: String::new(),
        status: InstanceStatus::Running.as_str().to_string(),
        github_context: String::new(),
        started_at,
        ended_at: 0,
        created_at: started_at,
        identity_id: String::new(),
        memory_id: String::new(),
        instance_name: String::new(),
        working_directory: String::new(),
        display_hidden: false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::registry::{
        DefContentBlob, DefSkillBlob, DefinitionRecord, DefinitionRecordV1, DefinitionStore,
        DEF_MAX_SUPPORTED_SCHEMA,
    };
    use std::sync::Arc;

    /// Mirrors `def_registry_mirror.rs`'s own test fixture — a user
    /// agent that exists only in the global cross-channel registry,
    /// with one content blob and one skill, so a backfill has
    /// something real to preserve.
    fn global_user_agent(id: &str, name: &str) -> DefinitionRecord {
        DefinitionRecord {
            schema_version: DEF_MAX_SUPPORTED_SCHEMA,
            data: DefinitionRecordV1 {
                id: id.to_string(),
                name: name.to_string(),
                provider: "claude".to_string(),
                is_seeded: 0,
                updated_at: 42,
                content: vec![DefContentBlob {
                    content_type: "agentmd".to_string(),
                    content: "be helpful".to_string(),
                }],
                skills: vec![DefSkillBlob {
                    id: "sk1".to_string(),
                    name: "greet".to_string(),
                    ..Default::default()
                }],
                ..Default::default()
            },
        }
    }

    fn instance(id: &str, definition_id: &str) -> AgentInstance {
        AgentInstance {
            status: "init".to_string(),
            instance_name: id.to_string(),
            ..crate::backend::storage::agents::test_agent_instance(id, definition_id, "", 1)
        }
    }

    #[test]
    fn instance_create_backfills_local_definition_from_registry_only_record() {
        let store = Store::open_in_memory().unwrap();
        let tmp = tempfile::tempdir().unwrap();
        let def_store = Arc::new(DefinitionStore::open(tmp.path().join("definitions")).unwrap());
        def_store
            .upsert(&global_user_agent("remote-1", "Remote"))
            .unwrap();
        store.set_def_registry(def_store.clone());

        // Local db_agent_definitions has no row for "remote-1" — this
        // is exactly the Moras/Oozp/Parko scenario. Without the
        // backfill this INSERT fails with a FOREIGN KEY error.
        let result = store.instance_create(&instance("inst-1", "remote-1"));
        assert!(result.is_ok(), "instance_create failed: {result:?}");

        // The backfilled local row must exist and satisfy the FK.
        let local = store.agent_row_get("remote-1").unwrap();
        assert!(local.is_some(), "backfill must create a local definition row");

        // Critical regression guard: the registry's real content/skills
        // must NOT have been wiped by the backfill (this is exactly
        // what a naive `agent_def_insert`-based backfill would do —
        // see agent_def_backfill_local_from_registry's doc comment).
        let rec = def_store.get("remote-1").unwrap().unwrap();
        assert_eq!(rec.data.content.len(), 1, "registry content must survive backfill");
        assert_eq!(rec.data.skills.len(), 1, "registry skills must survive backfill");
    }

    #[test]
    fn instance_create_still_errors_when_definition_missing_everywhere() {
        let store = Store::open_in_memory().unwrap();
        let tmp = tempfile::tempdir().unwrap();
        let def_store = Arc::new(DefinitionStore::open(tmp.path().join("definitions")).unwrap());
        store.set_def_registry(def_store);

        // No local row, nothing in the registry either — genuinely
        // orphaned definition_id. Must still fail loudly, not silently
        // swallow a real error.
        let result = store.instance_create(&instance("inst-2", "nowhere"));
        assert!(result.is_err(), "instance_create must still fail for a truly orphaned definition_id");
    }

    // SPEC_AGENT_PANE_HISTORY_ALIGNMENT_2026_08_05.md follow-up: App-API
    // self-lookup callers (MemoryList/Read/Write, IdentityAccounts,
    // IdentityValidate, bundle.self.get) pass the AGENTMUX_AGENT_ID routing
    // slug, not the literal display name. Confirmed live: a real agent
    // named "AgentY" (slug "agenty") got "agent agenty not found" from
    // every one of those endpoints before `instance_get_by_slug` existed.
    #[test]
    fn instance_get_by_slug_resolves_a_mixed_case_display_name_via_its_slug() {
        let store = Store::open_in_memory().unwrap();
        let tmp = tempfile::tempdir().unwrap();
        let def_store = Arc::new(DefinitionStore::open(tmp.path().join("definitions")).unwrap());
        def_store.upsert(&global_user_agent("def-agenty", "AgentY")).unwrap();
        store.set_def_registry(def_store);

        let mut inst = instance("inst-agenty", "def-agenty");
        inst.instance_name = "AgentY".to_string();
        store.instance_create(&inst).unwrap();

        // The routing slug ("agenty", what every MCP-tool-backed App-API
        // endpoint actually has) must resolve to the display-cased row.
        let found = store.instance_get_by_slug("agenty").unwrap();
        assert!(found.is_some(), "must resolve via the persisted slug column");
        assert_eq!(found.unwrap().instance_name, "AgentY");
    }

    #[test]
    fn instance_get_by_slug_returns_none_for_a_genuinely_unrelated_slug() {
        let store = Store::open_in_memory().unwrap();
        let tmp = tempfile::tempdir().unwrap();
        let def_store = Arc::new(DefinitionStore::open(tmp.path().join("definitions")).unwrap());
        def_store.upsert(&global_user_agent("def-agenty2", "AgentY")).unwrap();
        store.set_def_registry(def_store);

        let mut inst = instance("inst-agenty2", "def-agenty2");
        inst.instance_name = "AgentY".to_string();
        store.instance_create(&inst).unwrap();

        let found = store.instance_get_by_slug("someone-else").unwrap();
        assert!(found.is_none(), "an unrelated slug must not match by coincidence");
    }

    // reagentx P1 on PR #2428 (round 2): a slug-normalized re-derivation of
    // the CURRENT display name (`derive_slug(instance_name)`) only equals
    // the real routing slug when the display name has never changed and
    // never collided with another agent's at creation. `slug` is stable
    // and persisted once, `name`/`instance_name` are renameable — this
    // test deliberately sets them to unrelated values (as if the agent
    // were renamed, or its slug got a "-2" collision suffix at creation)
    // to prove the fix resolves via the real persisted `slug` column, not
    // a fresh re-derivation that a rename would silently invalidate.
    #[test]
    fn instance_get_by_slug_resolves_via_the_persisted_slug_even_after_a_rename() {
        let store = Store::open_in_memory().unwrap();
        let tmp = tempfile::tempdir().unwrap();
        let def_store = Arc::new(DefinitionStore::open(tmp.path().join("definitions")).unwrap());
        // The registry's own `name` is the CURRENT (post-rename) display
        // name — deliberately unrelated to `slug`, which was fixed at
        // creation and never changes.
        def_store
            .upsert(&DefinitionRecord {
                schema_version: DEF_MAX_SUPPORTED_SCHEMA,
                data: DefinitionRecordV1 {
                    id: "def-renamed".to_string(),
                    slug: "agenty".to_string(),
                    name: "Agent Y Renamed".to_string(),
                    provider: "claude".to_string(),
                    updated_at: 42,
                    ..Default::default()
                },
            })
            .unwrap();
        store.set_def_registry(def_store);

        let mut inst = instance("inst-renamed", "def-renamed");
        inst.instance_name = "Agent Y Renamed".to_string();
        store.instance_create(&inst).unwrap();

        // derive_slug("Agent Y Renamed") would be "agent-y-renamed" — NOT
        // "agenty". Only a lookup against the real persisted slug column
        // resolves this; a re-derivation from the current name would miss
        // it, reproducing the exact bug this test guards against.
        let found = store.instance_get_by_slug("agenty").unwrap();
        assert!(found.is_some(), "must resolve via the persisted slug, not a re-derivation of the current name");
        assert_eq!(found.unwrap().instance_name, "Agent Y Renamed");
    }

    // reagentx P1 on PR #2428 (round 3): a single query matching
    // `(instance_name = ?1 OR slug = ?1)` let a coincidental cross-
    // namespace collision (one agent's literal `instance_name` equaling a
    // DIFFERENT agent's `slug`) match both rows simultaneously, silently
    // disambiguated by recency — meaning an App-API self-lookup call could
    // return an unrelated agent's memory, accounts or bundle. This test builds
    // exactly that collision (agent A's `instance_name` == agent B's
    // `slug` == "shared-name") and proves `instance_get_by_slug` stays
    // within its own namespace: it finds ONLY the slug match (B), never
    // A's row (its literal-name counterpart is gone — see below).
    #[test]
    fn instance_get_by_name_and_by_slug_never_cross_the_others_namespace() {
        let store = Store::open_in_memory().unwrap();
        let tmp = tempfile::tempdir().unwrap();
        let def_store = Arc::new(DefinitionStore::open(tmp.path().join("definitions")).unwrap());

        // Agent A: literal display name is exactly "shared-name"; its own
        // slug is unrelated ("agent-a-slug").
        def_store
            .upsert(&DefinitionRecord {
                schema_version: DEF_MAX_SUPPORTED_SCHEMA,
                data: DefinitionRecordV1 {
                    id: "def-a".to_string(),
                    slug: "agent-a-slug".to_string(),
                    name: "shared-name".to_string(),
                    provider: "claude".to_string(),
                    updated_at: 1,
                    ..Default::default()
                },
            })
            .unwrap();
        // Agent B: slug is exactly "shared-name" (e.g. a rename left its
        // slug pointing at a string that collides with A's literal name);
        // its own display name is unrelated.
        def_store
            .upsert(&DefinitionRecord {
                schema_version: DEF_MAX_SUPPORTED_SCHEMA,
                data: DefinitionRecordV1 {
                    id: "def-b".to_string(),
                    slug: "shared-name".to_string(),
                    name: "Agent B Display".to_string(),
                    provider: "claude".to_string(),
                    updated_at: 2,
                    ..Default::default()
                },
            })
            .unwrap();
        store.set_def_registry(def_store);

        let mut inst_a = instance("inst-a", "def-a");
        inst_a.instance_name = "shared-name".to_string();
        store.instance_create(&inst_a).unwrap();

        let mut inst_b = instance("inst-b", "def-b");
        inst_b.instance_name = "Agent B Display".to_string();
        store.instance_create(&inst_b).unwrap();

        // `instance_get_by_name` was deleted in consolidation Phase 3b (PR 2)
        // — it had no production caller — so the slug side is the whole
        // guarantee now: the slug lookup must never resolve to A's row just
        // because A's literal instance_name equals B's slug.
        let by_slug = store.instance_get_by_slug("shared-name").unwrap()
            .expect("must find agent B by slug");
        assert_eq!(by_slug.id, "def-b", "slug lookup must never resolve to A's row");
    }

    // The §4 safety net. `instance_create` used to bind `def.slug` verbatim,
    // making it the one writer that could mint a duplicate — `agent_def_insert`
    // has always suffix-resolved, and no UNIQUE constraint backs the column.
    //
    // Note this is a contract fix, not a fix for an observed fault: the launch
    // flow names its agent and goes through `agent_def_insert`, so this branch
    // is reached only by handing `instance_create` a seeded template id
    // directly. A data check across 47 databases found 0 duplicate slugs and 18
    // launches, none inheriting a template's slug (§2.5.2).
    #[test]
    fn two_launches_of_one_template_get_distinct_slugs() {
        let store = Store::open_in_memory().unwrap();
        let mut tmpl = test_agent_def("tmpl-1", "Shared Template", "claude", "agent", 1, "");
        tmpl.slug = "shared-template".to_string();
        tmpl.is_seeded = 1;
        store.agent_def_insert_local_only(&mut tmpl, None).unwrap();

        let mut first = instance("launch-a", "tmpl-1");
        first.instance_name = "Launch A".to_string();
        store.instance_create(&first).unwrap();
        let mut second = instance("launch-b", "tmpl-1");
        second.instance_name = "Launch B".to_string();
        store.instance_create(&second).unwrap();

        // Neither launch may leave a resolvable duplicate behind: whatever
        // slugs they got, no slug may name two non-template rows.
        let conn = store.conn.lock().unwrap();
        let dupes: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM (SELECT slug FROM db_agents
                 WHERE is_template = 0 AND user_hidden = 0 AND slug <> ''
                 GROUP BY slug HAVING COUNT(*) > 1)",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(dupes, 0, "a template launch must not mint a duplicate slug");
    }

    // A slug does not identify an agent once two rows share one, so the honest
    // answer is "unknown" — the same fail-closed rule
    // `agent_registry_lookup::find_active_record_by_slug` adopted for the
    // registry in #3480, here for `db_agents` (#3500).
    //
    // This test predates the §4 safety net above and used to build its
    // duplicate by launching one template twice, on the reasoning that
    // `instance_create` copied `def.slug` verbatim. That is no longer true —
    // and was never true of the real launch flow either (§2.5.2) — so the
    // duplicate is now forced deliberately. The state remains reachable in
    // production: no UNIQUE constraint backs the column.
    #[test]
    fn instance_get_by_slug_fails_closed_when_two_rows_share_a_slug() {
        let store = Store::open_in_memory().unwrap();

        let mut tmpl = test_agent_def("tmpl-1", "Shared Template", "claude", "agent", 1, "");
        tmpl.slug = "shared-template".to_string();
        tmpl.is_seeded = 1;
        store.agent_def_insert_local_only(&mut tmpl, None).unwrap();
        assert_eq!(tmpl.slug, "shared-template", "fixture precondition");

        let mut first = instance("launch-a", "tmpl-1");
        first.instance_name = "Launch A".to_string();
        store.instance_create(&first).unwrap();

        let mut second = instance("launch-b", "tmpl-1");
        second.instance_name = "Launch B".to_string();
        store.instance_create(&second).unwrap();

        // Both write paths suffix-resolve now (§4 safety net), so two launches
        // no longer collide on their own — see
        // `two_launches_of_one_template_get_distinct_slugs`. Force the duplicate
        // this guard exists for.
        //
        // Done in two steps on purpose. Asserting only the final `None` cannot
        // tell "refused an ambiguous slug" from "nothing matched that slug" —
        // both are `None`, and after the safety net the second is what a naive
        // fixture actually produces. Resolving ONE row first pins that the
        // lookup is live and the fixture is real; the second row is then the
        // only thing that changed.
        store.test_force_slug("launch-a", "collide-me").unwrap();
        let single = store.instance_get_by_slug("collide-me").unwrap();
        assert_eq!(
            single.map(|i| i.id).as_deref(),
            Some("launch-a"),
            "one row with the slug must resolve — otherwise the check below is vacuous"
        );

        store.test_force_slug("launch-b", "collide-me").unwrap();

        // Before this guard, `ORDER BY updated_at DESC LIMIT 1` handed back
        // whichever row was touched last — deterministically the same wrong
        // agent every time — and `HistoryService::sessions_for_agent` then
        // resolved one agent's conversation history into the other's request.
        assert!(
            store.instance_get_by_slug("collide-me").unwrap().is_none(),
            "adding a second row with the same slug must flip resolve to refusal"
        );
    }

    #[test]
    fn instance_create_preserves_registry_updated_at_on_backfill() {
        let store = Store::open_in_memory().unwrap();
        let tmp = tempfile::tempdir().unwrap();
        let def_store = Arc::new(DefinitionStore::open(tmp.path().join("definitions")).unwrap());
        let record = global_user_agent("remote-2", "Remote2");
        def_store.upsert(&record).unwrap();
        store.set_def_registry(def_store);

        // Call the backfill directly rather than through a full
        // `instance_create`: "remote-2" is a user agent (is_seeded = 0), so
        // `instance_create` immediately follows the backfill with its own
        // launch-state fold, which legitimately bumps `updated_at` again —
        // by design, every launch touch does (see `agent_def_list`'s doc
        // comment). That second, later bump isn't what this test is
        // pinning; the backfill INSERT preserving the registry's real
        // `updated_at`, rather than resetting it to `created_at`, is.
        store.agent_def_backfill_local_from_registry(&record).unwrap();

        let local = store.agent_row_get("remote-2").unwrap().unwrap();
        assert_eq!(
            local.updated_at, 42,
            "backfilled row must preserve the registry's real updated_at, not reset to created_at"
        );
    }

    /// Pins the definition flip's actual point: `agent_def_list()` and
    /// `agent_def_get()` now read the SAME table, so a row visible to one
    /// is visible to the other. Before the flip these deliberately
    /// disagreed (`agent_def_get` was scoped to `db_agent_definitions`
    /// only) — that inconsistency meant an agent visible in "My Agents"
    /// (`agent_def_list`) could 404 the moment something tried to open its
    /// detail view (`agent_def_get`) if it existed only as a `db_agents`
    /// row (a template launch). A row written directly into `db_agents`,
    /// bypassing `agent_def_insert` entirely, now resolves through both.
    #[test]
    fn agent_def_list_and_agent_def_get_agree_on_the_same_row() {
        let store = Store::open_in_memory().unwrap();

        // A `db_agents` row with no `agent_def_insert` ever having run for
        // it — stands in for a template-launch row, which never had one.
        {
            let conn = store.conn.lock().unwrap();
            conn.execute(
                "INSERT INTO db_agents (id, slug, name, provider, is_template, created_at, updated_at, is_seeded)
                 VALUES ('launch-only', 'launch-only', 'LaunchOnly', 'claude', 0, 1, 1, 0)",
                [],
            )
            .unwrap();
        }

        let listed = store.agent_def_list().unwrap();
        assert!(
            listed.iter().any(|d| d.id == "launch-only"),
            "agent_def_list() must read db_agents"
        );
        let got = store.agent_def_get("launch-only").unwrap();
        assert!(
            got.is_some(),
            "agent_def_get() must resolve a row agent_def_list() already shows — no more disagreement between the two"
        );
        assert_eq!(got.unwrap().name, "LaunchOnly");
    }
}

// P1/P2 fixes (Codex + ReAgent review on PR #2587):
// - resolve_effective_vendor must respect model_vendor_base_url ("custom"),
//   not just the provider's bare default.
#[cfg(test)]
mod bundle_provisioning_store_separation_tests {
    use super::*;

    fn base_agent(id: &str, name: &str, provider: &str, model_vendor_base_url: &str) -> AgentDefinition {
        super::test_agent_def(id, name, provider, "host", 0, model_vendor_base_url)
    }

    #[test]
    fn resolve_effective_vendor_defaults_to_the_providers_first_supported_vendor() {
        assert_eq!(Store::resolve_effective_vendor("claude", ""), "anthropic");
        assert_eq!(Store::resolve_effective_vendor("codex", ""), "openai");
    }

    #[test]
    fn resolve_effective_vendor_returns_custom_when_a_base_url_override_is_set() {
        assert_eq!(
            Store::resolve_effective_vendor("claude", "https://my-proxy.example.com"),
            "custom",
            "an agent with a vendor override must not claim the provider's default vendor"
        );
    }

    #[test]
    fn resolve_effective_vendor_ignores_a_whitespace_only_override() {
        assert_eq!(Store::resolve_effective_vendor("claude", "   "), "anthropic");
    }

    #[test]
    fn resolve_effective_vendor_falls_back_to_the_provider_id_for_an_unknown_provider() {
        assert_eq!(Store::resolve_effective_vendor("not-a-real-provider", ""), "not-a-real-provider");
    }

    // P1 regression tests (ReAgent review on PR #2587 round 4):
    // db_bundles.name is UNIQUE but only AgentDefinition.slug is
    // guaranteed unique, not the display name two agents can share — a
    // naive "{name} — ABF" used to collide, silently leaving a
    // runtime-provisioned agent unbound and unconditionally aborting
    // m0021's entire backfill loop on the first collision.

    /// A collision suffix keeps a slug a valid agent id: a 64-char slug plus
    /// "-2" used to make a 66-char one that failed every registration
    /// (REPORT_FORK_AGENT_ISOLATION_2026_10_12.md F4).
    #[test]
    fn a_collision_suffixed_slug_stays_within_64_chars() {
        let store = Store::open_in_memory().unwrap();
        let long = "a".repeat(64);
        let mut first = test_agent_def("id-1", "First", "claude", "host", 1, "");
        first.slug = long.clone();
        store.agent_def_insert(&mut first).unwrap();
        let mut second = test_agent_def("id-2", "Second", "claude", "host", 2, "");
        second.slug = long.clone();
        store.agent_def_insert(&mut second).unwrap();
        assert_eq!(first.slug, long);
        assert_ne!(second.slug, long);
        assert!(agentmux_common::slug::is_agent_id(&second.slug), "{} is a valid id", second.slug);
        assert!(second.slug.ends_with("-2"));
    }

    /// A bundle row with `name`, as a name collision needs.
    fn named_bundle(store: &Store, name: &str) {
        store
            .bundle_upsert(&super::super::bundles::Bundle {
                id: name.to_string(),
                name: name.to_string(),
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
                created_at: 0,
                updated_at: 0,
                is_system: false,
            })
            .unwrap();
    }

    #[test]
    fn resolve_unique_bundle_name_returns_the_base_name_when_no_collision() {
        let store = Store::open_in_memory().unwrap();
        assert_eq!(store.resolve_unique_bundle_name("Agent One — ABF").unwrap(), "Agent One — ABF");
    }

    #[test]
    fn resolve_unique_bundle_name_disambiguates_on_collision() {
        let store = Store::open_in_memory().unwrap();
        named_bundle(&store, "Same Name — ABF");

        let unique = store.resolve_unique_bundle_name("Same Name — ABF").unwrap();
        assert_eq!(unique, "Same Name — ABF (2)");
    }

    #[test]
    fn resolve_unique_bundle_name_walks_past_multiple_collisions() {
        let store = Store::open_in_memory().unwrap();
        named_bundle(&store, "Dup — ABF");
        // Directly seed the "(2)" slot too, so the resolver must walk to "(3)".
        let taken = super::super::bundles::Bundle {
            id: "taken-2".to_string(),
            name: "Dup — ABF (2)".to_string(),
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
            created_at: 0,
            updated_at: 0,
            is_system: false,
        };
        store.bundle_upsert(&taken).unwrap();

        let unique = store.resolve_unique_bundle_name("Dup — ABF").unwrap();
        assert_eq!(unique, "Dup — ABF (3)");
    }

    // resolve_effective_provider_id — consolidated shared implementation
    // (was previously duplicated between agent_open.rs's spawn path and
    // identity/resolver/inject.rs's layer-3 credential gate; the latter
    // was found reading agent.provider directly during a follow-up
    // scoping pass, the same class of bug agent_open.rs already had
    // fixed for itself). These mirror agent_open.rs's own former
    // `resolve_effective_provider_id_tests` module one-for-one, plus the
    // store-separation case matching this file's other bundle-resolution
    // tests.

    // A bundle row from before the bundle stopped carrying a harness.
    fn bundle_with_provider(store: &Store, id: &str, provider: &str) {
        store
            .bundle_upsert(&super::super::bundles::Bundle {
                id: id.to_string(),
                name: id.to_string(),
                description: String::new(),
                is_blank: false,
                is_global: false,
                provider: provider.to_string(),
                model: String::new(),
                instructions: String::new(),
                instructions_by_provider: "{}".to_string(),
                context_files: "[]".to_string(),
                mcp_servers: "[]".to_string(),
                skills: "[]".to_string(),
                sort_order: 0,
                created_at: 0,
                updated_at: 0,
                is_system: false,
            })
            .unwrap();
    }

    #[test]
    fn resolve_effective_provider_id_is_the_agents_own_even_when_its_bundle_says_otherwise() {
        let store = Store::open_in_memory().unwrap();
        let mut agent = base_agent("a1", "Agent One", "codex", "");
        bundle_with_provider(&store, "b1", "claude");
        agent.memory_id = "b1".to_string();
        assert_eq!(store.resolve_effective_provider_id(&agent), "codex");
    }

    #[test]
    fn resolve_effective_provider_id_reads_the_bundle_only_for_an_agent_with_no_provider() {
        let store = Store::open_in_memory().unwrap();
        let mut agent = base_agent("a1", "Agent One", "", "");
        bundle_with_provider(&store, "b1", "gemini");
        agent.memory_id = "b1".to_string();
        assert_eq!(store.resolve_effective_provider_id(&agent), "gemini");
    }

    #[test]
    fn resolve_effective_provider_id_falls_back_to_agent_provider_when_unbound() {
        let store = Store::open_in_memory().unwrap();
        let agent = base_agent("a1", "Agent One", "claude", "");
        assert_eq!(store.resolve_effective_provider_id(&agent), "claude");
    }

    #[test]
    fn resolve_effective_provider_id_falls_back_when_bundle_row_is_missing() {
        let store = Store::open_in_memory().unwrap();
        let mut agent = base_agent("a1", "Agent One", "claude", "");
        agent.memory_id = "no-such-bundle".to_string();
        assert_eq!(store.resolve_effective_provider_id(&agent), "claude");
    }

    #[test]
    fn resolve_effective_provider_id_takes_nothing_from_a_deleted_bundle() {
        let store = Store::open_in_memory().unwrap();
        let mut agent = base_agent("a1", "Agent One", "", "");
        bundle_with_provider(&store, "b1", "codex");
        let shared = crate::backend::storage::store::Bundle { is_global: true, ..store.bundle_get("b1").unwrap().unwrap() };
        store.bundle_upsert_with_version(&shared, "armory-ui", "", "human", "{}").unwrap();
        agent.memory_id = "b1".to_string();
        assert_eq!(store.resolve_effective_provider_id(&agent), "codex");
        assert!(store.bundle_delete("b1").unwrap());
        assert_eq!(store.resolve_effective_provider_id(&agent), "");
    }

    // The fallback reads the bundle through the store it's called on: a
    // caller that passes mstore instead of id_store gets nothing, not a
    // silently wrong answer.
    #[test]
    fn resolve_effective_provider_id_fallback_reads_only_the_store_it_is_called_on() {
        let id_store = Store::open_in_memory().unwrap();
        let mstore = Store::open_in_memory().unwrap();
        let mut agent = base_agent("a1", "Agent One", "", "");
        bundle_with_provider(&id_store, "b1", "codex");
        agent.memory_id = "b1".to_string();
        assert_eq!(id_store.resolve_effective_provider_id(&agent), "codex");
        assert_eq!(mstore.resolve_effective_provider_id(&agent), "");
    }
}

#[cfg(test)]
mod fallback_id_tests {
    use super::*;

    /// Byte-for-byte with `agent-slug.ts`'s `jsAsciiSlug`,
    /// `name.toLowerCase().replace(/[^a-z0-9-_]/g, "-")` (UTF-16 units).
    #[test]
    fn the_frontend_fallback_matches_javascript_utf16_semantics() {
        assert_eq!(frontend_fallback_id("Agent 🚀"), "agent---");
        assert_eq!(frontend_fallback_id("Agent (v2)"), "agent--v2-");
        assert_eq!(frontend_fallback_id("Café Bot"), "caf--bot");
        assert_eq!(agent_open_fallback_id("Café Bot"), "café-bot");
    }
}

/// The only keys a remembered runtime may hold, and the longest value of each.
const LAST_RUNTIME_KEYS: &[(&str, usize)] = &[("permissionMode", 32), ("model", 128), ("effort", 32)];

/// Validate and canonicalise a remembered runtime before it is stored:
/// `''` clears; otherwise a JSON object of non-empty strings under the known
/// keys only (`permissionMode`, `model`, `effort`), each bounded. Anything
/// else is rejected, so the column can only ever hold something the launch
/// path knows how to read.
pub fn normalize_last_runtime(raw: &str) -> Result<String, String> {
    if raw.trim().is_empty() {
        return Ok(String::new());
    }
    let value: serde_json::Value =
        serde_json::from_str(raw).map_err(|e| format!("last runtime is not JSON: {e}"))?;
    let obj = value.as_object().ok_or("last runtime must be a JSON object")?;
    let mut out = serde_json::Map::new();
    for (key, v) in obj {
        let Some(&(_, max)) = LAST_RUNTIME_KEYS.iter().find(|(k, _)| k == key) else {
            return Err(format!("unknown last-runtime key {key:?}"));
        };
        let s = v.as_str().ok_or_else(|| format!("{key} must be a string"))?;
        if s.is_empty() || s.len() > max || s.chars().any(char::is_control) {
            return Err(format!("{key} is empty, too long or has control characters"));
        }
        out.insert(key.clone(), serde_json::Value::String(s.to_owned()));
    }
    if out.is_empty() {
        return Ok(String::new());
    }
    Ok(serde_json::Value::Object(out).to_string())
}
