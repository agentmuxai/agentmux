// Copyright 2025-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Identity / account / agent-identity-link command payloads (v6 + v7).
//! See docs/specs/archive/SPEC_FORGE_IDENTITY_AGENT_INSTANCES_IMPL_2026_04_20.md.
//! Strings use snake_case for cross-language parity with mstore.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, Default, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct CommandListIdentityAccountsData {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub provider: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct CommandGetIdentityAccountData {
    pub id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct CommandDeleteIdentityAccountData {
    pub id: String,
    /// For an OAuth account whose grant is revoked at the provider before it
    /// is deleted (Google): when true, a revoke that fails leaves the account
    /// in place (`deleted: false`), so the user can retry while the token is
    /// still there. When false (the default) the account is deleted anyway
    /// and the failure is reported in the result's `revoke`.
    #[serde(default)]
    #[ts(as = "Option<bool>", optional)]
    pub require_revoke: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct CommandLinkAgentIdentityData {
    pub agent_id: String,
    pub account_id: String,
    pub provider: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct CommandUnlinkAgentIdentityData {
    pub agent_id: String,
    pub provider: String,
    /// Skip the `agentcredentials:revoked:<agent_id>` broadcast (see the
    /// handler's own comment — spec-mandated for a genuine unbind, since a
    /// live process still holds the unlinked account's tokens until
    /// restarted). Set when this unlink is really an ALIAS MIGRATION — the
    /// same credential is staying bound to the agent under its canonical
    /// provider id, just cleaning up the now-redundant legacy-alias row
    /// (reagent P2 on PR #2414: the generic revoked event made a successful
    /// re-login show "Credentials revoked" immediately afterward). Default
    /// false — every existing caller is a real unbind and keeps disclosing.
    #[serde(default)]
    pub silent: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct CommandListAgentIdentitiesData {
    pub agent_id: String,
}


/// Result of `unlinkagentidentity`. Was an inline `json!({ "unlinked": .. })`.
/// False means there was no link to remove — the unlink is idempotent, so this
/// is "was something actually removed", not an error flag.
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct UnlinkAgentIdentityResult {
    pub unlinked: bool,
}

/// Result of `account.oauth.cancel`. Was an inline
/// `json!({ "cancelled": .. })`. False means there was no in-flight flow.
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct AccountOAuthCancelResult {
    pub cancelled: bool,
}

/// Request for `listallagentidentities`. The handler ignores its payload, but
/// this must be a struct rather than `()`: the stub calls it with `{}`, and
/// serde deserializes `()` only from JSON `null`, so a unit Req would reject
/// every real call at runtime while passing every CI gate.
#[derive(Debug, Clone, Default, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct CommandListAllAgentIdentitiesData {}

#[derive(Debug, Deserialize, Serialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
#[serde(rename_all = "camelCase")]
pub struct StartProviderAuthReq {
    pub provider_id: String,
    /// Vestigial — bundle mode (a successful auth adding the account to
    /// a named group of accounts) was retired in Phase 4c of
    /// SPEC_PRESET_TO_BUNDLE_REFACTOR_2026_07_02.md. Kept on the wire
    /// shape only; no frontend caller sends it.
    #[serde(default)]
    #[ts(optional)]
    pub into_bundle_id: Option<String>,
    /// When `true`, srv mints or reuses the account and a successful auth
    /// persists a standalone `IdentityAccount`; the agent<->account link is
    /// written later, once the agent exists. No frontend caller sets it
    /// since the launch modal (whose `AuthFlowController` sent `true`) was
    /// removed: the agent pane's login (`flows/login-backend.ts`) leaves it
    /// `false` and persists the account itself.
    #[serde(default)]
    pub direct_account: bool,
    /// Direct-account reconnect: non-empty to refresh an already-
    /// linked account's tokens in place (same isolation dir, same
    /// account row updated). Empty mints a fresh account id. Ignored
    /// unless `direct_account` is set.
    #[serde(default)]
    pub existing_account_id: String,
    /// Resolved CLI path. The frontend calls `resolvecli` first to
    /// install / locate the provider's CLI; the resulting path is
    /// passed here. Keeps the provider table single-sourced in the
    /// frontend.
    pub cli_path: String,
    /// e.g. `["auth", "login"]` from the provider definition's
    /// `authLoginCommand` field.
    pub auth_login_args: Vec<String>,
    /// e.g. `["auth", "status", "--json"]` — used to confirm
    /// authentication after the CLI emits its success line.
    pub auth_check_args: Vec<String>,
    /// A container agent's pane: the sign-in runs in that agent's container (its harness's own sign-in, written into the agent's own
    /// volume), not on this computer. `cli_path` and the argument lists are then not used: srv runs the harness's one sign-in.
    #[serde(default)]
    #[ts(optional)]
    pub container_block_id: Option<String>,
    /// Env vars to inject at spawn time. Per-provider auth
    /// isolation env vars come here (CLAUDE_CONFIG_DIR, CODEX_HOME,
    /// GEMINI_CLI_HOME, etc.).
    #[serde(default)]
    pub auth_env: std::collections::HashMap<String, String>,
    /// Spawn the auth login subprocess under a PTY (instead of plain
    /// piped stdio). Required by providers whose auth subcommand
    /// checks `isatty()` and refuses to run otherwise (currently
    /// OpenClaw's `models auth login --provider <id>`). The flag is
    /// forwarded down to the CEF host's `run_cli_login` which picks
    /// the PTY branch when set.
    #[serde(default)]
    pub requires_tty: bool,
}
