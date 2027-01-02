// Copyright 2025-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Agent domain: MuxAPI agent lifecycle (agent.open/send/stop/status/…),
//! agent definition CRUD + content, skills, history, import/export, and the
//! two-tier template / fork command shapes.

use serde::{Deserialize, Serialize};

/// Request for agent.open — find or create an agent pane for the given agent_id.
#[derive(Debug, Clone, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
#[serde(rename_all = "snake_case")]
pub struct CommandAgentOpenData {
    pub agent_id: String,
    #[ts(optional)]
    pub tab_id: Option<String>,
    #[ts(optional)]
    pub split_direction: Option<String>,
    #[ts(optional)]
    pub split_reference_block_id: Option<String>,
    #[ts(optional)]
    pub focus: Option<bool>,
    /// Open the agent into this empty agent pane of the tab (the picker, or a layout's placeholder) instead of
    /// making a new pane: where the window retries an open that asked the person first.
    #[ts(optional)]
    pub into_block_id: Option<String>,
}

/// Request for agent.send — send a message to an agent pane.
#[derive(Debug, Clone, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
#[serde(rename_all = "snake_case")]
pub struct CommandAgentSendData {
    pub block_id: String,
    pub message: String,
}

/// Request for agent.stop — stop a running agent subprocess.
#[derive(Debug, Clone, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
#[serde(rename_all = "snake_case")]
pub struct CommandAgentStopApiData {
    pub block_id: String,
    #[ts(optional)]
    pub signal: Option<String>,
    /// Also stop everything the agent left running? Absent: the user's
    /// `agent:stopkeepsbackground` setting (default keep).
    #[serde(default)]
    #[ts(optional)]
    pub stop_background: Option<bool>,
}

/// Request for agent.status — query status of an agent pane.
#[derive(Debug, Clone, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
#[serde(rename_all = "snake_case")]
pub struct CommandAgentStatusData {
    pub block_id: String,
}

/// Request for agent.modelChoice — the person's answer to a first prompt held because the model asked for is local and
/// the harness would run a hosted model instead (#49491).
#[derive(Debug, Clone, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
#[serde(rename_all = "snake_case")]
pub struct CommandAgentModelChoiceData {
    pub block_id: String,
    pub choice: ModelChoice,
}

/// What the person picked for a held prompt: send it on the hosted model this once, or leave it unsent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
#[serde(rename_all = "snake_case")]
pub enum ModelChoice {
    AcceptHosted,
    Stop,
}

/// What `agent.modelChoice` answers.
#[derive(Debug, Clone, PartialEq, Serialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct CommandAgentModelChoiceResult {
    /// True when the held prompt was sent on the hosted model; false when it was left unsent.
    pub sent: bool,
}

/// Request for agent.output — read buffered output lines from an agent pane.
#[derive(Debug, Clone, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
#[serde(rename_all = "snake_case")]
pub struct CommandAgentOutputData {
    pub block_id: String,
    #[ts(optional, type = "number")]
    pub after_line: Option<usize>,
    #[ts(optional, type = "number")]
    pub max_lines: Option<usize>,
}

/// Response from agent.open.
#[derive(Debug, Clone, Serialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
#[serde(rename_all = "snake_case")]
pub struct AgentOpenResult {
    pub block_id: String,
    pub tab_id: String,
    pub agent_id: String,
    pub provider: String,
    pub controller_type: String,
    pub status: String,
    pub created: bool,
}

/// Request for agent.define — create or upsert an agent definition.
/// `if_exists` controls behaviour when a slug-matching definition exists:
///   `"skip"` (default) — return existing id unchanged
///   `"update"` — overwrite all provided non-empty fields
///   `"error"` — fail with an error message
#[derive(Debug, Clone, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
#[serde(rename_all = "snake_case")]
pub struct CommandAgentDefineData {
    pub name: String,
    #[serde(default)]
    #[ts(as = "Option<String>", optional)]
    pub provider: String,
    /// Alternative to `provider` — inferred from model prefix.
    /// If both are set, `provider` wins.
    #[serde(default)]
    #[ts(as = "Option<String>", optional)]
    pub model: String,
    #[serde(default)]
    #[ts(as = "Option<String>", optional)]
    pub icon: String,
    #[serde(default)]
    #[ts(as = "Option<String>", optional)]
    pub description: String,
    #[serde(default)]
    #[ts(as = "Option<String>", optional)]
    pub working_directory: String,
    #[serde(default)]
    #[ts(as = "Option<String>", optional)]
    pub shell: String,
    #[serde(default)]
    #[ts(as = "Option<String>", optional)]
    pub environment: String,
    /// System/instruction text written to the agent's CLAUDE.md on spawn.
    #[ts(optional)]
    pub system_prompt: Option<String>,
    /// Extra env vars injected at agent spawn, stored as KEY=VALUE lines.
    #[ts(optional)]
    pub env: Option<std::collections::HashMap<String, String>>,
    #[ts(optional)]
    pub if_exists: Option<String>,
    #[ts(optional)]
    pub create_instance_stub: Option<bool>,
    /// "host" or "container". Defaults to "host" when absent — the safe
    /// default that works without Docker. Callers must explicitly pass
    /// "container" so a missing field never silently starts the wrong runtime.
    #[serde(default = "default_host_agent_type")]
    #[ts(as = "Option<String>", optional)]
    pub agent_type: String,
    /// Docker image for container-type agents. Empty string for host agents.
    #[serde(default)]
    #[ts(as = "Option<String>", optional)]
    pub container_image: String,
    /// JSON array of volume mount specs. Empty array (`"[]"`) for host agents.
    #[serde(default = "default_container_volumes")]
    #[ts(as = "Option<String>", optional)]
    pub container_volumes: String,
    /// Redirects this agent's harness at a non-default model vendor backend
    /// (e.g. a custom `ANTHROPIC_BASE_URL` for a `claude`-provider agent).
    /// `None` (the default — omitted or absent) = don't touch the stored
    /// value; on a fresh insert this means "no override". `Some("")` is an
    /// explicit clear back to "no override" — required so a caller can ever
    /// undo a previously-set value or recover from a stale override left
    /// behind by a provider change (see `agent_define_core`'s update
    /// branch). `Some(url)` sets it, rejected at define-time unless the
    /// resolved provider declares `ProviderConfig::base_url_env_var`.
    /// Mirrors the existing `Option<T>` = "don't touch" idiom already used
    /// by `CommandUpdateAgentDefinitionData::model_vendor_base_url`.
    #[serde(default)]
    #[ts(optional)]
    pub model_vendor_base_url: Option<String>,
}

