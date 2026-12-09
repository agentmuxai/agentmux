// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Canonical HTTP request/response DTOs shared between agentmux-srv,
//! agentmux-mcp, and agentmux-bashwrap.  Every struct here is the single
//! source of truth for the corresponding wire shape; the three crates all
//! import rather than redeclare these types.

use serde::{Deserialize, Serialize};
pub use crate::file_rename_types::FileRenameRequest;
pub use crate::ui_record_types::{UiRecordRequest, UiRecordResponse};
pub use crate::ui_screenshot_types::{ScreenshotRegion, UiScreenshotRequest, UiScreenshotResponse};
pub use crate::agent_create_types::{ContainerAsk, CreateAgentRequest, ImportAgentRequest, RouteAsk, SpawnAgentRequest, SpawnManyRequest, SpawnWorkerSpec};
pub use crate::browser_control_types::{
    UiBrowserHandoffStatusRequest, UiBrowserReleaseRequest, UiBrowserRequestRequest, UiBrowserRetakeRequest,
    UiBrowserTakeControlRequest, UiBrowserZoomRequest, UiBrowserLocateRequest,
};
use std::collections::HashMap;

pub use crate::place_args::{PanePlaceRequest, PlaceArgs};

fn is_zero(n: &usize) -> bool {
    *n == 0
}

// ── MPS publish ───────────────────────────────────────────────────────────────

/// `POST /agentmux/wps/publish` — shared client/server envelope.
///
/// Sent by `agentmux-bashwrap` and received by `agentmux-srv`.
/// Mirrors `MuxEvent` but omits the server-populated `sender` field.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WpsPublishRequest {
    pub event: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub scopes: Vec<String>,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub persist: usize,
    pub data: serde_json::Value,
}

// ── Shell ─────────────────────────────────────────────────────────────────────

/// `POST /api/v1/shell/create`
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ShellCreateRequest {
    pub agent_block_id: String,
    pub cmd: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub env: Option<HashMap<String, String>>,
    /// If true, pipe the child's stdin so ShellInput() can write to it.
    /// Default false (stdin is /dev/null) — avoids blocking programs that
    /// read stdin to EOF (e.g. `cat` with no args).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub capture_stdin: Option<bool>,
    /// Where the command runs: `local` (the default) or `wsl://<distro>`. An
    /// SSH destination is refused until SSH terminals ship
    /// (SPEC_REMOTE_TERMINALS_AND_DURABLE_SESSIONS_2026_10_02.md §8).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub connection: Option<String>,
    /// The calling agent's signed identity (`UiAutomationAuth`, its own jekt
    /// key). Required for an SSH `connection`: srv derives the agent's pane
    /// from it and refuses a request naming another pane, so no agent can
    /// borrow another's SSH consent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auth: Option<UiAutomationAuth>,
    /// Vault entries to put in the command's environment: `{ENV_NAME: entry id}`
    /// (`id.part` for a part other than the kind's main one). srv asks the person
    /// first and scrubs the values from the output; the agent never holds one.
    /// Needs `auth`, and a local `connection`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub secrets: Option<HashMap<String, String>>,
    /// One Vault entry whose value is written to the command's stdin, followed by a
    /// newline, after which stdin is closed (`docker login --password-stdin`). Not with
    /// `capture_stdin`. Needs `auth`, and a local `connection`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stdin_secret: Option<String>,
    /// Vault entries written to files only the user can read, removed when the command
    /// ends: `{ENV_NAME: entry id}`, with the file's path in `ENV_NAME`. Needs `auth`,
    /// and a local `connection`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub secret_files: Option<HashMap<String, String>>,
    /// Values the command prints that go straight into the Vault: srv holds the
    /// output until the command ends, stores each match, and publishes the output
    /// with the values taken out (`[vault:<id>]`). If a rule matches nothing, the
    /// output is withheld whole. Needs `auth`; works over any `connection`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub capture: Option<Vec<CaptureRule>>,
    /// Why the command takes, or stores a value in, the Vault: one line of 8 to 300 characters, required with
    /// `secrets`, `stdin_secret`, `secret_files` or `capture`. The person sees it in the approval ("<agent> says"),
    /// and it is kept in the entry's history. It is the agent's own claim and decides nothing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// One value `Terminal` `run` takes out of a command's output into the Vault
/// (SPEC_VAULT_GENERATE_CAPTURE_AND_BROWSER_SIGNINS_2026_10_28.md §4.2).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct CaptureRule {
    /// The entry it goes into.
    #[serde(rename = "as")]
    pub into: CaptureInto,
    /// Where in the output it is.
    pub from: CaptureFrom,
}

/// A new entry (`kind` and `label`), or an existing one by `id`, whose value is
/// then replaced and the old one kept 7 days. `part` defaults to the kind's main
/// value.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct CaptureInto {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub part: Option<String>,
}

/// Where a captured value is in the command's standard output.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum CaptureFrom {
    /// `"all"`: the whole output, trimmed.
    Stdout(String),
    /// A field of JSON output: `$.AccessKey.SecretAccessKey`, `$.items[0].token`.
    Json(String),
    /// A pattern with one capture group; its first match.
    Regex(String),
    /// One line, counted from 1, trimmed.
    Line(u32),
    /// A new card, made whole from several values of one output: `number`, `exp` (one text, "03/30" or
    /// "2030-03"), `exp_month`, `exp_year`, `cvc`, `name`, `zip`, each as one of the forms above (not a `parts`
    /// again). `number` is required. Only for `as` with `kind: "card"` and no `id`.
    Parts(std::collections::BTreeMap<String, CaptureFrom>),
}

/// Response from `POST /api/v1/shell/create`
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ShellCreateResponse {
    pub shell_id: String,
    /// The Vault entries it was given because nobody answered the person's
    /// prompt in 30 s, so it went ahead: the agent is told so.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approval: Option<String>,
}

/// `POST /api/v1/shell/stop`
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ShellStopRequest {
    pub shell_id: String,
}

/// Response from `POST /api/v1/shell/stop`
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ShellStopResponse {
    pub stopped: bool,
}

/// `POST /api/v1/shell/input` — write text to a running shell's stdin.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ShellInputRequest {
    pub shell_id: String,
    /// Text to write. A newline is appended automatically so single answers
    /// like "y" work without the caller knowing the line discipline.
    pub text: String,
}

/// Response from `POST /api/v1/shell/input`
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ShellInputResponse {
    /// false if the shell is not running, has no captured stdin, or the write failed.
    pub written: bool,
    /// Why the write did not happen (None when `written` is true). Lets callers
    /// distinguish "shell exited" from "shell is running but was created without
    /// capture_stdin=true", which are otherwise indistinguishable from `written`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<ShellInputFailure>,
}

