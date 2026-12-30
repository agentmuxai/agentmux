// Copyright 2025-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Miscellaneous RPC payloads: authentication, id resolution, file data,
//! events, route/wait, block/wave/workspace info, connection status,
//! notifications, rpc opts/context, vars, time series, remote info, and the
//! tool-store command shapes.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use crate::backend::oref::ORef;
use crate::backend::obj::{Block, Workspace};

use super::{is_zero_i64, is_zero_usize};

/// Matches Go's `CommandAuthenticateRtnData`
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct CommandAuthenticateRtnData {
    pub routeid: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub authtoken: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub env: Option<HashMap<String, String>>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub initscripttext: String,
}

/// Matches Go's `CommandAuthenticateTokenData`
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CommandAuthenticateTokenData {
    pub token: String,
}

/// Matches Go's `CommandDisposeData`
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CommandDisposeData {
    pub routeid: String,
}

/// Matches Go's `CommandResolveIdsData`
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CommandResolveIdsData {
    #[serde(default)]
    pub blockid: String,
    pub ids: Vec<String>,
}

/// Matches Go's `CommandResolveIdsRtnData`
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CommandResolveIdsRtnData {
    pub resolvedids: HashMap<String, ORef>,
}

/// Matches Go's `FileDataAt`
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FileDataAt {
    pub offset: i64,
    #[serde(default, skip_serializing_if = "is_zero_usize")]
    pub size: usize,
}

/// Matches Go's `FileData`
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct FileData {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub info: Option<FileInfo>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub data64: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub entries: Option<Vec<FileInfo>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<FileDataAt>,
}

/// Matches Go's `FileInfo`
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct FileInfo {
    pub path: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub dir: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub name: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub notfound: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub opts: Option<FileOpts>,
    #[serde(default, skip_serializing_if = "is_zero_i64")]
    pub size: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub meta: Option<HashMap<String, serde_json::Value>>,
    #[serde(default, skip_serializing_if = "is_zero_i64")]
    pub modtime: i64,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub isdir: bool,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub mimetype: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub readonly: bool,
}

/// Matches Go's `FileOpts`
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct FileOpts {
    #[serde(default, skip_serializing_if = "is_zero_i64")]
    pub maxsize: i64,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub circular: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub ijson: bool,
    #[serde(default, skip_serializing_if = "is_zero_usize")]
    pub ijsonbudget: usize,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub truncate: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub append: bool,
}

/// Matches Go's `CommandEventReadHistoryData`
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct CommandEventReadHistoryData {
    pub event: String,
    pub scope: String,
    #[serde(default)]
    pub maxitems: usize,
}

/// Matches Go's `CommandWaitForRouteData`
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CommandWaitForRouteData {
    pub routeid: String,
    #[serde(default)]
    pub waitms: i64,
}

/// Matches Go's `BlockInfoData`
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BlockInfoData {
    pub blockid: String,
    pub tabid: String,
    pub workspaceid: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub block: Option<Block>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub files: Option<Vec<FileInfo>>,
}

/// Matches Go's `MuxInfoData`
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct MuxInfoData {
    #[serde(default)]
    pub version: String,
    #[serde(default)]
    pub clientid: String,
    #[serde(default)]
    pub buildtime: String,
    #[serde(default)]
    pub configdir: String,
    #[serde(default)]
    pub datadir: String,
}

/// Matches Go's `WorkspaceInfoData`
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorkspaceInfoData {
    pub windowid: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspacedata: Option<Workspace>,
}

/// Matches Go's `ConnStatus`
#[derive(Debug, Clone, Serialize, Deserialize, Default, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct ConnStatus {
    pub status: String,
    #[serde(default)]
    pub connection: String,
    #[serde(default)]
    pub connected: bool,
    #[serde(default)]
    pub hasconnected: bool,
    #[serde(default)]
    pub activeconnnum: i32,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    #[ts(as = "Option<String>", optional)]
    pub error: String,
}

/// Matches Go's `MuxNotificationOptions`
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct MuxNotificationOptions {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub title: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub body: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub silent: bool,
}

/// Matches Go's `RpcOpts`
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct RpcOpts {
    #[serde(default, skip_serializing_if = "is_zero_i64")]
    pub timeout: i64,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub noresponse: bool,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub route: String,
}