fn default_host_agent_type() -> String {
    "host".to_string()
}

/// Response from agent.define.
#[derive(Debug, Clone, Serialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
#[serde(rename_all = "snake_case")]
pub struct AgentDefineResult {
    pub definition_id: String,
    pub slug: String,
    pub action: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub instance_stub_id: Option<String>,
}

/// Response from agent.send.
#[derive(Debug, Clone, Serialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
#[serde(rename_all = "snake_case")]
pub struct AgentSendResult {
    pub block_id: String,
    pub status: String,
    pub session_id: Option<String>,
}

/// Response from agent.stop.
#[derive(Debug, Clone, Serialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
#[serde(rename_all = "snake_case")]
pub struct AgentStopResult {
    pub block_id: String,
    pub status: String,
    pub exit_code: Option<i32>,
}

/// Response from agent.status.
#[derive(Debug, Clone, Serialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
#[serde(rename_all = "snake_case")]
pub struct AgentStatusResult {
    pub block_id: String,
    pub agent_id: String,
    pub provider: String,
    pub controller_type: String,
    pub status: String,
    pub session_id: Option<String>,
    pub pid: Option<u32>,
    pub exit_code: Option<i32>,
}

/// A single entry in the agent.list response.
#[derive(Debug, Clone, Serialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
#[serde(rename_all = "snake_case")]
pub struct AgentListEntry {
    pub block_id: String,
    pub tab_id: String,
    pub agent_id: String,
    pub provider: String,
    pub status: String,
    pub session_id: Option<String>,
    /// What the provider itself charged this agent since its current process
    /// started, when it is on a model route: the real figure, not the harness's
    /// Claude-priced estimate (#30143). `None` off a route, or before its first
    /// priced response.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional, type = "number")]
    pub route_cost_usd: Option<f64>,
    /// `muxapi_only` when the turn gate (docs/specs/SPEC_SENSITIVE_JEKT_TURN_GATE_2026_11_26.md section 4A) is on and this agent's
    /// own tools are not covered by it, only its MuxAPI calls. Absent when the gate is off or the agent's tools are covered.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub gate: Option<String>,
}

/// Response from agent.list.
#[derive(Debug, Clone, Serialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
#[serde(rename_all = "snake_case")]
pub struct AgentListResult {
    pub agents: Vec<AgentListEntry>,
}

/// Response from agent.output.
#[derive(Debug, Clone, Serialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
#[serde(rename_all = "snake_case")]
pub struct AgentOutputResult {
    pub block_id: String,
    pub lines: Vec<String>,
    #[ts(type = "number")]
    pub total_lines: usize,
    pub has_more: bool,
}

/// Request for `agent.process-list` — processes tracked under a given block.
#[derive(Debug, Clone, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct AgentProcessListCommand {
    pub block_id: String,
}

/// One tracked process row. Mirrors `backend::process_tracker::TrackedProcess`
/// — defined here so the RPC layer can expose it without leaking the
/// internal module shape.
#[derive(Debug, Clone, Serialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct AgentProcessInfo {
    pub pid: u32,
    pub command: String,
    #[ts(type = "number")]
    pub rss_bytes: u64,
    #[ts(type = "number")]
    pub started_at_ms: u64,
}

/// Response from `agent.process-list`.
#[derive(Debug, Clone, Serialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
#[serde(rename_all = "snake_case")]
pub struct AgentProcessListResult {
    pub block_id: String,
    /// Platform confidence level — `"high"`, `"best_effort"`, `"none"`.
    /// Frontend shows a badge when anything less than `high`.
    pub confidence: crate::backend::process_tracker::TrackingConfidence,
    pub processes: Vec<AgentProcessInfo>,
}

/// Response from `agent.tracked-blocks` — the list of block IDs for
/// which a tracker exists. Swarm pane uses this to render per-agent
/// groups.
#[derive(Debug, Clone, Serialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
#[serde(rename_all = "snake_case")]
pub struct AgentTrackedBlocksResult {
    pub block_ids: Vec<String>,
    /// Of those, the agents that are stopped, and those without a pane that left something running.
    pub left_running: Vec<AgentLeftRunning>,
}