/// Reason a `ShellInput` write did not happen.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ShellInputFailure {
    /// The shell id is unknown or the process has already exited.
    NotRunning,
    /// The shell is running but was created without `capture_stdin=true`, so its
    /// stdin is `/dev/null` — recreate it with capture_stdin to send input.
    StdinNotCaptured,
    /// The stdin relay is gone / the write channel is closed (process closed stdin).
    WriteFailed,
}

/// `POST /api/v1/shell/status` — query whether a shell is still running.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ShellStatusRequest {
    pub shell_id: String,
}

/// Response from `POST /api/v1/shell/status`
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ShellStatusResponse {
    pub running: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<i32>,
    pub line_count: u64,
}

/// `POST /api/v1/shell/output` - the cleaned output of a job that was given Vault
/// secrets (`ShellCreateRequest.secrets`). Only such a job keeps its output, and
/// only the agent whose pane started it may read it: the request carries the
/// agent's signed identity, and srv derives the pane from that, never from a
/// field the caller fills in (every agent holds the instance auth key).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ShellOutputRequest {
    pub shell_id: String,
    pub auth: UiAutomationAuth,
}

/// Response from `POST /api/v1/shell/output`
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ShellOutputResponse {
    pub running: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<i32>,
    /// The last lines the job wrote, with every Vault value taken out.
    pub output: String,
    /// Older lines were left out, or a line was cut short.
    pub truncated: bool,
    /// The entries `capture` stored, in the order of its rules, once the job ended.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub captured: Vec<String>,
    /// Why `capture` failed, and so why the output is withheld.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub withheld: Option<String>,
}

// ── PTY Shell ─────────────────────────────────────────────────────────────────
//
// A REAL PTY-backed shell (not the piped subprocess `Shell` above) — for
// driving genuinely interactive programs that check for a real terminal
// (Sharprompt-style wizards, `sudo`, `ssh`, REPLs). Reuses the same backend
// `blockcontroller::shell` already uses for the `term` widget and
// `AgentShellSubblock.tsx`; this is a new agent-facing entry point onto
// existing PTY plumbing, not a new implementation. See
// docs/specs/SPEC_AGENT_INTERACTIVE_PTY_SHELL_API_2026_09_10.md.
//
// Deliberately NOT UI-driven: every one of these is a plain backend RPC
// (agent -> agentmux-mcp -> agentmux-srv), with no dependency on any window
// being open, focused, or even rendering the shell's `term` sub-block — the
// same posture the existing `Shell`/`ShellInput` family already has.
//
// `create` attaches to (creating if needed) the SAME shell a human's
// composer-drawer session uses, not an independent, invisible one —
// whichever side gets there first, the other joins. While the agent is
// actively writing (`input`/`resize`), the human's own keyboard input to
// that shell is locked out, for a short, self-expiring window
// (`AGENT_LOCK_WINDOW_MS`) rather than an explicit lock/unlock the agent
// could fail to release — "bound to the shell only when necessary," per
// the repo owner's own framing of the requirement.

/// `POST /api/v1/ptyshell/create`
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PtyShellCreateRequest {
    pub agent_block_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rows: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cols: Option<u16>,
    /// Where the shell runs: `local` (the default) or `wsl://<distro>`. An
    /// SSH destination is refused until SSH terminals ship
    /// (SPEC_REMOTE_TERMINALS_AND_DURABLE_SESSIONS_2026_10_02.md §8).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub connection: Option<String>,
    /// The calling agent's signed identity (`UiAutomationAuth`, its own jekt
    /// key). Required for an SSH `connection`: srv derives the agent's pane
    /// from it and refuses a request naming another pane, so no agent can
    /// borrow another's SSH consent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auth: Option<UiAutomationAuth>,
}

/// Response from `POST /api/v1/ptyshell/create`. `shell_id` is the new
/// sub-block's id — the same value every other `PtyShell*` call takes.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PtyShellCreateResponse {
    pub shell_id: String,
}

/// `POST /api/v1/ptyshell/input` — write raw text to the PTY, as if typed.
///
/// `agent_block_id` is filled in by `agentmux-mcp` from its own trusted
/// env (`AGENTMUX_AGENT_BUS_ID`/`AGENTMUX_BLOCKID`), never a model-facing
/// tool parameter — same non-forgeable guarantee `agent_slug()` documents.
/// It's what lets the backend verify `shell_id` is actually a sub-block of
/// THIS caller's own pane before acting on it (see
/// `is_owned_by_agent` in `agentmux-srv`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PtyShellInputRequest {
    pub shell_id: String,
    pub agent_block_id: String,
    pub text: String,
}

/// Response from `POST /api/v1/ptyshell/input`
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PtyShellInputResponse {
    pub written: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// `POST /api/v1/ptyshell/resize` — resize the PTY. Some TUIs render
/// differently or wrap badly at the fallback geometry (25x200).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PtyShellResizeRequest {
    pub shell_id: String,
    pub agent_block_id: String,
    pub rows: u16,
    pub cols: u16,
}

/// Response from `POST /api/v1/ptyshell/resize`
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PtyShellResizeResponse {
    pub resized: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// `POST /api/v1/ptyshell/read` — read back the shell's raw output tail.
///
/// This is a raw byte/line log, not a rendered-screen snapshot — a
/// full-screen TUI that redraws in place (cursor movement, `\r`-only
/// updates) will not read back the way it visually renders. Sufficient for
/// line-oriented wizards (the common case); see the spec's §5 for the
/// rendered-snapshot follow-up this deliberately does not attempt yet.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PtyShellReadRequest {
    pub shell_id: String,
    pub agent_block_id: String,
    /// Number of trailing lines to return. Defaults to 200.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tail_lines: Option<u32>,
    /// Only output from this byte offset on (a previous response's `end`), so
    /// a caller reads just what is new. Absent: from the start of the log.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub since: Option<u64>,
}

/// Response from `POST /api/v1/ptyshell/read`
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PtyShellReadResponse {
    pub content: String,
    /// True if the shell's output has more lines than `tail_lines` returned.
    pub truncated: bool,
    /// The log's length in bytes when read: pass it back as `since`.
    #[serde(default)]
    pub end: u64,
}

/// `POST /api/v1/ptyshell/status` — query whether the shell is still running.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PtyShellStatusRequest {
    pub shell_id: String,
    pub agent_block_id: String,
}

/// Response from `POST /api/v1/ptyshell/status`
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PtyShellStatusResponse {
    /// False both for "still initializing" and "exited" — callers that need
    /// to distinguish those should check `exit_code` (`None` for the former).
    pub running: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<i32>,
}

/// `POST /api/v1/ptyshell/stop` — release the agent's lock on the shell
/// *now*, without waiting for `AGENT_LOCK_WINDOW_MS` to lapse.
///
/// Does **not** kill the process or delete the block. The shell this API
/// drives is, by default, the same one a human's composer-drawer session
/// uses (see `META_KEY_SHELL_SUBBLOCK_ID`) — it's a shared, pane-scoped
/// resource with the pane's own lifetime ("only killed when the pane
/// closes," `AgentShellSubblock.tsx`'s own doc comment), not a private,
/// disposable one this tool owns outright. An earlier version of this API
/// (PR #3177) did delete on stop, which was correct for that version's
/// model (an agent's own throwaway shell) but would destroy a human's live
/// terminal session under this one.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PtyShellStopRequest {
    pub shell_id: String,
    pub agent_block_id: String,
}

