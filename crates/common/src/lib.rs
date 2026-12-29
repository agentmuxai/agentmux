// Copyright 2025-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Shared utilities for AgentMux crates.

pub mod agent_create_types;
pub mod api_types;
pub mod place_args;
pub mod plain_label;
pub mod self_ref;
pub mod appimage_record;
pub mod file_rename_types;
pub mod ui_record_types;
pub mod ui_screenshot_types;
pub mod gateway_stamp;
#[cfg(windows)]
pub mod background_call;
#[cfg(windows)]
pub mod call_job;
pub mod browser_control_types;
pub mod build_kind;
pub mod build_slot;
pub mod checkout;
pub mod client_events;
mod cli;
pub mod copy_into_dir;
pub mod data_paths;
pub mod deeplinks;
pub mod dev_home_guard;
mod data_home;
pub mod disk_space;
pub mod mcp_config_path;
pub mod github_broker_shim;
pub mod desktop_upgrade;
pub mod headless_upgrade;
pub mod credential_prompt;
pub mod errors;
pub mod event_log;
pub mod hash16;
pub mod home;
pub mod ipc;
pub mod jekt_files;
pub mod jekt_local;
pub mod jekt_sign;
pub mod jekt_windows;
pub mod message_terms;
pub mod keysvc;
pub mod lan_firewall_rules;
pub mod lan_install_binding;
pub mod layout_intent;
pub mod layout_types;
pub mod pin;
// A build that ships never has the test-only release source. Test builds are made in the dev profile, which keeps debug assertions on;
// a release-profile build with the feature on does not compile.
#[cfg(all(feature = "test-release-source", not(test), not(debug_assertions)))]
compile_error!("the `test-release-source` feature is for test builds only; a release build must not enable it");
#[cfg(feature = "test-release-source")]
pub mod test_release_source;
pub mod server_kind;
pub mod log_retention;
pub mod macos_protected;
pub mod muxbus_reconnect;
pub mod incidents;
pub mod left_running;
pub mod log_address;
pub mod login_pty;
pub mod owner_only;
pub mod package_entry;
pub mod pagefile;
pub mod platform_name;
pub mod agent_roots;
pub mod allowed_origins;
pub mod high_stakes_sites;
pub mod stripe_test_mode;
pub mod debug_privilege;
pub mod popup_rules;
pub mod url_guard;
pub mod process;
pub mod process_hardening;
pub mod process_restrictions;
pub mod pii_mask;
pub mod quit_question;
pub mod record_events;
pub mod redact;
pub mod sign_in;
pub mod runtime_mode;
pub mod test_offscreen;
#[cfg(target_os = "macos")]
mod test_offscreen_macos;
pub mod capture_shape;
pub mod secret_shape;
pub mod typed_secrets;
pub mod shown_once;
pub mod shown_url;
pub mod secret_eq;
pub mod secret_env;
pub mod system_certs;
pub mod task_scheduler;
#[cfg(feature = "local-http")]
pub mod local_http;
pub mod settings_file;
mod settings_patch;
pub mod settings_jsonc;
pub mod settings_path;
pub mod shell_quote;
pub mod slug;
pub mod srv_binary;
pub mod srv_estart_wait;
pub mod srv_stderr;
pub mod stop_window;
pub mod time;
#[cfg(feature = "tls-provider")]
pub mod tls_provider;
pub mod tokens;
pub mod toolchain_path;
pub mod external_env;
pub mod fresh_path;
pub mod open_url;
pub mod update_manifest;
pub mod user_path;
pub mod win32;
pub mod x11_liveness;
#[cfg(target_os = "linux")]
pub mod xauthority;

pub use cli::{find_cli, find_on_path, make_cli_cmd, make_cli_cmd_in, make_cli_std_cmd, resolve_cli_spawn_target, resolve_cli_spawn_target_in};
pub use data_paths::{
    ensure_history_link,
    isolated_muxbus_reconnect_enabled, isolated_muxbus_reconnect_reason, isolated_settings_enabled,
    isolated_settings_reason, channel_state_is_own, state_dir_env, DataPaths, IsolatedMuxbusReconnectReason,
    IsolatedSettingsReason,
};
pub use errors::{AgentMuxError, AmxCode};
pub use settings_path::{settings_dir_for, SETTINGS_FILE};
pub use pin::PinRecord;
pub use layout_intent::{LayoutEdge, LayoutIntent, LayoutResizeOp, LayoutViewState};
pub use layout_types::{
    FlexDirection, LayoutClientSlices, LayoutNode, LayoutNodeData, SplitPosition,
    StackMovePosition,
};
pub use runtime_mode::{is_dev_build_exe, is_dev_self, RuntimeMode};
pub use fresh_path::{effective_path, refresh_path, refreshed_path, Refreshed};
#[cfg(unix)]
pub use toolchain_path::refresh_login_path_cache;
pub use toolchain_path::{
    enrich_current_process_path, enrich_current_process_path_cached, last_resolved_login_path, looks_like_launchd_default,
    resolve_login_path, EnrichOutcome, EnrichedPath, PathSource,
};

/// The HTTP header that carries srv's instance auth key, on every route and
/// on the `/ws` upgrade. srv checks it in `crates/srv/src/server/auth.rs`;
/// every Rust client (mcp, cef, bashwrap, launcher, srv's own forwards)
/// sends it under this name. The frontend's twin is `AUTH_KEY_HEADER` in
/// `frontend/util/sharedconst.ts`. HTTP header names are case-insensitive,
/// so this is the spelling we send, not the only one srv accepts.
pub const AUTH_KEY_HEADER: &str = "X-AuthKey";

/// Crate-wide test-only lock for env-var-touching tests. Both
/// `runtime_mode::tests` and `data_paths::tests` mutate process-global
/// env vars (`AGENTMUX_RUNTIME_MODE`, `AGENTMUX_HOME_OVERRIDE`, etc.);
/// without a lock that's shared ACROSS modules, cargo's parallel test
/// runner can race a setter in one module against a reader in the
/// other. A per-module `static Mutex<()>` was insufficient — they
/// need to share the same Mutex instance.
#[cfg(test)]
pub(crate) static TEST_ENV_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

// This test binary must hold this checkout's code, not another clone's from
// a shared target directory (`agentmux_common::checkout`).
#[cfg(test)]
crate::checkout_guard!();