/// What runs of an agent that is stopped or has no pane, and is in no other list of it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct AgentLeftRunning {
    pub block_id: String,
    /// The agent was stopped: what runs is only what it left.
    pub stopped: bool,
    /// The programs it left running that are no background call of its own, by name.
    pub programs: Vec<String>,
    /// It is stopped and its container runs.
    pub container: bool,
}

/// One agent pane open anywhere in this instance — any tab, any window,
/// floating windows included. See `agent.open-panes` and
/// SPEC_AGENT_SAME_PROCESS_DUPLICATE_PANE_RECOVERY_2026_10_01.md §4.0.
#[derive(Debug, Clone, Serialize, PartialEq, Eq, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
#[serde(rename_all = "snake_case")]
pub struct AgentOpenPane {
    pub block_id: String,
    /// The agent definition id (block meta `agentId`).
    pub agent_id: String,
    pub tab_id: String,
    pub tab_name: String,
    /// `Window` oids showing the pane's workspace. Empty when the
    /// workspace is open in no window.
    pub window_ids: Vec<String>,
}

#[derive(Debug, Clone, Serialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
#[serde(rename_all = "snake_case")]
pub struct AgentOpenPanesResult {
    pub panes: Vec<AgentOpenPane>,
}

/// Request for `agent.kill-process` — terminate a single PID if it's
/// in a given block's tracker tree.
#[derive(Debug, Clone, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct AgentKillProcessCommand {
    pub block_id: String,
    pub pid: u32,
}

/// Request for `agent.kill-tree` — nuke every process tracked under a
/// given block.
#[derive(Debug, Clone, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct AgentKillTreeCommand {
    pub block_id: String,
}

/// Response from `agent.kill-process` / `agent.kill-tree`.
/// `ok: true` means the kill was dispatched; it does NOT guarantee
/// the OS has fully torn down every descendant by the time the RPC
/// returns. The swarm activity panel's next refresh will reflect
/// actual state.
#[derive(Debug, Clone, Serialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
#[serde(rename_all = "snake_case")]
pub struct AgentKillResult {
    pub ok: bool,
}

// ---- Agent definition command data types ----

/// Optional filter input for `listagents`. When `is_seeded` is set,
/// only definitions whose `is_seeded` column matches are returned
/// (`Some(1)` → templates only; `Some(0)` → user-owned agents only).
/// Absent / `None` = no filter — backward-compatible with callers
/// that pass `{}` or `null`. Phase 1 of the two-tier picker
/// (SPEC_AGENT_PICKER_TWO_TIER_2026_05_24.md).
///
/// `include_hidden` (Phase 2 — Q2 Decision Y): when `false` (default),
/// templates with `user_hidden = 1` are filtered out. The settings
/// "Hidden templates" surface passes `true` so it can render rows for
/// unhiding; the picker proper omits the flag and gets the filtered
/// default. `include_hidden` only affects templates — user-owned rows
/// never set `user_hidden`, so the flag is a no-op for them.
#[derive(Debug, Clone, Default, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct CommandListAgentDefinitionsData {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(type = "number | null")]
    pub is_seeded: Option<i64>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub include_hidden: bool,
}