/// Response from `POST /api/v1/ptyshell/stop`
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PtyShellStopResponse {
    /// False if the id was unrecognized, wasn't owned by the caller, or
    /// simply had no active lock to release.
    pub released: bool,
}

// ── Inject (Message + Schedule) ───────────────────────────────────────────────

/// `POST /agentmux/reactive/inject` — deliver a message to an agent.
///
/// Used by the `Message` and `Schedule` MCP tools.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct InjectRequest {
    pub target_agent: String,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_agent: Option<String>,
    /// Message id this jekt was signed under — required for `jekt_sig` to be
    /// verifiable (the signed material binds msgid, sender, target, and
    /// timestamp together). `None` when unsigned (e.g. `AGENTMUX_JEKT_KEY`
    /// wasn't available — legacy/unverified, same as omitting `jekt_sig`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request_id: Option<String>,
    /// Unix seconds this jekt was signed at — part of the signed material,
    /// not just a display timestamp. See `agentmux_common::jekt_sign`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ts_secs: Option<i64>,
    /// Base64 HMAC-SHA256 over (msgid, source_agent, target_agent, ts_secs,
    /// message), signed with the sender's own `AGENTMUX_JEKT_KEY`. Absent
    /// when the sending agent has no key yet (first-ever send before one is
    /// provisioned) — srv treats an absent/invalid signature as unverified,
    /// not as an error, and downgrades trust accordingly rather than
    /// rejecting the message outright.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub jekt_sig: Option<String>,
    /// Base64 Ed25519 signature over the same signed material as `jekt_sig`,
    /// produced with the sender's own `AGENTMUX_LAN_KEY`
    /// (SPEC_JEKT_LAN_TIER_SIGNING_2026_08_15.md §2.3). Sent unconditionally
    /// alongside `jekt_sig` regardless of the message's actual destination
    /// — this process can't know in advance whether delivery will end up
    /// LAN, host, or WAN (that's a server-side routing decision); srv only
    /// ever consults this field when it has independently determined
    /// `delivery_tier == "lan"`, so it's simply ignored otherwise. Absent
    /// under the same "no key yet" conditions as `jekt_sig`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lan_sig: Option<String>,
    /// The sending instance's channel id (`AGENTMUX_CHANNEL`, injected into
    /// the MCP env at spawn alongside the keys). Bound into `channel_sig`'s
    /// signed material (SPEC_JEKT_CROSS_CHANNEL_TRUST_2026_09_02.md §D5) so
    /// a signature minted in one channel can't be replayed as the same agent
    /// speaking from another. Absent whenever `channel_sig` is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_channel: Option<String>,
    /// Base64 Ed25519 signature for the same-machine, different-instance
    /// (cross-channel) tier, produced with the sender's own `AGENTMUX_LAN_KEY`
    /// over a domain-separated payload that also binds `source_channel`
    /// (`agentmux_common::jekt_sign::sign_channel_jekt`). Sent unconditionally
    /// for the same reason `lan_sig` is: srv only consults it once it has
    /// itself labelled the delivery `channel`. Absent under the same "no key
    /// yet" conditions as `lan_sig`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub channel_sig: Option<String>,
    /// Identity M4d-6 (`SPEC_AGENT_IDENTITY_CARRIED_NOT_DERIVED_2026_09_23.md`
    /// §6.5.10): the sending agent's UID, as its MCP fetched it with its
    /// UID-keyed key (M4d-3). Bound into `channel_sig_v2`; a forwarding srv
    /// never sets or changes it. Absent when the sender has no UID key.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_uid: Option<String>,
    /// Base64 Ed25519 signature, made only with the sender's UID-keyed LAN
    /// key, over the cross-channel material plus `source_uid`
    /// (`agentmux_common::jekt_sign::sign_channel_jekt_v2`). Verified by UID
    /// against the `uid_public_key` an instance published for it (M4d-5), so
    /// it proves *which* agent sent the jekt, not just which name. The v1
    /// `channel_sig` is still sent beside it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub channel_sig_v2: Option<String>,
    /// Identity M4d-6: base64 Ed25519 signature, made only with the sender's
    /// UID-keyed LAN key, over the LAN material plus `source_uid`
    /// (`agentmux_common::jekt_sign::sign_lan_jekt_v2`). A receiver checks it
    /// only after the v1 `lan_sig` verified, and records the UID as claimed by
    /// that LAN path, never as verified attribution.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lan_sig_v2: Option<String>,
    // No WAN signature: srv signs a WAN jekt itself, at the origin, for the
    // agent its token names (docs/specs/SPEC_WAN_JEKT_SIGNED_BY_SRV_2026_10_14.md).
    /// Files sent with this jekt, already in the sender's attachment store.
    /// `request_id` ends in their manifest digest, which binds them to every
    /// signature (`agentmux_common::jekt_files`). Absent on a text-only jekt.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub files: Option<Vec<crate::jekt_files::JektFile>>,
    /// `urgent` when the sender wants it delivered now even to a session that
    /// has been idle (`Message` `urgent: true`); absent otherwise. Not part of
    /// any signature: it only skips a wait.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub priority: Option<String>,
    /// `none` when the sender asks for no reply (`Message` `reply: "none"`): the receiver's
    /// marker says `REPLY=none`, and srv refuses a reply to it. Not part of any signature.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reply: Option<String>,
    /// The MSGID of the message this one answers (`Message` `in_reply_to`), so srv can refuse
    /// an answer to a message that asked for none. Not part of any signature.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub in_reply_to: Option<String>,
    /// What the sender asked of the message beyond its words (`Message` `kind`, `reply_within`, `expires_in`, `task`,
    /// `thread`); absent when it asked for none. Boxed so a request that carries none stays small.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub terms: Option<Box<MessageTerms>>,
}

/// What a sending agent asked of a message beyond its words (Jekt v2 draft, section 7.5): the sender's srv fills what is left
/// out and refuses what the draft does not allow (`jekt_v2::settle`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MessageTerms {
    /// `work`, `question`, `info`, `status` or `result`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    /// Seconds from sending by which a reply is wanted; only with `reply: "required"`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reply_within: Option<u64>,
    /// Seconds from sending after which the message must not be delivered; at most seven days.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_in: Option<u64>,
    /// The task the message is about.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task: Option<String>,
    /// The thread the message belongs to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thread: Option<String>,
}

// ── Pane ──────────────────────────────────────────────────────────────────────