/// Matches Go's `RpcContext`
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct RpcContext {
    #[serde(default, skip_serializing_if = "String::is_empty", rename = "ctype")]
    pub client_type: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub blockid: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub tabid: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub conn: String,
    /// Slug of the authenticated agent from `bus:register`. Empty for non-agent
    /// connections (plain WebSocket, CEF UI). MuxAPI handlers use this for S1
    /// enforcement — reject if empty (unauthenticated), reject if ≠ request agent_id.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub agent_id: String,
    /// The CEF host vouched that this connection is the AgentMux window's
    /// (`server::operator_proof`), or, on a headless srv, a browser the person
    /// signed in opened it (a confirmed local session). Set only by srv, never
    /// read from the wire, and dropped when the connection registers as an agent.
    #[serde(skip)]
    pub operator_proven: bool,
    /// Set with `operator_proven` when a registered external host attested the connection (a headless
    /// server's host vouching for the person who signed in to it): that person's id. `None` for the
    /// CEF host's proof and a local browser session. Set only by srv.
    #[serde(skip)]
    pub operator_person: Option<String>,
    /// The unix second an external host's proof lapses; `None` for a proof that has no lease. Set only by srv.
    #[serde(skip)]
    pub operator_proof_until: Option<u64>,
}

impl RpcContext {
    /// Operator-only actions need the host's proof: the connection must be
    /// the AgentMux window's, proven through the CEF host (or, on a headless
    /// srv, opened by a browser the person signed in), and not registered as
    /// an agent. Holding the instance auth key is not enough. `why`
    /// completes "FORBIDDEN: …".
    pub fn operator_only(&self, why: &str) -> Result<(), String> {
        if !self.agent_id.is_empty() {
            Err(format!("FORBIDDEN: {why}"))
        } else if self.operator_proven && !self.operator_proven_now() {
            // The marker "isn't the AgentMux window" is what the app matches to prove the connection again.
            Err(format!("FORBIDDEN: {why} (this connection isn't the AgentMux window: its sign-in with the host has ended, reconnect to it)"))
        } else if !self.operator_proven_now() {
            Err(format!("FORBIDDEN: {why} (this connection isn't the AgentMux window)"))
        } else {
            Ok(())
        }
    }

    /// Is the operator's proof in force right now: given, and not past its lease. A proof from an external
    /// host lapses at `operator_proof_until`; the CEF host's and a local session's have no lease.
    pub fn operator_proven_now(&self) -> bool {
        self.operator_proven && self.operator_proof_until.is_none_or(|until| agentmux_common::time::now_secs_u64() < until)
    }

    /// The operator's window, proven: what tests hand an operator-only
    /// handler that should let the operator through.
    #[cfg(any(test, feature = "test-support"))]
    pub fn operator_for_tests() -> Self {
        Self { operator_proven: true, ..Default::default() }
    }
}

/// Matches Go's `CommandVarData`
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CommandVarData {
    pub key: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub val: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub remove: bool,
    #[serde(default)]
    pub zoneid: String,
    #[serde(default)]
    pub filename: String,
}

/// Matches Go's `CommandVarResponseData`
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CommandVarResponseData {
    pub key: String,
    #[serde(default)]
    pub val: String,
    #[serde(default)]
    pub exists: bool,
}

/// Matches Go's `TimeSeriesData`
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct TimeSeriesData {
    #[ts(type = "number")]
    pub ts: i64,
    pub values: HashMap<String, f64>,
    /// Backend uptime in seconds, from a MONOTONIC clock (`sysinfo::uptime_secs`)
    /// — NOT `ts` minus some earlier wall-clock stamp. Only the top-level
    /// sysinfo tick carries it; per-block stats and the CPU-stream RPCs leave
    /// it `None`, hence `skip_serializing_if` so their payload shape is
    /// byte-for-byte unchanged.
    ///
    /// Exists because the frontend previously derived uptime by subtracting
    /// the host's wall-clock `backend_started_at` from this struct's own
    /// wall-clock `ts`, which goes permanently negative after any backwards
    /// clock step. See `frontend/app/statusbar/backend-uptime.ts`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional, type = "number")]
    pub uptime_secs: Option<u64>,
}

/// Matches Go's `RemoteInfo`
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct RemoteInfo {
    #[serde(default)]
    pub clientarch: String,
    #[serde(default)]
    pub clientos: String,
    #[serde(default)]
    pub clientversion: String,
    #[serde(default)]
    pub shell: String,
}

// ---- Tool store command data types ----