/// Request for `agentdefcreatefromtemplate`. Clones a seeded template
/// into a new user-owned definition. Phase 1 of the two-tier picker.
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct CommandAgentDefCreateFromTemplateData {
    /// id of a seeded definition (must have `is_seeded = 1`).
    pub template_id: String,
    /// User-chosen display name for the new agent. Non-empty, ≤200
    /// chars, must not collide with another user-owned agent's name.
    pub name: String,
    /// Account id to bind (empty string = no account; an oauth-class agent
    /// then cannot launch until one is bound).
    /// Stored on the launch-time `db_agent_instances` row by the
    /// launch flow; the definition itself doesn't hold bindings
    /// pre-Phase 3, so this is reserved for the frontend to thread
    /// through to its subsequent `launchAgentDefinition` call. The
    /// server returns it back in the response for symmetry +
    /// future-proofing.
    ///
    /// `Option<String>`, not `String` — ts-rs's `#[ts(optional)]` (below)
    /// only accepts `Option<T>`, and the field genuinely IS optional on
    /// the wire (`#[serde(default)]`: a missing key deserializes to
    /// `None`, same as the prior `String` default of `""`). Read at the
    /// call site with `.unwrap_or_default()` where the empty-string
    /// convention is still needed (codex P2 on #3107 — the generated type
    /// required these on every call, contradicting the hand-written stub
    /// this replaces).
    #[serde(default)]
    #[ts(optional)]
    pub identity_id: Option<String>,
    /// Bundle id to bind (empty string = vanilla CLI).
    /// Same semantics as `identity_id` above.
    #[serde(default)]
    #[ts(optional)]
    pub memory_id: Option<String>,
    /// The new agent's Bundles list, in order (`setagentbundles`). Absent
    /// from an older frontend: the list starts empty.
    #[serde(default)]
    #[ts(optional)]
    pub bundle_ids: Option<Vec<String>>,
    /// Runtime to persist on the cloned definition: "host" or
    /// "container". Empty/absent → keep the template's `agent_type`.
    /// Runtime is chosen at instantiation time, not a property of the
    /// template, so the clone records the user's pick rather than
    /// inheriting the (now container-defaulted) template value.
    #[serde(default)]
    #[ts(optional)]
    pub agent_type: Option<String>,
    /// Custom model vendor base URL override for the cloned agent.
    /// `None` (omitted) → inherit the template's own value (the prior,
    /// only behavior). `Some(url)` → use `url` instead, including
    /// `Some("")` to explicitly clear a template-inherited override.
    /// Validated the same way `agent.define` validates it — rejected
    /// unless the template's provider declares `base_url_env_var`. See
    /// `agent_define::validate_vendor_base_url`.
    ///
    /// `#[ts(optional)]` on an `Option<T>` field makes ts-rs emit
    /// `field?: T` instead of `field: T | null` — matching the
    /// hand-written stub this type replaces
    /// (`frontend/app/store/rpc-api/agent.ts`'s
    /// `AgentDefCreateFromTemplateCommand`), which never expressed `null`
    /// as a meaningful value here, only omission (codex P2 on #3107).
    #[serde(default)]
    #[ts(optional)]
    pub model_vendor_base_url: Option<String>,
    /// The container image the new agent runs in, when it runs in a container: `ghcr.io/agentmuxai/agent-base:developer`
    /// for the developer image, or `ghcr.io/agentmuxai/agent-base:latest` for the standard one. Absent → keep the
    /// template's own. Any other image is refused here (an agent's own image is set by editing its definition).
    /// Ignored for a native agent.
    #[serde(default)]
    #[ts(optional)]
    pub container_image: Option<String>,
    /// Which copy of the harness's CLI the new agent runs: `"managed"` (AgentMux's own, the default when absent) or
    /// `"system"` (the copy on this computer's PATH, which AgentMux never changes or installs). The picker's
    /// "On this computer (Omarchy)" group sends `"system"`. A native agent only. Kept beside the definition
    /// (`Store::agent_cli_source_get`), so an agent with no value runs the managed copy.
    #[serde(default)]
    #[ts(optional)]
    pub cli_source: Option<String>,
    /// First start's foreman: AgentMux has drawn its first words, so it gets no introduction and no turn of its own.
    #[serde(default)]
    #[ts(optional)]
    pub greeted: Option<bool>,
}

/// Response for `agentdefcreatefromtemplate`. The frontend uses
/// `definition_id` to launch the freshly-created agent.
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct AgentDefCreateFromTemplateResult {
    pub definition_id: String,
    /// Echoed back so the caller's launch step doesn't need to
    /// re-thread these — they flow through to the launch overrides.
    pub identity_id: String,
    pub memory_id: String,
    /// The slug `agent_def_insert` assigned to the new row (derived from
    /// the name, then collision-suffixed). The launch uses it for
    /// `AGENTMUX_AGENT_ID` — a slug derived again on the frontend can name
    /// a different agent, or none (#3573).
    pub slug: String,
}

/// Request for `agent.setSeat`: set (`seat`) or clear (`seat: null`) an
/// agent's seat (`SPEC_AGENT_SEATS_IN_THE_UI_2026_10_23.md` §3). The
/// operator's own client only; srv refuses an agent's connection.
#[derive(Debug, Clone, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct CommandAgentSetSeatData {
    /// The agent's uid (`AgentDefinition.id`).
    pub agent_id: String,
    pub seat: Option<SeatInput>,
}

/// A seat as the operator enters it; srv validates it and stamps
/// `set_at_ms` (`backend::agent_seat::validate`).
#[derive(Debug, Clone, Default, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct SeatInput {
    /// One of `foreman`, `leader`, `worker`, `specialist`, `platform_tester`, `analyst`, `super`.
    #[ts(type = r#""foreman" | "leader" | "worker" | "specialist" | "platform_tester" | "analyst" | "super""#)]
    pub role: String,
    /// At most 40 characters; blank means none.
    #[serde(default)]
    #[ts(optional)]
    pub qualifier: Option<String>,
    /// The lead's agent uid: an agent on this machine, not the agent itself,
    /// and not one that reports to it. Blank or absent means the operator.
    #[serde(default)]
    #[ts(optional)]
    pub lead: Option<String>,
    /// Further leads, at most 4: agents on this machine (by uid, or slug through `Agents set_seat`) or `Name@host`. Absent leaves
    /// the agent's list as it is, `[]` clears it, a list replaces it.
    #[serde(default)]
    #[ts(optional)]
    pub also_leads: Option<Vec<String>>,
    /// One line, at most 120 characters; blank means none.
    #[serde(default)]
    #[ts(optional)]
    pub area: Option<String>,
    /// Reserved for the organization's lanes; at most 40 characters.
    #[serde(default)]
    #[ts(optional)]
    pub lane: Option<String>,
    /// The steward duty (this computer's disk space, updates and agents; one agent on a computer): `true` gives it, `false`
    /// takes it away. Absent leaves it as it is. Clearing the seat ends it.
    #[serde(default)]
    #[ts(optional)]
    pub steward: Option<bool>,
}

/// Request for `agent.pane.unregister`: forget a pane's registration, by
/// `block_id` (or by `agent_id` alone, which srv refuses when several panes
/// hold the name). The operator's own client only.
#[derive(Debug, Clone, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct CommandAgentPaneUnregisterData {
    pub agent_id: String,
    #[serde(default)]
    pub block_id: String,
    // Set by a person's own "stop receiving" action. Without it the block of a detached agent that was not stopped
    // keeps its registration.
    #[serde(default)]
    #[ts(optional)]
    pub explicit: Option<bool>,
}