/// `POST /api/v1/pane/open` — open a new pane.
///
/// Structurally equivalent to `rpc_types::CommandPaneOpenData` (same wire
/// fields) so the two are interchangeable on the wire; srv deserializes into
/// `CommandPaneOpenData`, mcp serializes from this type.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PaneOpenRequest {
    pub view: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tab_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub split_direction: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub split_reference_block_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub focus: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tree_expanded: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub floating: Option<bool>,
    /// `Some(true)`, `view: "editor"` only: explicit opt-in to reuse an
    /// already-open Editor pane in the caller's own tab (identified via
    /// `split_reference_block_id`) instead of always creating a new one.
    /// Set only by the `OpenEditor` MCP tool — NOT inferred from other
    /// fields, since other legitimate `pane.open` callers also set
    /// `split_reference_block_id` for split placement without wanting
    /// reuse (`EditorViewModel.openToTheSide`/`openInTerminal`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reuse_editor_pane: Option<bool>,
    /// `view: "editor"` only: the Editor pane (block_id) to put `file` in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_block_id: Option<String>,
    /// `view: "editor"` only: an image or video tab follows newer matching
    /// files in its folder. Set by the `OpenMedia` alias (`Pane` open, view `media`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub follow_folder: Option<bool>,
    /// `view: "editor"` only: the viewer to open `file` in (`text`, `image`, `media`, `pdf`, `hex`, `info`), and where
    /// in it: a text `line` (1-based), a hex byte `offset`, a PDF `page` (1-based).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub viewer: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offset: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page: Option<u32>,
    /// `view: "files"` only: names (or full paths) inside `file` to select
    /// once the Files pane has listed it. Set by the `OpenFiles` MCP tool.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub select: Option<Vec<String>>,
    /// The connection the pane works on (an SSH host, `wsl://<distro>`);
    /// absent for this computer. An SSH host needs `auth`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub connection: Option<String>,
    /// The calling agent's signed identity, for an SSH `connection`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auth: Option<UiAutomationAuth>,
    /// With `floating`: the window's size and place.
    #[serde(flatten)]
    pub place: PlaceArgs,
}

/// Response from `POST /api/v1/pane/open`
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PaneOpenResponse {
    pub block_id: String,
    /// A floating open: where its window went (`x`, `y`, `width`, `height`, `spot`, `clamped`, `display_scale`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub placed: Option<serde_json::Value>,
    /// A floating open whose window had not answered yet: the pane is made and takes its place when its window opens.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub queued: bool,
    /// Something the agent should know about the pane (a container agent's file is a snapshot).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

/// `POST /api/v1/pane/title` — set a pane's display title.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PaneTitleRequest {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub block_id: Option<String>,
    pub title: String,
}

// ── Tab ───────────────────────────────────────────────────────────────────────

/// `POST /api/v1/tab/activate` — switch the active tab.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TabActivateRequest {
    pub tab_id: String,
}

/// `POST /api/v1/tab/new` — create a new tab in a workspace.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TabNewRequest {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub block_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

/// `POST /api/v1/tab/name` — rename a tab.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TabNameRequest {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub block_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tab_id: Option<String>,
    pub name: String,
}

// ── Window ────────────────────────────────────────────────────────────────────

/// `POST /api/v1/window/focus` — bring a window to the foreground.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WindowFocusRequest {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub block_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window_id: Option<String>,
}

/// `POST /api/v1/window/name` — set a window's display name.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WindowNameRequest {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub block_id: Option<String>,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window_id: Option<String>,
}

// ── Workspace ─────────────────────────────────────────────────────────────────

/// `POST /api/v1/workspace/name` — rename a workspace.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorkspaceNameRequest {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub block_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace_id: Option<String>,
    pub name: String,
}

// ── UI automation ───────────────────────────────────────────────────────────
//
// `block_id` is NOT a field on any of these requests, on purpose (2026-08-19,
// reagent + Codex review, PR #2662 — a client-supplied `block_id` here was a
// real cross-agent content-disclosure vulnerability: /api/v1/ui/* shares the
// same instance-wide X-AuthKey every App-API route trusts, and any agent can
// read that key from its own environment, so a bare `block_id` field could
// never be trusted from the request body no matter which layer stamped it).
//
// Instead, every request here carries `UiAutomationAuth`: the calling
// agent's own slug, a timestamp, and an HMAC-SHA256 signature over them
// using that agent's own `AGENTMUX_JEKT_KEY` (the SAME per-agent signing key
// already used for jekt sender authentication — reused rather than inventing
// a parallel credential system; see `agentmux_common::jekt_sign`). srv
// verifies the signature against the claimed agent_id's key on file
// (`Store::agent_jekt_key_load`) and, ONLY once that succeeds, looks up that
// agent's actual current block_id server-side (`ReactiveHandler::get_agent`)
// — the block_id a UI-automation call actually operates on is never taken
// from the client at all, so there is nothing left to spoof. See
// `crates/srv/src/server/ui_handlers.rs::verified_block_id` and
// docs/specs/SPEC_AGENT_UI_AUTOMATION_CLICK_SCREENSHOT_2026_08_18.md.

/// Identity proof shared by every `/api/v1/ui/*` request. `sig` is
/// `jekt_sign::sign_jekt(key, "ui-automation-identity", agent_id,
/// "__srv__", ts_secs, "")` — the fixed msgid/target_agent/message values
/// exist purely for domain separation from real jekt message signatures
/// (no genuine jekt uses this literal msgid, and "__srv__" is not a
/// spawnable agent name), not because those fields carry meaning here.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UiAutomationAuth {
    pub agent_id: String,
    pub ts_secs: i64,
    pub sig: String,
}

/// `POST /api/v1/ui/click`
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UiClickRequest {
    #[serde(flatten)]
    pub auth: UiAutomationAuth,
    /// Target a browser pane this agent opened with `OpenBrowser`
    /// (SPEC_AGENT_DRIVEN_BROWSER_PANES_2026_10_07.md §3). srv checks it
    /// against its owner map; absent = the caller's own pane, as before.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pane: Option<String>,
    pub selector: String,
}

/// `POST /api/v1/ui/query`
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UiQueryRequest {
    #[serde(flatten)]
    pub auth: UiAutomationAuth,
    /// Target a browser pane this agent opened with `OpenBrowser`
    /// (SPEC_AGENT_DRIVEN_BROWSER_PANES_2026_10_07.md §3). srv checks it
    /// against its owner map; absent = the caller's own pane, as before.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pane: Option<String>,
    pub selector: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<u32>,
}

// ── Shortcuts (ListShortcuts/RunCommand/PressKeys) ────────────────────────
// docs/specs/PLAN_SHORTCUTS_VERIFIED_AND_APP_API_2026_10_10.md §4. They act
// in the window that holds the caller's own pane (owner decision §8.1), so
// there is no `pane` field; `target` is a pane in that window's active tab.

/// `POST /api/v1/ui/shortcuts/list`
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UiShortcutsListRequest {
    #[serde(flatten)]
    pub auth: UiAutomationAuth,
}

