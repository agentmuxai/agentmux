// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Shared, cross-version named-agent registry. File-per-agent JSON
//! tree at `<shared_home>/agents/registry/`. See
//! `docs/specs/SPEC_SHARED_AGENT_REGISTRY_2026_05_12.md`.
//!
//! PR A — Parallel-write only. The `Store` `instance_*` mutators
//! call `Registry::{upsert,retire,unretire,hard_delete}` after their
//! SQL execute() succeeds. Frontend RPCs still source rows from
//! SQLite; the registry files are populated but not yet read.
//!
//! `MIN_SUPPORTED_SCHEMA`, `ValidationError`, `RegistryError`, and
//! `Registry::list_active` are part of the registry's stable surface
//! but are only consumed by tests + by PR B's read-path swap. The
//! `allow(dead_code)` on the re-exports keeps that intent explicit.

#![allow(dead_code, unused_imports)]

pub mod atomic;
pub mod complete_enumeration;
pub mod def_migrate;
pub mod def_record_lock;
pub mod def_schema;
pub mod def_slug_index;
pub mod def_store;
pub mod leases;
/// Blocking, exclusive, cross-process file lock (flock / LockFileEx), also
/// used by `backend::cli_install` to serialize installs into the shared CLI dir.
pub(crate) use leases::{lock_exclusive, try_lock_exclusive, try_lock_exclusive_range};
pub mod migrate;
pub mod paths;
pub mod schema;
pub mod shared_guard;
pub mod store;
pub mod unreadable;
pub mod work_store;

#[cfg(test)]
mod tests;

#[cfg(test)]
pub(crate) mod upgrade_shapes_tests;

pub use unreadable::UnreadableRecord;
pub use migrate::{
    backfill_source_bases_once, enumerate_objects_dbs, migrate_from_sqlite_once, MigrateStats,
    SourceBackfillStats,
};
pub use paths::{
    resolve_identity_store_path, resolve_isolated_work_store_path, resolve_shared_definitions_dir, resolve_shared_instances_dir, resolve_shared_lan_instances_dir,
    resolve_shared_reactive_dir, resolve_shared_registry_dir, resolve_shared_store_path,
    resolve_shared_transcripts_dir,
};
// crate-internal only — see resolve_global_shared_root's doc comment for why
// migrations/runner.rs must call this directly instead of deriving `home`
// from resolve_shared_store_path()'s (isolation-aware) return value.
pub use paths::{resolve_global_shared_root, shared_root_ignoring_deferral};
pub use complete_enumeration::enumerate_objects_dbs_complete;
pub use def_migrate::{migrate_definitions_global_once, DefMigrateStats};
pub use def_schema::{
    DefContentBlob, DefSkillBlob, DefValidationError, DefinitionRecord, DefinitionRecordV1,
    FormerSlug, AgentSeat, Handover, DEF_MAX_SUPPORTED_SCHEMA, DEF_MIN_SUPPORTED_SCHEMA,
};
pub use def_slug_index::SlugEntry;
pub use def_store::{record_bytes, DefStoreError, DefinitionStore, LockedRecord, SlugAllocationLock};
pub use leases::{ClaimantInfo, Lease, LeaseError, LeaseHolder, LeaseStore, LEASE_TTL_MS, RENEW_INTERVAL_MS};
pub use schema::{
    NamedAgentRecord, NamedAgentRecordV1, ValidationError, MAX_SUPPORTED_SCHEMA,
    MIN_SUPPORTED_SCHEMA,
};
pub use store::{RecordScope, Registry, RegistryError};
