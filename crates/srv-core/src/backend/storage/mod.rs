// Copyright 2025-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Storage layer: SQLite-backed object store and file store.
//! Port of Go's pkg/mstore and pkg/filestore.

pub mod agent_activity_summaries;
pub mod agent_bundles;
pub mod agent_credentials;
pub mod agent_groups;
pub mod agent_jekt_keys;
pub mod agent_tokens;
mod env_seal;
mod seal_boot;
pub mod agent_lan_keys;
pub mod agent_uid_keys;
pub mod agent_wan_keys;
pub mod stored_keys_withheld;
pub mod sealed_signins;
pub mod db_copy;
pub mod drone_store;
pub mod drone_types;
pub mod wan_identity;
pub mod agent_native_memory;
pub mod agent_native_memory_versions;
pub mod jekt_held;
pub mod dreams;
pub mod dreams_spend;
pub mod job_cloud;
pub mod job_events;
pub mod job_incidents;
pub mod job_run_spend;
pub mod job_runs;
pub mod lan_peer_pin_installs;
pub mod lan_peer_pubkey_pins;
pub mod lan_peer_uid_pins;
pub mod agents;
pub mod agents_consolidate;
pub mod background_container_calls;
pub mod background_tasks;
pub mod content;
pub mod bulletins;
pub mod chat;
pub mod chat_block;
pub mod chat_lan;
#[cfg(test)]
mod chat_tests;
#[cfg(test)]
mod chat_block_tests;
#[cfg(test)]
mod chat_lan_tests;
pub mod coord_posts;
pub mod user_workspaces;
pub mod container_limits;
pub mod spend_day;
pub mod conversation_trust_grants;
pub mod cron;
pub mod def_registry_mirror;
#[cfg(test)]
mod def_upgrade_tests;
pub mod error;
pub mod filestore;
pub mod history;
pub mod host_lan_keys;
pub mod identities;
pub mod managed;
pub mod project_instructions;
pub mod mcp_origin;
pub mod mcp_servers;
pub mod bundles;
pub mod bundle_scope;
pub mod bundle_versions;
pub mod migrations;
pub mod muxbus;
pub mod muxbus_load;
pub mod muxbus_presence;
pub mod registry_mirror;
pub mod builtin_seeds;
pub mod skill_app;
pub mod agent_cli_source;
pub mod agent_intro;
pub mod jekt_seen;
pub mod skill_optout;
pub mod skill_reach;
pub mod skill_source;
pub mod skills;
pub mod snapshot;
pub mod store;
pub mod timed_mutex;
pub mod vault;
mod vault_account_key;
pub mod vault_archive;
pub mod vault_changes;
pub mod vault_leases;
pub mod vault_sync;
pub mod vault_versions;
pub mod viewer_devices;
pub mod agent_input_history;
pub mod widget_storage;
pub mod work_board;
pub mod work_board_stages;
pub mod work_boards;
pub mod work_claims;
pub mod google_grants;
pub mod people;
pub mod work_deps;
pub mod work_media;
pub mod work_card_prs;
pub mod work_spend;
pub mod work_tokens;
pub mod work_rollup;
pub mod work_waste;
pub mod work_pr_match;
pub mod work_prs;
pub mod work_queue;
pub mod work_schema;

pub use agent_bundles::{agent_picked_bundles, format_agent_bundle_block, join_startup_blocks};
pub use agent_native_memory_versions::{NativeMemoryVersion, NativeMemoryVersionSummary};
pub use bundle_versions::{BundleVersion, BundleVersionSummary};
pub use agents::{AgentDefinition, InstanceUpdate};
pub use content::AgentContent;
pub use error::StoreError;
#[allow(unused_imports)]
pub use history::AgentHistory;
pub use mcp_origin::{McpBinding, McpOrigin};
pub use mcp_servers::{McpServer, McpServerReach};
pub use bundles::{format_global_bundle_block, global_bundle_sections, BundleReseedOutcome, GlobalMemorySection};
pub use skills::{AgentSkill, Skill};