/// `POST /api/v1/ui/shortcuts/run`
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UiRunCommandRequest {
    #[serde(flatten)]
    pub auth: UiAutomationAuth,
    /// A command id from `ListShortcuts` (`split:right`, `files:refresh`).
    pub command: String,
    /// Your own pane, or a browser pane you opened, to focus first; absent = your own pane.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
}

/// `POST /api/v1/ui/shortcuts/press`
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UiPressKeysRequest {
    #[serde(flatten)]
    pub auth: UiAutomationAuth,
    /// A key from `ListShortcuts`' `raw` list, in the table's syntax
    /// (`ctrl+shift+d`; a chord is two keys separated by a space).
    pub keys: String,
    /// Your own pane, or a browser pane you opened, to focus first; absent = your own pane.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
}

/// `POST /api/v1/ui/shortcuts/set` — gives one command exactly these keys (docs/specs/SPEC_KEYBOARD_SHORTCUTS_SETTINGS_2026_11_06.md §10).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UiSetShortcutRequest {
    #[serde(flatten)]
    pub auth: UiAutomationAuth,
    /// A command id from `ListShortcuts`.
    pub command: String,
    /// The keys the command ends with, in the table's syntax (`ctrl+shift+d`; a chord is two keys separated by a
    /// space). Empty unbinds the command.
    #[serde(default)]
    pub bindings: Vec<String>,
    /// Where they work (`!textInputFocus`, `viewType == editor`); absent = where the command works today.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub when: Option<String>,
}

/// `POST /api/v1/ui/shortcuts/reset` — puts one command, or every command, back on its defaults.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UiResetShortcutsRequest {
    #[serde(flatten)]
    pub auth: UiAutomationAuth,
    /// A command id from `ListShortcuts`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    /// Every command, instead of one.
    #[serde(default)]
    pub all: bool,
}

// ── Browser-pane deep control (Navigate/Back/Forward/Reload/Eval/
//    DispatchKey/FocusElement/FocusInfo) ─────────────────────────────────
//
// Same `UiAutomationAuth`-derived own-pane scoping as the UI-automation
// section above (block_id is never a client field, always server-derived
// via `verified_block_id`). Additionally, `Navigate`/`Back`/`Forward`/
// `Reload`/`Eval` only succeed when the caller's own pane resolves to a
// DEDICATED browser-pane CDP target (not a DOM node inside a page shared
// with other panes / the app's own chrome) — enforced host-side by
// `crates/cef/src/browser_api/routes.rs::reject_if_shared_target`.
// See docs/specs/SPEC_AGENT_BROWSER_PANE_DEEP_CONTROL_2026_09_20.md.

/// `POST /api/v1/ui/browser/navigate`
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UiBrowserNavigateRequest {
    #[serde(flatten)]
    pub auth: UiAutomationAuth,
    /// Target a browser pane this agent opened with `OpenBrowser`
    /// (SPEC_AGENT_DRIVEN_BROWSER_PANES_2026_10_07.md §3). srv checks it
    /// against its owner map; absent = the caller's own pane, as before.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pane: Option<String>,
    pub url: String,
}

/// `POST /api/v1/ui/browser/back`, `/forward`, `/reload` — all three only
/// need the target block id; `ignore_cache` is meaningful for `/reload`
/// only (ignored by back/forward, mirrors `browser_api::types::HistoryReq`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UiBrowserHistoryRequest {
    #[serde(flatten)]
    pub auth: UiAutomationAuth,
    /// Target a browser pane this agent opened with `OpenBrowser`
    /// (SPEC_AGENT_DRIVEN_BROWSER_PANES_2026_10_07.md §3). srv checks it
    /// against its owner map; absent = the caller's own pane, as before.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pane: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ignore_cache: Option<bool>,
}

/// `POST /api/v1/ui/browser/eval`
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UiBrowserEvalRequest {
    #[serde(flatten)]
    pub auth: UiAutomationAuth,
    /// Target a browser pane this agent opened with `OpenBrowser`
    /// (SPEC_AGENT_DRIVEN_BROWSER_PANES_2026_10_07.md §3). srv checks it
    /// against its owner map; absent = the caller's own pane, as before.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pane: Option<String>,
    pub script: String,
    /// If true and the script returns a Promise, wait for it to resolve
    /// before returning.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub await_promise: Option<bool>,
}

/// `POST /api/v1/ui/browser/dispatch_key`
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UiBrowserDispatchKeyRequest {
    #[serde(flatten)]
    pub auth: UiAutomationAuth,
    /// Target a browser pane this agent opened with `OpenBrowser`
    /// (SPEC_AGENT_DRIVEN_BROWSER_PANES_2026_10_07.md §3). srv checks it
    /// against its owner map; absent = the caller's own pane, as before.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pane: Option<String>,
    /// Optional CSS selector: focus this element before dispatching.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selector: Option<String>,
    /// Exactly one of `text`/`key` must be set. Sent via `Input.insertText`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    /// Named key (`Enter`, `Tab`, `Escape`, `Backspace`, arrow keys,
    /// `Space`) sent as a `keyDown`+`keyUp` pair.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
}

/// `POST /api/v1/ui/browser/focus_element`
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UiBrowserFocusElementRequest {
    #[serde(flatten)]
    pub auth: UiAutomationAuth,
    /// Target a browser pane this agent opened with `OpenBrowser`
    /// (SPEC_AGENT_DRIVEN_BROWSER_PANES_2026_10_07.md §3). srv checks it
    /// against its owner map; absent = the caller's own pane, as before.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pane: Option<String>,
    pub selector: String,
}

/// `POST /api/v1/ui/browser/focus_info`
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UiBrowserFocusInfoRequest {
    #[serde(flatten)]
    pub auth: UiAutomationAuth,
    /// Target a browser pane this agent opened with `OpenBrowser`
    /// (SPEC_AGENT_DRIVEN_BROWSER_PANES_2026_10_07.md §3). srv checks it
    /// against its owner map; absent = the caller's own pane, as before.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pane: Option<String>,
}

/// `POST /api/v1/ui/browser/snapshot` — backs `BrowserSnapshot`
/// (SPEC_AGENT_DRIVEN_BROWSER_PANES_2026_10_07.md §4.1).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UiBrowserSnapshotRequest {
    #[serde(flatten)]
    pub auth: UiAutomationAuth,
    /// Target a browser pane this agent opened with `OpenBrowser`; absent =
    /// the caller's own pane.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pane: Option<String>,
    /// A reference from the previous snapshot: narrow to that element.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scope: Option<String>,
    /// Or narrow to the first element with this role and name, as `find`
    /// would list it, so a page's first read can be narrow. Not with `scope`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scope_match: Option<UiBrowserElementMatch>,
    /// Characters of one text, name or value a line shows: 160 by default, up to 8000, to read a
    /// long text (an email) in full.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_text: Option<u32>,
    /// List text the page hides with CSS (opacity 0, zero size, off the page) too.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub include_hidden: bool,
}