/// Response for `agent.pane.unregister`.
#[derive(Debug, Clone, Serialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct AgentPaneUnregisterResult {
    pub success: bool,
}

/// Request for `agent.takeover`: take the agent in `block_id` over from the
/// other AgentMux instance on this host that runs it. The operator's own
/// client only.
#[derive(Debug, Clone, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct CommandAgentTakeoverData {
    pub block_id: String,
}

/// Response for `agent.takeover`: whether another instance let go, and which.
#[derive(Debug, Clone, Serialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct AgentTakeoverResult {
    /// False when no other instance was running the agent any more.
    pub released: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub from_channel: Option<String>,
}

/// Request for `agent.move-here`: move the agent in `block_id` here from the other pane of this
/// AgentMux that is running it. The operator's own client only.
#[derive(Debug, Clone, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct CommandAgentMoveHereData {
    pub block_id: String,
}

/// Response for `agent.move-here`.
#[derive(Debug, Clone, Serialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct AgentMoveHereResult {
    /// The pane the agent was moved from; absent when no other pane was running it any more.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub from_block: Option<String>,
}

/// Request for `agent.move-to-computer`: move `agent` to `host` (as `Agents list` shows it), asking the person at the other
/// computer. `dry_run` only asks the destination and says what would be sent; `resume` continues a move that stopped. A person
/// names the agent; the move is made through its leader. The operator's own client only.
#[derive(Debug, Clone, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct CommandAgentMoveToComputerData {
    pub agent: String,
    pub host: String,
    #[serde(default)]
    #[ts(optional)]
    pub dry_run: Option<bool>,
    #[serde(default)]
    #[ts(optional)]
    pub resume: Option<bool>,
}

/// Request for `agent.bring-back`: bring `agent` (handed over or moved to another computer) back here. `force` starts it here
/// although it may still be live where it went. The operator's own client only.
#[derive(Debug, Clone, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct CommandAgentBringBackData {
    pub agent: String,
    #[serde(default)]
    #[ts(optional)]
    pub force: Option<bool>,
}

/// Request for `agent.retire`: one step of retiring a lost agent from the window (SPEC_POLLINATION_BETWEEN_AGENTS_AND_RETIRING_LOST_ONES
/// section 9). `step` is `retired` (what is counting down and what is retired; no agent), `retire_keep` or `retire_restore` (the
/// agent). The person's own window only; the answer is what `Agents <step>` answers.
#[derive(Debug, Clone, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct CommandAgentRetireData {
    pub step: String,
    #[serde(default)]
    #[ts(optional)]
    pub agent: Option<String>,
}

/// Request for `agent.move-status`: where `agent`'s move stands. The operator's own client only.
#[derive(Debug, Clone, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct CommandAgentMoveStatusData {
    pub agent: String,
}

/// Response for the three move commands: what `Agents move`, `bring_back` and `move_status` answer, as one object.
#[derive(Debug, Clone, Serialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct AgentMoveAnswer {
    #[ts(type = "Record<string, unknown>")]
    pub answer: serde_json::Value,
}

/// Response for `agent.setSeat`: the seat as stored, `null` once cleared.
#[derive(Debug, Clone, Serialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct AgentSetSeatResult {
    pub seat: Option<crate::registry::AgentSeat>,
}

/// A seat as it is shown, with the lead's name resolved: each entry of
/// MuxAPI's `Agents list`, a LAN peer's agent list and a My Agents row
/// (`RecentSessionRow.seat`). `set_at_ms` and `lane` stay on the definition.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct SeatSummary {
    #[ts(type = r#""foreman" | "leader" | "worker" | "specialist" | "platform_tester" | "analyst" | "super""#)]
    pub role: String,
    pub qualifier: Option<String>,
    /// `null`: the agent reports to the operator.
    pub lead: Option<SeatLead>,
    /// The further leads, in the order they were set; left out when there are none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub also_leads: Option<Vec<SeatLead>>,
    pub area: Option<String>,
    /// `true`: the agent holds its computer's steward duty; left out otherwise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub steward: Option<bool>,
}

/// A seat's lead: its uid, and its name when this machine knows it (`null`
/// for an agent on another machine, or one deleted since).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct SeatLead {
    pub id: String,
    pub name: Option<String>,
}

/// Request for `agentdefhide` / `agentdefunhide`. Phase 2 of the
/// two-tier picker (Q2 Decision Y). The two RPCs share the same shape
/// — the action is encoded in the command name, not the payload.
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct CommandAgentDefHideData {
    /// id of a seeded definition (must have `is_seeded = 1`).
    pub definition_id: String,
}

/// Response for `agentdefhide` / `agentdefunhide`. `ok = true` when a
/// row was updated; `false` when the id didn't match any row. (A row
/// that exists but isn't a template returns an RPC-level error, not
/// `ok: false` — the caller should never have been able to send that
/// id from the picker UI.)
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct AgentDefHideResult {
    pub ok: bool,
}

