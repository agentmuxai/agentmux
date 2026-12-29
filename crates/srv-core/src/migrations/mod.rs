// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Data migration framework.
//!
//! Migrations are versioned steps that run once, either via `agentmux-srv migrate`
//! or in-process at startup via `run_pending_migrations` (called unconditionally;
//! fast-paths to `Ok(0)` when already current). The in-process path runs before
//! any store is opened for normal operation so that `id_store` always binds to a
//! fully-backfilled shared store.
//!
//! Adding a migration: implement [`Migration`], add it to [`REGISTRY`], add a
//! file under this module. The ID must be unique and lexicographically ordered
//! (use the `NNNN_slug` convention). Retiring old migrations: remove from
//! [`REGISTRY`] once the minimum supported upgrade path passes the migration's
//! origin version — the `db_migrations` row stays as a permanent record. That
//! path is the repo's `UPGRADE_FLOOR`: raise it past the migration's origin
//! version first, so an install older than that is told to install the floor
//! version before upgrading (`backend::update::check::upgrade_floor`).
//!
//! # A Global migration is additive
//!
//! Every AgentMux on the computer opens the shared stores at once, whatever its
//! version or channel, so a `MigrationScope::Global` migration may only add:
//! new tables, columns and rows. No drop, rename or delete until an
//! `UPGRADE_FLOOR` raise has retired the old shape (expand now, remove later;
//! decision D1 of `REPORT_STARTUP_ARCHITECTURE_AND_MIGRATIONS_AUDIT_2026_10_20`).
//! Start its doc comment with a `//! Shared store: additive, ...` line saying
//! what it adds. `additive_guard_tests` fails a Global migration with no such
//! line, or one that declares itself additive and writes destructive SQL. A
//! reviewer still has to read what a store helper does: the test cannot.
//!
//! # No private marker files
//!
//! `db_migrations` (plus a [`Migration::verify`] post-condition) is the sole
//! source of truth for "has this run" — SPEC_MIGRATION_SYSTEM_HARDENING_2026_08_03
//! Phase 2. A new migration must not introduce its own flag file, and no
//! migration may treat the mere *existence* of a marker as proof of
//! completion: that is the shape that left `0007`'s target table empty
//! while its flag said "done" (§1.2, F1). The three legacy markers that
//! remain are evidence only — `0007`'s and `0002`'s helpers decide from the
//! data (`consolidate_looks_incomplete`, `block_zones_look_incomplete`) and
//! are content-idempotent, `0003`'s helper ignores its marker and re-asserts
//! its invariant every run. The bootstrap that stamped a pre-framework
//! install from them, and the migrations older than the upgrade floor (0.55.0),
//! are retired: an install that old is told to install the floor first.
//!
//! # Migrations freeze copies of live logic on purpose
//!
//! Some migrations carry verbatim copies of helpers that also exist in live
//! code: `m0020_agent_color_backfill` and
//! `m0021_backfill_agent_bundles` mirror 25–30 lines each of
//! `backend/storage/mcp_servers.rs` and `def_registry_mirror.rs`. That is
//! deliberate, not accidental duplication. A migration must produce the same
//! rows on every machine it ever runs on, so it cannot call a live helper
//! whose behaviour a later release may change; the copy pins the logic as it
//! was at the migration's origin version. Do not "deduplicate" a migration
//! against live code. When you copy logic into a new migration, say so next
//! to the copy — `// frozen copy of <path>::<fn> as of <version>` — so the
//! next reader can tell a freeze from a drift.

pub mod carry_forward;
pub(crate) mod carry_missed;
mod carry_record;
pub(crate) mod carry_started;
pub mod m0002_block_zones_v1;
pub mod m0003_template_sessions_v1;
pub mod m0007_agents_consolidate;
pub mod m0011_shared_store_backfill;
pub mod m0016_seed_starter_mcp_servers;
pub mod m0020_agent_color_backfill;
pub mod m0021_backfill_agent_bundles;
pub mod m0022_identity_store_links_backfill;
pub mod m0023_native_memory_versions_backfill;
pub mod m0024_native_memory_backfill_from_fs;
pub mod m0025_agents_launch_state_backfill;
pub mod m0026_registry_agent_id_rekey;
pub mod m0027_agents_workspace_backfill;
pub mod m0028_agent_child_tables_repoint_fk;
pub mod m0029_drop_legacy_agent_tables;
pub mod m0030_backfill_bundle_component_refs;
pub mod m0031_carry_skills_and_mcp_servers_to_identity_store;
pub mod m0032_drop_catalog_fk_from_ref_tables;
pub mod m0033_narrow_skill_global_uniqueness_index;
pub mod m0034_identity_history_backfill;
pub mod m0035_agent_owns_its_provider;
pub mod m0036_drop_bundle_mcp;
pub mod m0037_retire_old_pane_names;
pub mod m0038_drop_drone_runs_definition_fk;
pub mod m0039_vault_into_warden;
pub mod m0040_cron_jobs_to_db_jobs;
pub mod m0041_retire_untouched_starter_skills;
pub mod m0042_supervisor_modes_reset;
pub mod m0043_rotate_container_agent_keys;
pub mod m0044_warden_split;
pub mod m0045_palette_snap;
pub mod m0046_remove_empty_agent_bundles;
pub mod m0047_agents_drop_own_bundle;
pub mod m0048_seed_grok_muse_accounts;
pub mod m0049_drone_versions;
pub mod m0050_drone_checkpoints;
pub mod m0051_palette_12_snap;
pub mod m0052_drone_access;
pub mod m0053_history_into_audit;
pub mod m0054_rotate_host_agent_keys;
pub mod m0055_warden_into_drone;
pub mod m0056_drone_triggers;
pub mod m0057_schedule_creator_uid;
pub mod m0058_person_trigger_creators;
pub mod m0059_drone_grant_slugs;
pub mod m0060_settings_missed_renames;
pub mod m0061_agent_backdrop;
pub mod backup;
pub mod gate;
pub mod prepare;
pub mod runner;
mod own_state;
#[cfg(test)]
mod own_state_tests;
pub mod schema_probe;
#[cfg(test)]
mod additive_guard_tests;
#[cfg(test)]
mod phase5_tests;