/// Elements by role and accessible name: `find`'s query, and a `scope`
/// given by name. `role` is the role a snapshot line shows, in any case;
/// `name` a part of the accessible name in any case, or with `exact` the
/// whole name as written.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct UiBrowserElementMatch {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role: Option<String>,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub exact: bool,
}

/// `POST /api/v1/ui/browser/find` — backs Browser's `find`: only the lines
/// of the elements matching, each with a reference `click` and the rest take.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UiBrowserFindRequest {
    #[serde(flatten)]
    pub auth: UiAutomationAuth,
    /// Target a browser pane this agent opened with `OpenBrowser`; absent =
    /// the caller's own pane.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pane: Option<String>,
    #[serde(flatten)]
    pub query: UiBrowserElementMatch,
}

/// `POST /api/v1/ui/browser/act` — backs `BrowserClick`, `BrowserFill`,
/// `BrowserSelect` and `BrowserCheck` (spec §4.2).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UiBrowserActRequest {
    #[serde(flatten)]
    pub auth: UiAutomationAuth,
    /// Target a browser pane this agent opened with `OpenBrowser`; absent =
    /// the caller's own pane.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pane: Option<String>,
    /// A reference from the latest snapshot, e.g. `e12`.
    #[serde(rename = "ref")]
    pub ref_: String,
    /// `click`, `fill`, `select` or `check`.
    pub action: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub option: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checked: Option<bool>,
    /// A click or a drag in a canvas (`ref` is the canvas): where, in the canvas's own pixels.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub point: Option<crate::browser_control_types::ActPoint>,
}

/// `POST /api/v1/ui/browser/set_files` — backs `BrowserSetFiles`
/// (SPEC_AGENT_DRIVEN_BROWSER_PANES_2026_10_07.md §5.3). srv allows only
/// files inside the calling agent's own workspace.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UiBrowserSetFilesRequest {
    #[serde(flatten)]
    pub auth: UiAutomationAuth,
    /// Target a browser pane this agent opened with `OpenBrowser`; absent =
    /// the caller's own pane.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pane: Option<String>,
    /// The file input's reference from the latest snapshot. Empty with `chooser`.
    #[serde(rename = "ref", default)]
    pub ref_: String,
    /// Absolute, or relative to the agent's workspace.
    pub paths: Vec<String>,
    /// Fill the file chooser the page last opened, instead of the input `ref` names (the uploads
    /// power; SPEC_BROWSER_WEB_TERMINAL_TYPING_2026_10_23.md §6).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub chooser: bool,
}

/// `POST /api/v1/ui/browser/wait_for` — backs `BrowserWaitFor`.
/// At most one of `text`, `url_contains`, `gone`, `state`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UiBrowserWaitForRequest {
    #[serde(flatten)]
    pub auth: UiAutomationAuth,
    /// Target a browser pane this agent opened with `OpenBrowser`; absent =
    /// the caller's own pane.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pane: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url_contains: Option<String>,
    /// A reference whose element should leave the page.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gone: Option<String>,
    /// `load` or `idle`: the page has settled. With no condition at all, `idle`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout_ms: Option<u64>,
}

/// `POST /api/v1/ui/browser/handoff` — backs `BrowserHandoff`
/// (SPEC_AGENT_DRIVEN_BROWSER_PANES_2026_10_07.md §5.2): show the user a
/// banner in the pane and wait for Done or Cancel.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UiBrowserHandoffRequest {
    #[serde(flatten)]
    pub auth: UiAutomationAuth,
    /// Target a browser pane this agent opened with `OpenBrowser`; absent =
    /// the caller's own pane.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pane: Option<String>,
    /// What the user is asked to do, e.g. "Sign in to your Microsoft account".
    pub reason: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout_minutes: Option<u64>,
    /// `true`: float the pane first, so the step is in a window in front of the person. The page is made again
    /// in the new window, so it reloads at its address; the agent asks for it before it fills anything in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub floating: Option<bool>,
}

/// `POST /api/v1/ui/browser/request_bypass` — backs Browser's `request_bypass`
/// (SPEC_BROWSER_PANE_BYPASS_2026_10_16.md §6): ask the user, in the pane, to
/// let the agent act without asking first, and wait for their answer.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UiBrowserRequestBypassRequest {
    #[serde(flatten)]
    pub auth: UiAutomationAuth,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pane: Option<String>,
    /// What the agent needs it for, e.g. "Delete 75 old drafts".
    pub reason: String,
    /// How long, in minutes: 15, 60 (default) or 240; other values round down.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub minutes: Option<u64>,
    /// What it needs besides committing clicks, which every grant has:
    /// `"terminal"` (run commands in a web terminal). None: just clicks.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub powers: Option<Vec<String>>,
}

/// `POST /api/v1/ui/browser/terminal` — backs Browser's `terminal` action
/// (SPEC_BROWSER_WEB_TERMINAL_TYPING_2026_10_23.md §4.2): type and run commands
/// in a web terminal on a site the person granted.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UiBrowserTerminalRequest {
    #[serde(flatten)]
    pub auth: UiAutomationAuth,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pane: Option<String>,
    /// Text to type. Each line break is a real Enter press.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    /// Press Enter after `text` (default true).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enter: Option<bool>,
    /// Named keys to press after the text: Enter, Tab, Ctrl+C and the rest.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub keys: Option<Vec<String>>,
    /// Wait until the terminal shows this text.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub until_text: Option<String>,
    /// How long to wait for output, in seconds (default 5, at most 60).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout_seconds: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// `POST /api/v1/ui/browser/end_bypass` — backs Browser's `end_bypass`: the
/// agent ends its own bypass when the job is done.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UiBrowserEndBypassRequest {
    #[serde(flatten)]
    pub auth: UiAutomationAuth,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pane: Option<String>,
}

/// `POST /api/v1/ui/browser/close` — backs Browser's `close`: the agent closes a browser pane it drives.
/// `pane` is required: with none, the request would name the caller's own pane.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UiBrowserCloseRequest {
    #[serde(flatten)]
    pub auth: UiAutomationAuth,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pane: Option<String>,
}

/// `POST /api/v1/ui/browser/actions` — backs Browser's `log`: what the agent
/// did in a browser pane it drives, as the pane's action log records it
/// (PLAN_BROWSER_DRIVER_FIXES_2026_10_17.md §5). Read-only, own panes only.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UiBrowserActionsRequest {
    #[serde(flatten)]
    pub auth: UiAutomationAuth,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pane: Option<String>,
}

/// `POST /api/v1/ui/browser/dialogs` — the page dialogs the caller's browser
/// panes showed since it last asked (SPEC_BROWSER_PANE_NATIVE_DIALOGS_2026_10_17.md §6.1).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UiBrowserDialogsRequest {
    #[serde(flatten)]
    pub auth: UiAutomationAuth,
}