/// Input for createagent
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct CommandCreateAgentDefinitionData {
    pub name: String,
    #[serde(default = "default_agent_icon")]
    pub icon: String,
    pub provider: String,
    #[serde(default)]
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
    #[serde(default = "default_agent_type")]
    pub agent_type: String,
    #[serde(default)]
    pub environment: String,
    #[serde(default)]
    pub agent_bus_id: String,
}

fn default_agent_type() -> String {
    "standalone".to_string()
}

fn default_container_volumes() -> String {
    "[]".to_string()
}

fn default_agent_icon() -> String {
    "✦".to_string()
}

/// Input for updateagent
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct CommandUpdateAgentDefinitionData {
    pub id: String,
    pub name: String,
    pub icon: String,
    pub provider: String,
    #[serde(default)]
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
    #[serde(default = "default_agent_type")]
    pub agent_type: String,
    #[serde(default)]
    pub environment: String,
    #[serde(default)]
    pub agent_bus_id: String,
    /// JSON-encoded per-provider account assignments (see
    /// `AgentDefinition.accounts`). Written by the Agent pane's Identity tab.
    #[serde(default)]
    pub accounts: String,
    /// Docker image for container-type agents. Empty string for host agents.
    #[serde(default)]
    pub container_image: String,
    /// JSON array of volume mount specs. Empty array (`"[]"`) for host agents.
    #[serde(default = "default_container_volumes")]
    pub container_volumes: String,
    /// Custom model vendor base URL override — see
    /// `AgentDefinition.model_vendor_base_url`. `None` (omitted) preserves
    /// the stored value (callers that only edit name/icon/accounts don't
    /// carry it). `Some("")` explicitly clears an existing override back to the harness's
    /// default vendor endpoint. Validated the same way `agent.define`
    /// does — see `agent_define::validate_vendor_base_url`.
    #[serde(default)]
    pub model_vendor_base_url: Option<String>,
}

/// Input for deleteagent
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct CommandDeleteAgentDefinitionData {
    pub id: String,
}

/// Input for getagentcontent
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct CommandGetAgentContentData {
    pub agent_id: String,
    pub content_type: String,
}

/// Input for setagentcontent
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct CommandSetAgentContentData {
    pub agent_id: String,
    pub content_type: String,
    pub content: String,
    /// A default the app gives on its own, not someone's choice: added to the agent's shared definition only where it
    /// has none of this type, with nothing else in it touched. The answer holds the content in force.
    #[serde(default)]
    #[ts(optional)]
    pub only_if_missing: Option<bool>,
}

/// Input for undoagentendpoint
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct CommandUndoAgentEndpointData {
    /// The notice's id, from the `agent:endpoint-notice` event.
    pub notice_id: String,
}

/// Result of undoagentendpoint.
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct UndoAgentEndpointResult {
    /// Whether the environment was put back.
    pub restored: bool,
    /// Why not, when it was not.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub reason: Option<String>,
}

/// Input for getallagentcontent
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct CommandGetAllAgentContentData {
    pub agent_id: String,
}

// ---- Agent Skills command data types ----

/// Input for listagentskills
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct CommandListAgentSkillsData {
    pub agent_id: String,
}

/// Input for createagentskill
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct CommandCreateAgentSkillData {
    pub agent_id: String,
    pub name: String,
    #[serde(default)]
    pub trigger: String,
    #[serde(default = "default_skill_type")]
    pub skill_type: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub content: String,
}

fn default_skill_type() -> String {
    "prompt".to_string()
}

/// Input for updateagentskill.
///
/// Full replace, not a patch: the handler builds a whole `AgentSkill` out of
/// these fields and writes it, keeping only `agent_id` and `created_at` from
/// the existing row. So an omitted `description` does not mean "leave it
/// alone", it means "set it to empty" -- and `skill_type` is worse, because
/// `createagentskill` defaults it to "prompt" while this defaults it to "",
/// so a create-then-update round trip that omits the field silently blanks a
/// value the create had filled in.
///
/// The `serde(default)`s are kept (dropping them would reject payloads the
/// server accepts today), but the generated TS deliberately does NOT restate
/// them as optional the way `CommandCreateAgentSkillData` does. Full-replace
/// semantics make every field semantically required, and there is no caller to
/// break: nothing in the frontend calls `updateagentskill` today.
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct CommandUpdateAgentSkillData {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub trigger: String,
    #[serde(default)]
    pub skill_type: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub content: String,
}

/// Input for deleteagentskill
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct CommandDeleteAgentSkillData {
    pub id: String,
}

// ---- Agent History command data types ----

/// Input for appendagenthistory
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct CommandAppendAgentHistoryData {
    pub agent_id: String,
    pub entry: String,
}

/// Input for listagenthistory
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct CommandListAgentHistoryData {
    pub agent_id: String,
    #[serde(default)]
    #[ts(optional)]
    pub session_date: Option<String>,
    /// `serde(default)` -> 50, which ts-rs cannot express on a non-`Option`
    /// field; the stub derives `ListAgentHistoryInput` to restore it.
    #[serde(default = "default_history_limit")]
    #[ts(type = "number")]
    pub limit: i64,
    #[serde(default)]
    #[ts(type = "number")]
    pub offset: i64,
}

fn default_history_limit() -> i64 {
    50
}

/// Input for searchagenthistory
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct CommandSearchAgentHistoryData {
    pub agent_id: String,
    pub query: String,
    #[serde(default = "default_history_limit")]
    #[ts(type = "number")]
    pub limit: i64,
}