#[derive(Debug, Clone, Serialize, Deserialize, Default, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct CommandInstallToolData {
    pub tool_ids: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct GetToolStatusResult {
    pub tools: Vec<crate::backend::tool_store::ToolStatusEntry>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct InstallToolResult {
    pub installed: Vec<String>,
    pub failed: Vec<InstallFailure>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct InstallFailure {
    pub id: String,
    pub error: String,
}

/// `voice.checkPath` request — the whisper.cpp CLI/model path the Settings →
/// Recording section wants an existence check for.
///
/// Named (rather than an inline `serde_json::from_value` struct in the
/// handler) so the RPC bindings generator can emit it — see
/// `docs/specs/SPEC_RPC_BINDINGS_CODEGEN_2026_09_07.md` §3.1.
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct CommandVoiceCheckPathData {
    pub path: String,
}

/// `voice.checkPath` response. Was an anonymous `json!({"exists": ..})`
/// before this type existed to name it for the generator.
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct VoiceCheckPathResult {
    pub exists: bool,
}

/// `bookmarks.list` / `.add` / `.remove` response — each answers with the full
/// list, so they share one type. Was an anonymous `json!({"bookmarks": ..})`
/// before this existed to name it for the RPC bindings generator.
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct BookmarksResult {
    pub bookmarks: Vec<crate::backend::bookmarks_store::BrowserBookmark>,
}

/// `bookmarks.add` request — save this page, unless its URL is saved already.
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct CommandBookmarksAddData {
    pub url: String,
    pub title: String,
    pub favicon_url: String,
}

/// `bookmarks.remove` request — take the bookmark for this URL off the list.
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct CommandBookmarksRemoveData {
    pub url: String,
}

/// `bookmarks.list` request — no arguments, but deliberately a struct rather
/// than `()`. Serde deserializes `()` ONLY from JSON `null`, and the frontend
/// stub sends `{}`, so a unit Req makes every list call fail at runtime with
/// "invalid type: map, expected unit" — invisible to the compiler and to any
/// test that does not exercise the real payload (codex P1 on PR #3293). An
/// empty struct accepts `{}` and ignores unknown keys, matching the previous
/// untyped handler's behaviour of ignoring `data` entirely.
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct CommandBookmarksListData {}

/// Every `browser_profiles.*` command answers with the whole list; `created`
/// is the new profile, from `browser_profiles.create`
/// (SPEC_BROWSER_PANE_PROFILES_MENU_2026_10_09.md §6).
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct BrowserProfilesResult {
    pub profiles: Vec<crate::backend::browser_profiles_store::BrowserProfile>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub created: Option<crate::backend::browser_profiles_store::BrowserProfile>,
    /// How many saved sign-ins each profile holds in the Vault, by profile id
    /// (none listed for a profile with none).
    #[serde(default)]
    pub signins: std::collections::BTreeMap<String, u32>,
}

/// `browser_profiles.list`: no arguments (a struct, so `{}` deserializes).
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct CommandBrowserProfilesListData {}

/// `browser_profiles.create`: a name, and a colour or the palette's next.
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct CommandBrowserProfileCreateData {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub color: Option<String>,
}

/// `browser_profiles.update`: rename, recolour, and/or switch "Agents may use
/// this profile".
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct CommandBrowserProfileUpdateData {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub color: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub agents_allowed: Option<bool>,
}

/// `browser.signin_offer_answer`: the person's answer to pane `block_id`'s
/// strip `id` for a sign-in a page sent: `save`, `never` (for this site), `not_now` or `undo`.
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct CommandBrowserSigninOfferAnswerData {
    pub block_id: String,
    pub id: String,
    pub answer: String,
}

/// `browser.signin_fill`: type saved sign-in `entry` into pane `block_id`'s
/// sign-in form, chosen by the person from the pane's operator-only menu.
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct CommandBrowserSigninFillData {
    pub block_id: String,
    pub entry: String,
}

/// `browser.signup_password`: make a password for the new-password field pane
/// `block_id` offers, keep it in the Vault and fill it, chosen by the person
/// from the pane's operator-only menu.
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct CommandBrowserSignupPasswordData {
    pub block_id: String,
}

/// `browser.signin_list_close`: the person pressed in the app's own UI (outside the page) while pane
/// `block_id`'s list of saved sign-ins showed: close it, in srv and in the page's listener.
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct CommandBrowserSigninListCloseData {
    pub block_id: String,
}

/// `browser.signin_stop`: the person stops agent sign-in notice `id` in pane `block_id`.
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct CommandBrowserSigninStopData {
    pub block_id: String,
    pub id: String,
}

/// `browser_profiles.delete`: the profile, its open tabs and its saved data.
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct CommandBrowserProfileDeleteData {
    pub id: String,
    /// Its saved sign-ins: `true` deletes them with it; left out, they move to
    /// Personal (spec SPEC_VAULT_GENERATE_CAPTURE_AND_BROWSER_SIGNINS_2026_10_28.md §9.4).
    #[serde(default)]
    #[ts(optional)]
    pub delete_signins: Option<bool>,
}

/// Request for `gettoolstatus`. The handler ignores its payload, but this must
/// be a struct rather than `()`: the stub calls it with no argument, which the
/// RPC client sends as `{}`, and serde deserializes `()` only from JSON `null`.
#[derive(Debug, Clone, Default, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct CommandGetToolStatusData {}