/// `POST /api/v1/ui/browser/open` — backs `OpenBrowser`. Opens a browser
/// pane below the caller's own pane and records the caller as its owner
/// (SPEC_AGENT_DRIVEN_BROWSER_PANES_2026_10_07.md §3).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UiBrowserOpenRequest {
    #[serde(flatten)]
    pub auth: UiAutomationAuth,
    pub url: String,
    /// `right`, `left`, `up` or `down`, relative to the caller's pane. Left out, the pane opens below
    /// the caller's, taking half of its space.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub split: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// Keep the pane on these sites (`allowed_origins::parse` forms); a
    /// navigation elsewhere asks the person
    /// (SPEC_BROWSER_PANE_ALLOWED_ORIGINS_2026_10_09.md).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub allowed_origins: Option<Vec<String>>,
    /// Browse as `"incognito"` (a fresh jar of its own), `"personal"` (the user's own sign-ins; not for a container
    /// agent) or a named browser profile the user lets agents use; absent: the agent's own profile, made the first
    /// time (SPEC_AGENT_OWN_BROWSER_PROFILE_2026_11_04.md; SPEC_BROWSER_PANE_PROFILES_MENU_2026_10_09.md §5).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
    /// Open as a floating window instead of below the caller's pane.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub floating: Option<bool>,
    /// `false`: a background session, a window kept off every screen (SPEC_BACKGROUND_BROWSER_SESSIONS_2026_11_28.md).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub visible: Option<bool>,
    /// With `floating`: its size and place. A floating browser with none is 1040 x 760, flush right.
    #[serde(flatten)]
    pub place: PlaceArgs,
}

/// Response for `POST /api/v1/ui/browser/open`: the new pane's block id,
/// which the `Browser*` and `UI*` tools take as `pane`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UiBrowserOpenResponse {
    pub pane: String,
}

/// `POST /api/v1/agent/pane/close` — backs the `ClosePane` MCP tool.
/// See docs/specs/SPEC_AGENT_PANE_LIFECYCLE_CONTROL_2026_09_10.md.
///
/// `auth` is reused unchanged from `UiAutomationAuth` (the same signed
/// per-agent identity `verified_block_id` already checks for UI automation)
/// — it is what resolves the caller's OWN pane when `block_id` is omitted,
/// and what supplies a verified `source_agent` for the audit log when
/// `block_id` targets another agent's pane (§5.2 of that spec).
/// `QuitSelf` — an agent ends its own session on the user's direct
/// instruction (docs/specs/SPEC_AGENT_SELF_QUIT_2026_09_24.md §6). There is
/// no target field: the caller's own block, from `auth`, is the only one it
/// can name.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct QuitSelfRequest {
    #[serde(flatten)]
    pub auth: UiAutomationAuth,
    /// One line: why. Shown to the user and audited.
    pub reason: String,
    /// The user's own words telling the agent to quit, verbatim. Checked
    /// against the message that started the current turn (§6.3).
    pub user_instruction: String,
}

/// `POST /api/v1/agent/self/upgrade` — backs the `App` tool's `upgrade`
/// (docs/specs/SPEC_UPGRADE_FOR_USERS_AND_AGENTS_2026_10_15.md §5.1).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RequestUpgradeRequest {
    #[serde(flatten)]
    pub auth: UiAutomationAuth,
    /// One line: why. Shown to the user.
    pub reason: String,
    /// The user's own words in this turn asking for it, verbatim; empty when
    /// the user didn't ask. Checked like `QuitSelf`'s (`self_quit::gate`).
    #[serde(default)]
    pub user_instruction: String,
    /// The release the agent expects; refused unless it is the latest.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
}

/// A window as `Desktop` names it to srv: the id `apps` gave, the app's
/// executable (name or path), and the window's title.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DesktopWindowRef {
    pub id: u32,
    pub app: String,
    pub title: String,
}

/// `POST /api/v1/agent/desktop/policy` — backs `Desktop`'s `apps`
/// (docs/specs/SPEC_DESKTOP_DRIVING_2026_10_20.md §5.1): whether the tool is
/// on, and for each window whether it is blocked or already granted.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DesktopPolicyRequest {
    #[serde(flatten)]
    pub auth: UiAutomationAuth,
    pub windows: Vec<DesktopWindowRef>,
}

/// `POST /api/v1/agent/desktop/authorize` — asked before every `Desktop`
/// action but `apps` (§5.4); waits while the user is asked.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DesktopAuthorizeRequest {
    #[serde(flatten)]
    pub auth: UiAutomationAuth,
    /// `look`, `click`, `scroll`, `type`, `key` or `wait`.
    pub action: String,
    pub window: DesktopWindowRef,
    /// The id of a call that asks for several apps at once. Each app is still its own request; the
    /// requests of one call share one note when they have all ended. `action` `seal` with this id says
    /// the call has asked for every app.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<String>,
}

/// `POST /api/v1/agent/desktop/record` — what an authorized action did
/// (§5.10). Typed text is never sent, only its length in `details`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DesktopRecordRequest {
    #[serde(flatten)]
    pub auth: UiAutomationAuth,
    #[serde(default)]
    pub grant_id: Option<String>,
    pub action: String,
    pub window: DesktopWindowRef,
    /// The point, the key names, the text length, the screenshot's hash.
    #[serde(default)]
    pub details: serde_json::Value,
    /// `ok`, or `error: <why>`.
    pub result: String,
}

/// `POST /api/v1/agent/desktop/release` — the agent gives its grant back.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DesktopReleaseRequest {
    #[serde(flatten)]
    pub auth: UiAutomationAuth,
    pub window: DesktopWindowRef,
}

/// `POST /api/v1/agent/spawn` — backs the `Agents` tool's `spawn`
/// (docs/specs/SPEC_AGENT_WORKERS_2026_10_15.md §3.1): the calling agent, the
/// leader, opens a worker: a new agent built from its own definition (not a
/// fork: no history), in its team tab.
/// `POST /api/v1/agent/workers` — backs the `Agents` tool's `workers`
/// (docs/specs/SPEC_AGENT_WORKERS_2026_10_15.md §3.4): the calling agent's own
/// workers, by its signed identity.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgentWorkersRequest {
    #[serde(flatten)]
    pub auth: UiAutomationAuth,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ClosePaneRequest {
    #[serde(flatten)]
    pub auth: UiAutomationAuth,
    /// Target pane to close. Omitted = the caller's own pane (self-only,
    /// no ownership check needed — it's already the caller's). Present =
    /// fleet tier: close ANY pane by block_id, no ownership check on the
    /// TARGET either, by design (§5.1) — this is the capability that
    /// motivated the whole spec.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub block_id: Option<String>,
    /// Optional human-readable reason, threaded into the audit log entry
    /// when closing another agent's pane.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// `POST /api/v1/agent/dev_server/register` — backs the `RegisterDevServer`
/// MCP tool. See docs/specs/SPEC_NATIVE_CONTAINER_DEV_PROXY_2026_09_19.md.
///
/// `auth` is reused unchanged from `UiAutomationAuth`, same as
/// `ClosePaneRequest` above — the calling agent proves it IS `auth.agent_id`
/// via its own `AGENTMUX_JEKT_KEY` signature; there is no client-supplied
/// agent id to spoof. The backend address the routing table actually
/// stores is resolved server-side from THAT agent's own container (never a
/// client-supplied address) — this request only ever supplies the PORT the
/// caller's own dev server is listening on inside its own container.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RegisterDevServerRequest {
    #[serde(flatten)]
    pub auth: UiAutomationAuth,
    /// Project name — becomes part of the routing hostname,
    /// `<project>-<agent_id>.localhost`. Lowercased server-side before use;
    /// should be a short, hostname-safe slug.
    pub project: String,
    /// Port the dev server is listening on INSIDE the caller's own
    /// container (container-internal — never a host-published port).
    pub port: u16,
    /// The shell command that starts the server (e.g. `npm run dev`). With it AgentMux starts the
    /// server when it isn't listening yet and starts it again, and re-registers it, whenever the
    /// container is recreated; without it the registration lasts only as long as the container.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    /// The folder the command runs in: `/workspace/...` or relative to `/workspace` (default `/workspace`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dir: Option<String>,
}