pub(crate) use schema_probe::table_exists;

pub use carry_missed::retry_at_start as retry_carry_missed;
pub use gate::data_needs_preparing;
pub use gate::refuse_if_real_home_would_move;
pub use runner::count_pending_migrations;
pub use runner::doctor_report_for_instance;
pub use runner::run_migrate_command;
pub use runner::run_pending_migrations;
pub use runner::try_count_pending_migrations;
pub use runner::PendingCountError;

use std::path::PathBuf;

// ── Public types ─────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MigrationScope {
    /// Touches `~/.agentmux/shared/` — runs once regardless of channel.
    Global,
    /// Touches the current channel's data dir.
    Channel,
}

impl MigrationScope {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Global => "global",
            Self::Channel => "channel",
        }
    }
}

/// Context passed to every migration's `up()` call.
pub struct MigrationContext {
    /// `~/.agentmux` (or wherever AGENTMUX_SHARED_DIR's parent lives).
    pub home: PathBuf,
    /// Current channel's data directory (passed via `--wavedata`).
    pub data_dir: PathBuf,
    /// Path to the shared store (`~/.agentmux/shared/store.db`).
    pub shared_store_path: PathBuf,
    /// Path to the channel store (`<data_dir>/db/objects.db`).
    pub channel_store_path: PathBuf,
}

#[derive(Debug)]
pub struct MigrationError(pub String);

impl std::fmt::Display for MigrationError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.0)
    }
}

impl From<String> for MigrationError {
    fn from(s: String) -> Self {
        Self(s)
    }
}

impl From<&str> for MigrationError {
    fn from(s: &str) -> Self {
        Self(s.to_owned())
    }
}

/// Result of an applied migration's post-condition check
/// (`agentmux-srv migrate --verify`, SPEC_MIGRATION_SYSTEM_HARDENING_2026_08_03
/// Phase 1). `db_migrations` records only that `up()` returned `Ok` — never
/// that it wrote what it was meant to. A migration that can state its own
/// effect as a cheap query implements [`Migration::verify`]; the rest report
/// `NotVerifiable` and the doctor pass says so rather than guessing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VerifyOutcome {
    /// The migration declares no checkable post-condition (the default).
    NotVerifiable,
    /// The post-condition holds. The string is the evidence (counts, paths).
    Ok(String),
    /// Recorded applied, but the effect is not there — the F1/F2 "marker
    /// present, wrote nothing" shape the spec was written about.
    Mismatch(String),
    /// The check itself could not run (store unreadable, etc.). Treated
    /// like a mismatch for exit-code purposes: an unverifiable applied
    /// migration is not a passing one.
    Error(String),
}

impl VerifyOutcome {
    /// `true` for `Mismatch` and `Error` — the two outcomes that fail the pass.
    pub fn is_failure(&self) -> bool {
        matches!(self, Self::Mismatch(_) | Self::Error(_))
    }

    /// Short status word for CLI / NDJSON output.
    pub fn label(&self) -> &'static str {
        match self {
            Self::NotVerifiable => "n/a",
            Self::Ok(_) => "ok",
            Self::Mismatch(_) => "MISMATCH",
            Self::Error(_) => "error",
        }
    }

    /// The detail string, if any.
    pub fn detail(&self) -> &str {
        match self {
            Self::NotVerifiable => "",
            Self::Ok(s) | Self::Mismatch(s) | Self::Error(s) => s,
        }
    }
}

pub trait Migration: Send + Sync {
    fn id(&self) -> &'static str;
    fn scope(&self) -> MigrationScope;
    fn description(&self) -> &'static str;
    fn up(&self, ctx: &MigrationContext) -> Result<(), MigrationError>;

