// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Move in: bringing a person's scattered agent history into AgentMux.
//! SPEC_MOVE_IN_MIGRATION_2026_12_11.md. The read-only half first (the stores it knows, the parsers that read
//! them, the inventory a dry run reports, and the plan other steps read), then the ingest into the store.

pub mod canonical;
pub mod create;
pub mod domains;
pub mod dream;
pub mod environment;
pub mod ingest;
pub mod inventory;
pub mod manifest;
pub mod never_read;
pub(crate) mod older_copies;
pub mod ongoing;
pub mod parsers;
pub mod plan;
pub mod privacy;
pub mod secrets;
pub mod session;
pub mod stores;
pub mod team;
pub mod threads;
pub mod vault_store;

pub use inventory::Inventory;
pub use session::{Message, Role, Session};
pub use stores::{Capability, Os, Store, Tool};