/// Response for `POST /api/v1/agent/dev_server/register`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RegisterDevServerResponse {
    /// The full routable URL, e.g. `"http://pulse-korp.localhost:8090"` —
    /// what to actually browse to.
    pub url: String,
    /// The server was started for you and is not listening yet: the URL works once it does.
    #[serde(default)]
    pub starting: bool,
}

#[cfg(test)]
mod app_api_manifest_contract_tests {
    //! Rust half of the DRY contract check for the `shell.*` routes,
    //! described in docs/specs/SPEC_MUXSH_FULL_COLLECTION_2026_09_16.md
    //! §2.8 — same mechanism and rationale as
    //! `crates/srv-core/src/backend/rpc_types/block.rs`'s
    //! `app_api_manifest_contract_tests` module for `pane.open`. A Node-side
    //! test (`muxsh.contract.test.mjs`) makes the matching assertion against
    //! the same manifest.
    use super::*;
    use std::collections::HashSet;
    use std::path::Path;

    fn repo_root() -> std::path::PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .and_then(Path::parent)
            .expect("crates/<name> is two levels below the repo root")
            .to_path_buf()
    }

    fn load_manifest() -> serde_json::Value {
        let path = repo_root().join("docs/specs/app-api-manifest.json");
        let raw = std::fs::read_to_string(&path)
            .unwrap_or_else(|e| panic!("failed to read {}: {e}", path.display()));
        serde_json::from_str(&raw).expect("app-api-manifest.json must be valid JSON")
    }

    fn manifest_fields(manifest: &serde_json::Value, route: &str, key: &str) -> HashSet<String> {
        manifest["routes"][route][key]
            .as_array()
            .unwrap_or_else(|| panic!("routes.{route}.{key} must be an array"))
            .iter()
            .map(|v| v.as_str().expect("field name must be a string").to_string())
            .collect()
    }

    fn assert_exact_match(manifest_fields: &HashSet<String>, struct_fields: &HashSet<String>, route: &str) {
        let manifest_only: Vec<_> = manifest_fields.difference(struct_fields).collect();
        let struct_only: Vec<_> = struct_fields.difference(manifest_fields).collect();
        assert!(
            manifest_only.is_empty() && struct_only.is_empty(),
            "app-api-manifest.json's {route} has drifted from the real struct — \
             in manifest but not the struct: {manifest_only:?}; \
             in the struct but not the manifest: {struct_only:?}"
        );
    }

    #[test]
    fn shell_create_request_fields_match_the_real_struct() {
        let manifest = load_manifest();
        let instance = ShellCreateRequest {
            agent_block_id: "b".to_string(),
            cmd: "echo hi".to_string(),
            cwd: Some("/tmp".to_string()),
            title: Some("t".to_string()),
            env: Some(Default::default()),
            capture_stdin: Some(true),
            connection: Some("wsl://Ubuntu".to_string()),
            auth: Some(UiAutomationAuth { agent_id: "a".into(), ts_secs: 1, sig: "s".into() }),
            secrets: Some(Default::default()),
            stdin_secret: Some("api-key-x".to_string()),
            secret_files: Some(Default::default()),
            capture: Some(Vec::new()),
            reason: Some("why".to_string()),
        };
        let value = serde_json::to_value(&instance).expect("must serialize");
        let struct_fields: HashSet<String> =
            value.as_object().expect("must be an object").keys().cloned().collect();
        assert_exact_match(&manifest_fields(&manifest, "shell.create", "requestFields"), &struct_fields, "shell.create.requestFields");
    }

    #[test]
    fn shell_create_response_fields_match_the_real_struct() {
        let manifest = load_manifest();
        let instance = ShellCreateResponse { shell_id: "s".to_string(), approval: None };
        let value = serde_json::to_value(&instance).expect("must serialize");
        let struct_fields: HashSet<String> =
            value.as_object().expect("must be an object").keys().cloned().collect();
        assert_exact_match(&manifest_fields(&manifest, "shell.create", "responseFields"), &struct_fields, "shell.create.responseFields");
    }

    #[test]
    fn shell_status_fields_match_the_real_structs() {
        let manifest = load_manifest();
        let req = ShellStatusRequest { shell_id: "s".to_string() };
        let req_fields: HashSet<String> = serde_json::to_value(&req)
            .expect("must serialize")
            .as_object()
            .expect("must be an object")
            .keys()
            .cloned()
            .collect();
        assert_exact_match(&manifest_fields(&manifest, "shell.status", "requestFields"), &req_fields, "shell.status.requestFields");

        let resp = ShellStatusResponse { running: true, exit_code: Some(0), line_count: 1 };
        let resp_fields: HashSet<String> = serde_json::to_value(&resp)
            .expect("must serialize")
            .as_object()
            .expect("must be an object")
            .keys()
            .cloned()
            .collect();
        assert_exact_match(&manifest_fields(&manifest, "shell.status", "responseFields"), &resp_fields, "shell.status.responseFields");
    }

    #[test]
    fn shell_stop_fields_match_the_real_structs() {
        let manifest = load_manifest();
        let req = ShellStopRequest { shell_id: "s".to_string() };
        let req_fields: HashSet<String> = serde_json::to_value(&req)
            .expect("must serialize")
            .as_object()
            .expect("must be an object")
            .keys()
            .cloned()
            .collect();
        assert_exact_match(&manifest_fields(&manifest, "shell.stop", "requestFields"), &req_fields, "shell.stop.requestFields");

        let resp = ShellStopResponse { stopped: true };
        let resp_fields: HashSet<String> = serde_json::to_value(&resp)
            .expect("must serialize")
            .as_object()
            .expect("must be an object")
            .keys()
            .cloned()
            .collect();
        assert_exact_match(&manifest_fields(&manifest, "shell.stop", "responseFields"), &resp_fields, "shell.stop.responseFields");
    }
}
