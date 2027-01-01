// Copyright 2025-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Identity injection at agent CLI spawn time.
//!
//! When an agent instance is launched, the launch records an
//! `identity_id` on the `db_agent_instances` row (v7 schema). Right
//! before the CLI subprocess starts, this module:
//!
//! 1. Looks up the active instance for the spawning block.
//! 2. Reads its `identity_id` (a legacy filter value; credentials come
//!    from the links in step 3, not from this).
//! 3. Reads the direct `db_agent_identity_links` rows for the instance's
//!    definition.
//! 4. For each link: looks up the Account row, resolves its
//!    `SecretRef` to a plaintext value, looks up the provider →
//!    env-var matrix, and merges those env vars into the spawn
//!    `env_vars` HashMap.
//!
//! Failure modes differ by provider class. An api-key-class failure
//! (missing account, unresolvable secret, unknown provider) is logged and
//! skipped. An oauth-class provider with no resolvable bound account
//! blocks the spawn (`resolver::inject`'s `gate_oauth_failure`); there is
//! no fallback to the user's global CLI login.
//!
//! Closes Phase 2 of issue #678 (the per-instance injection layer).
//! Phase 1 (Account registry + UI) and the v7 schema reshape (Bundle
//! entity) were prerequisites; Phase 3 (encrypted vault, OAuth flows)
//! is deferred.

pub mod account_email;
mod account_identity_files;
mod kept_data;
pub mod sign_in_hook;
pub mod auth_dirs;
pub mod accounts_changed;
pub mod account_merge;
pub mod account_names;
pub mod auth_diag;
pub mod auth_patterns;
pub mod auth_session;
pub mod browser_credential_store;
pub mod cleanup;
pub mod linux_keyring;
#[cfg(target_os = "linux")]
pub(crate) mod secret_bus;
mod keychain_names;
pub mod credential_watch;
pub mod sign_in_watch;
pub mod signin_seal;
pub mod foreign_dir;
pub mod aws_broker;
pub mod github_connect;
pub mod gmail_early;
pub mod google_offered;
pub mod github_installs;
pub mod github_trip;
pub mod gh_agent_token;
pub mod github_hooks;
pub mod github_tokens;
pub mod workflow_grants;
pub mod key_home;
pub mod key_validator;
pub mod oauth_client;
mod oauth_reach;
pub mod oauth_tokens;
pub mod resolver;
pub mod secret_dpapi;
pub mod secret_sealing;
pub mod secret_store;
mod secret_store_lock;
pub mod stable_account;
pub mod token_warmup;

// Legacy convenience re-export — newer call sites use
// `resolver::inject_identity_env_with_broker` directly so the OAuth
// expiry probe (PR D, spec §4.4) can publish on status change. The
// broker-less wrapper is kept for tests and is intentionally allowed
// to be unused in production.
#[allow(unused_imports)]
pub use resolver::inject_identity_env;