// ---- Agent Import command data types ----

/// Input for importagentfromclaw
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct CommandImportAgentFromClawData {
    pub workspace_path: String,
    pub agent_name: String,
}

/// Input for importagents
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct CommandImportAgentDefinitionsData {
    pub agents: Vec<AgentDefinitionImport>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct AgentDefinitionImport {
    pub id: String,
    pub name: String,
    pub icon: String,
    pub description: String,
    pub provider: String,
    pub shell: String,
    pub working_directory: String,
    pub agent_bus_id: String,
    pub agent_type: String,
    pub environment: String,
    pub restart_on_crash: bool,
    pub content: std::collections::HashMap<String, String>,
    pub skills: Vec<AgentSkillImport>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct AgentSkillImport {
    pub name: String,
    pub trigger: String,
    pub skill_type: String,
    pub description: String,
    pub content: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct ImportAgentDefinitionsResult {
    pub imported: Vec<String>,
    pub skipped: Vec<String>,
    pub failed: Vec<String>,
}

/// Response for exportagents
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct ExportAgentDefinitionsResult {
    pub version: u32,
    pub exported_at: String,
    pub source: String,
    pub agents: Vec<AgentDefinitionExport>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct AgentDefinitionExport {
    pub id: String,
    pub name: String,
    pub icon: String,
    pub description: String,
    pub provider: String,
    pub shell: String,
    pub working_directory: String,
    pub agent_bus_id: String,
    pub agent_type: String,
    pub environment: String,
    pub restart_on_crash: bool,
    pub content: std::collections::HashMap<String, String>,
    pub skills: Vec<AgentSkillExport>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct AgentSkillExport {
    pub name: String,
    pub trigger: String,
    pub skill_type: String,
    pub description: String,
    pub content: String,
}

// ---- Agent definition branching (fork) ----

#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct CommandForkAgentDefinitionData {
    pub source_id: String,
    /// When non-empty this becomes the fork's display name directly.
    /// When empty, the handler auto-generates "Name #N".
    #[serde(default)]
    pub branch_label: String,
    /// Set only for an agent on a removed harness: the copy is made on this harness, which AgentMux offers, and is
    /// named `Name (harness)`. Omitted for every other fork, which keeps its source's provider.
    #[serde(default)]
    #[ts(optional)]
    pub provider: Option<String>,
    /// Set when the fork is to carry its source's conversation, so its history is copied into it afterwards
    /// (`copyforkhistory`). That copy needs the history key: while a locked keyring keeps it, the fork is refused
    /// before anything is made.
    #[serde(default)]
    #[ts(optional)]
    pub carries_history: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct CommandForkAgentDefinitionSuggestData {
    pub source_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct ForkAgentDefinitionSuggestResult {
    pub suggested_label: String,
}

/// `copyforkhistory`: a fork's pane starts with its parent's history, an
/// exact copy (`agent_session::fork_history`). Called by the user's two fork
/// paths (Quick Fork, the picker's Fork) once the fork is known to continue
/// the parent's conversation, before it launches. Never by the `Agents`
/// `spawn` action: a worker is not a fork.
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct CommandCopyForkHistoryData {
    /// The fork, as `forkagentdefinition` returned it.
    pub fork_id: String,
    /// The definition it was forked from: the fork's `parent_id`.
    pub source_id: String,
    /// The parent's session the fork continues.
    pub session_id: String,
    /// The provider the fork launches on.
    pub provider: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct CopyForkHistoryResult {
    /// The fork's history is now a copy of its parent's.
    pub copied: bool,
    /// Why not, when `copied` is false: `no_parent_history`,
    /// `not_the_last_session` or `fork_has_history`.
    pub reason: String,
    #[ts(type = "number")]
    pub bytes: u64,
}

/// SPEC_PANE_TAB_STRIP_COMPACT_SIZING_AND_RENAME_2026_07_22.md §4 — renames
/// whichever field a fork tab's title actually resolves from.
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct CommandRenameAgentDefinitionTitleData {
    pub id: String,
    pub title: String,
}

/// Requests for the three payload-ignoring agent commands
/// (`containerruntimeavailable`, `reseedagents`, `exportagents`).
///
/// Structs rather than `()`, and registered as `Option<Self>` rather than
/// `Self`, because the two encodings of "no argument" both reach the server
/// and serde accepts each from only one of them: the stub calls each with no
/// argument, which the RPC client sends as `{}` (`()` deserializes only from
/// `null`), while a client that omits `data` entirely arrives as `null` (a
/// struct deserializes only from an object). A unit Req would reject every
/// real call while compiling and passing every CI gate (the `bookmarks.list`
/// bug); a bare struct rejects the older shape. `Option<Self>` takes both.
#[derive(Debug, Clone, Default, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct CommandContainerRuntimeAvailableData {}

#[derive(Debug, Clone, Default, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct CommandReseedAgentsData {}

#[derive(Debug, Clone, Default, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct CommandExportAgentsData {}

/// Result of `containerruntimeavailable`. Was an inline
/// `json!({ "available": .. })`.
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct ContainerRuntimeAvailableResult {
    pub available: bool,
    /// The runtime in use when `available`, e.g. `Podman at unix:///run/user/1000/podman/podman.sock`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub runtime: Option<String>,
    /// When not `available`: where srv looked and why each place failed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub detail: Option<String>,
}

/// Request for `updatecontainer`: remove a container agent's container so its next message
/// starts it from the current agent image. Refused while a turn is running.
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct CommandUpdateContainerData {
    pub block_id: String,
}

/// Result of `updatecontainer`: the agent image version the next start uses.
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct UpdateContainerResult {
    pub image_version: String,
}

/// Request for `containerimagecheck`. An empty `image` means the default image.
#[derive(Debug, Clone, Default, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct CommandContainerImageCheckData {
    #[serde(default)]
    pub image: String,
}

/// Whether a container image can be had on this machine.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
#[serde(rename_all = "snake_case")]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub enum ContainerImageAccess {
    /// The Docker daemon already has it.
    Local,
    /// The registry serves it to an anonymous caller.
    Public,
    /// The registry refuses an anonymous caller.
    Denied,
    /// The registry has no such image or tag.
    NotFound,
    /// No definite answer: offline, a proxy, or a registry we do not probe.
    Unknown,
}

/// Result of `containerimagecheck`.
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct ContainerImageCheckResult {
    pub status: ContainerImageAccess,
}

/// Result of `reseedagents`. Was an inline
/// `json!({ "deleted": .., "created": .., "skipped": .. })`.
///
/// The hand-written stub typed this command `Promise<void>`, so the counts the
/// server already returns were invisible to the frontend. Surfacing them rather
/// than dropping them: whether the UI uses them is a product question, but the
/// binding should say what the wire carries.
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct ReseedAgentsResult {
    #[ts(type = "number")]
    pub deleted: usize,
    #[ts(type = "number")]
    pub created: usize,
    #[ts(type = "number")]
    pub skipped: usize,
}
/// Request for `listhiddentemplates`, which ignores its payload.
///
/// A struct rather than `()`, and registered as `Option<Self>` rather than
/// `Self`, because the two no-argument encodings both reach the server and
/// serde accepts each from only one of them: the stub calls this with no
/// argument, which the RPC client sends as `{}` (`()` deserializes only from
/// `null`), while a client that omits `data` entirely arrives as `null` (a
/// struct deserializes only from an object). `Option<Self>` takes both.
#[derive(Debug, Clone, Default, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct CommandListHiddenTemplatesData {}

/// Request for `getcontainercaches` and `clearcontainercaches`: the container agent whose uid is `agent_id`.
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct CommandContainerCachesData {
    pub agent_id: String,
}

/// One cache volume of a container agent (a developer agent's cargo registry, its build output) and what it holds.
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct ContainerCacheVolume {
    pub name: String,
    #[ts(type = "number")]
    pub bytes: u64,
}

/// A container agent's cache volumes: `getcontainercaches` reads them, `clearcontainercaches` removes them (the
/// container goes too and starts again at the next message) and answers with what is left and what it freed.
/// `docs/specs/SPEC_CONTAINER_AGENT_DEVELOPER_IMAGE_2026_10_29.md` section 5.
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct AgentContainerCachesResult {
    pub volumes: Vec<ContainerCacheVolume>,
    #[ts(type = "number")]
    pub total_bytes: u64,
    /// Above this the pane tells the person (20 GiB).
    #[ts(type = "number")]
    pub warn_bytes: u64,
    /// After a clear: the bytes it freed.
    #[serde(default)]
    #[ts(optional, type = "number")]
    pub freed_bytes: Option<u64>,
}

/// Request for `getcontainerlimits`: the CPU and memory limits of the container agent whose uid is `agent_id`.
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct CommandGetContainerLimitsData {
    pub agent_id: String,
}

/// Request for `setcontainerlimits`: sets what is given and leaves the other as it is. A value is `""` or `"auto"`
/// (the app-wide setting, then a default from what Docker has), `"0"` (no limit), or a number: MB of memory, CPUs.
/// `docs/specs/SPEC_CONTAINER_AGENT_RESOURCE_LIMITS_2026_10_29.md` §3.
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct CommandSetContainerLimitsData {
    pub agent_id: String,
    #[serde(default)]
    #[ts(optional)]
    pub memory_mb: Option<String>,
    #[serde(default)]
    #[ts(optional)]
    pub cpus: Option<String>,
}

/// A container agent's limits: what is set, what is in force and what Docker has.
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct AgentContainerLimitsResult {
    /// Memory as set for this agent: `""` auto, `"0"` no limit, else MB.
    pub memory_mb: String,
    /// CPUs as set for this agent: `""` auto, `"0"` no limit, else CPUs.
    pub cpus: String,
    /// Memory in force now, in MB (the agent's setting, else the app-wide setting, else the default); absent when it
    /// is unlimited or Docker can't be asked.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional, type = "number")]
    pub effective_memory_mb: Option<u64>,
    /// CPUs in force now; absent when unlimited or Docker can't be asked.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub effective_cpus: Option<f64>,
    /// All the memory Docker has (on Docker Desktop, the VM's), in MB.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional, type = "number")]
    pub daemon_memory_mb: Option<u64>,
    /// All the CPUs Docker has.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub daemon_cpus: Option<u32>,
    /// After a change: whether the running container has the new limits (`false`: Docker refused them); absent when
    /// there is no container yet (it takes them when it is made) or nothing changed.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub applied: Option<bool>,
}