    /// Whether `up` reads the other channels' folders and stores on this machine (a backfill from every sibling
    /// `objects.db`, or from the machine's shared folder). A channel with state of its own starts empty and takes
    /// nothing from another channel, so the runner records such a migration as applied without running it.
    fn reads_other_channels(&self) -> bool {
        false
    }

    /// Post-condition check for an APPLIED migration. Must be read-only and
    /// cheap (a handful of queries / `exists()` calls) — it runs from a CLI
    /// doctor pass, never from startup. Default: nothing checkable. Override
    /// where the effect can be stated as a query; see `m0007` for the
    /// row-count shape and `m0002` for the marker-file shape.
    fn verify(&self, _ctx: &MigrationContext) -> VerifyOutcome {
        VerifyOutcome::NotVerifiable
    }
}

// ── Registry ─────────────────────────────────────────────────────────────────
//
// Ordered list of all migrations. Applied in order; each runs at most once
// (guarded by `db_migrations` in the shared store). Add new migrations at the
// end. Do NOT reorder or remove applied migrations — removals belong in a
// separate "retire" pass once the minimum supported upgrade path clears them.

static REGISTRY: &[&(dyn Migration + Sync)] = &[
    &m0002_block_zones_v1::M0002BlockZonesV1,
    &m0003_template_sessions_v1::M0003TemplateSessionsV1,
    &m0007_agents_consolidate::M0007AgentsConsolidate,
    &m0011_shared_store_backfill::M0011SharedStoreBackfill,
    &m0016_seed_starter_mcp_servers::M0016SeedStarterMcpServers,
    &m0020_agent_color_backfill::M0020AgentColorBackfill,
    &m0021_backfill_agent_bundles::M0021BackfillAgentBundles,
    &m0022_identity_store_links_backfill::M0022IdentityStoreLinksBackfill,
    &m0023_native_memory_versions_backfill::M0023NativeMemoryVersionsBackfill,
    &m0024_native_memory_backfill_from_fs::M0024NativeMemoryBackfillFromFs,
    &m0025_agents_launch_state_backfill::M0025AgentsLaunchStateBackfill,
    &m0026_registry_agent_id_rekey::M0026RegistryAgentIdRekey,
    &m0027_agents_workspace_backfill::M0027AgentsWorkspaceBackfill,
    &m0028_agent_child_tables_repoint_fk::M0028AgentChildTablesRepointFk,
    &m0029_drop_legacy_agent_tables::M0029DropLegacyAgentTables,
    &m0030_backfill_bundle_component_refs::M0030BackfillBundleComponentRefs,
    &m0031_carry_skills_and_mcp_servers_to_identity_store::M0031CarrySkillsAndMcpServersToIdentityStore,
    &m0032_drop_catalog_fk_from_ref_tables::M0032DropCatalogFkFromRefTables,
    &m0033_narrow_skill_global_uniqueness_index::M0033NarrowSkillGlobalUniquenessIndex,
    &m0034_identity_history_backfill::M0034IdentityHistoryBackfill,
    &m0035_agent_owns_its_provider::M0035AgentOwnsItsProvider,
    &m0036_drop_bundle_mcp::M0036DropBundleMcp,
    &m0037_retire_old_pane_names::M0037RetireOldPaneNames,
    &m0038_drop_drone_runs_definition_fk::M0038DropDroneRunsDefinitionFk,
    &m0039_vault_into_warden::M0039VaultIntoWarden,
    &m0040_cron_jobs_to_db_jobs::M0040CronJobsToDbJobs,
    &m0041_retire_untouched_starter_skills::M0041RetireUntouchedStarterSkills,
    &m0042_supervisor_modes_reset::M0042SupervisorModesReset,
    &m0043_rotate_container_agent_keys::M0043RotateContainerAgentKeys,
    &m0044_warden_split::M0044WardenSplit,
    &m0045_palette_snap::M0045PaletteSnap,
    &m0046_remove_empty_agent_bundles::M0046RemoveEmptyAgentBundles,
    &m0047_agents_drop_own_bundle::M0047AgentsDropOwnBundle,
    &m0048_seed_grok_muse_accounts::M0048SeedGrokMuseAccounts,
    &m0049_drone_versions::M0049DroneVersions,
    &m0050_drone_checkpoints::M0050DroneCheckpoints,
    &m0051_palette_12_snap::M0051Palette12Snap,
    &m0052_drone_access::M0052DroneAccess,
    &m0053_history_into_audit::M0053HistoryIntoAudit,
    &m0054_rotate_host_agent_keys::M0054RotateHostAgentKeys,
    &m0055_warden_into_drone::M0055WardenIntoDrone,
    &m0056_drone_triggers::M0056DroneTriggers,
    &m0057_schedule_creator_uid::M0057ScheduleCreatorUid,
    &m0058_person_trigger_creators::M0058PersonTriggerCreators,
    &m0059_drone_grant_slugs::M0059DroneGrantSlugs,
    &m0060_settings_missed_renames::M0060SettingsMissedRenames,
    &m0061_agent_backdrop::M0061AgentBackdrop,
];
