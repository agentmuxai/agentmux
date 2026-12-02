// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The runtime flags a pane's CLI is given, decided in srv.
//!
//! The runtime menu shows `agent:runtime` block meta; the process runs on
//! `cmd:args`. The frontend keeps the two in step (`buildPaneArgs`), but
//! `agent.open` — MCP `OpenAgent`, layouts, `agent.define` + open — builds a
//! pane without the frontend. It wrote `cmd:args` from the catalog alone and no
//! `agent:runtime`, so the pane's CLI ran on its own default model (Opus 5.5 /
//! medium on current CLIs) while the menu fell back to Sonnet / high. A pane
//! with a session on file spawns eagerly at open, before any message, so
//! nothing ever corrected it.
//! docs/retro/RETRO_RESUMED_AGENT_SPAWNS_WITHOUT_RUNTIME_FLAGS_2026_09_30.md,
//! docs/reports/REPORT_AGENT_RUNTIME_BINDINGS_2026_09_30.md (G3).
//!
//! Two entry points, one decision, for the two providers whose model the menu
//! wires (Claude, Codex):
//!
//! - [`seed_launch`] — a pane `agent.open` is creating.
//! - [`with_runtime_flags`] — a pane that already exists, at the moment it
//!   spawns. srv never reads `agent:runtime` otherwise, and a persistent
//!   process never re-reads `cmd:args`, so a pane saved before the fixes (or
//!   written by any path that forgets) would run on the CLI default for its
//!   whole life. This is the backstop that makes srv authoritative at the one
//!   moment it matters.
//!
//! The defaults are duplicated from the frontend by necessity and pinned to
//! its by `providers/runtime-defaults-consistency.test.ts`.

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::backend::obj::MetaMapType;
use crate::backend::providers::default_model_for;

mod choice;
pub use choice::{flags_pin, is_claude_effort, is_claude_model_name, provider_flags_pin, runtime_choice, RuntimeChoice};

/// `DEFAULT_RUNTIME_CONFIG.permissionMode` in `frontend/app/agent-model/document-state.ts`.
pub(crate) const DEFAULT_PERMISSION_MODE: &str = "bypass";
/// `DEFAULT_RUNTIME_CONFIG.effort` in `frontend/app/agent-model/document-state.ts`.
pub(crate) const DEFAULT_EFFORT: &str = "high";

/// Flags this module owns. Stripped from the catalog args so a base that ever
/// grows one cannot double it.
const OWNED_FLAGS: &[&str] = &["--model", "-m", "--effort"];

/// What an agent process was actually spawned with: the runtime flags in its
/// final argv. The Runtime menu shows what was REQUESTED (`agent:runtime`);
/// this is what the process was GIVEN, so the menu can say when they differ.
/// `None` for a flag the argv does not carry — the CLI then uses its own default.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpawnRuntime {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub permission_mode: Option<String>,
}

/// The runtime flags in `args`. The LAST occurrence of a repeated flag wins,
/// which is how the CLI is expected to read them (unverified; it matters only
/// when `provider_flags` repeats a flag the runtime already set).
/// `--dangerously-skip-permissions` reads as `bypass`; `--permission-mode X`
/// as `X`.
pub fn spawn_runtime_from_args(args: &[String]) -> SpawnRuntime {
    let mut out = SpawnRuntime::default();
    let mut i = 0;
    while i < args.len() {
        let a = args[i].as_str();
        let next = || args.get(i + 1).cloned();
        match a {
            "--model" | "-m" => {
                if let Some(v) = next() {
                    out.model = Some(v);
                    i += 1;
                }
            }
            "--effort" => {
                if let Some(v) = next() {
                    out.effort = Some(v);
                    i += 1;
                }
            }
            "--permission-mode" => {
                if let Some(v) = next() {
                    out.permission_mode = Some(v);
                    i += 1;
                }
            }
            "--dangerously-skip-permissions" => out.permission_mode = Some("bypass".to_string()),
            _ => {
                if let Some(v) = a.strip_prefix("--model=") {
                    out.model = Some(v.to_string());
                } else if let Some(v) = a.strip_prefix("--effort=") {
                    out.effort = Some(v.to_string());
                } else if let Some(v) = a.strip_prefix("--permission-mode=") {
                    out.permission_mode = Some(v.to_string());
                }
            }
        }
        i += 1;
    }
    out
}

/// What the running CLI says it is ACTUALLY using, from its `get_settings`
/// answer (`applied`): the alias on the command line resolved to a concrete
/// model, and the effort in force. `None` for a field the CLI reports as null
/// (Haiku has no effort).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EffectiveRuntime {
    pub model: Option<String>,
    pub effort: Option<String>,
}

/// Prefix of the `request_id` of our `get_settings` requests, so the answer can
/// be told from the answers to anything else.
pub const SETTINGS_REQUEST_PREFIX: &str = "agentmux-settings-";

/// The control request asking a running Claude CLI what it is using. Observed
/// on CLI 2.1.285 to be answered straight after spawn, with no account and no
/// message (docs/specs/SPEC_RUNTIME_MENU_REMAINING_GAPS_2026_10_01.md §7.3).
pub fn settings_request_line() -> String {
    json!({
        "type": "control_request",
        "request_id": format!("{SETTINGS_REQUEST_PREFIX}{}", uuid::Uuid::new_v4()),
        "request": { "subtype": "get_settings" },
    })
    .to_string()
}

/// The effective runtime in a `get_settings` answer, or `None` for any other
/// frame, an error answer (a CLI that has no `get_settings`) or one without
/// `applied`. The shape is `{type: control_response, response: {subtype:
/// success, request_id, response: {applied: {model, effort, ...}}}}`.
pub fn effective_from_control_response(frame: &Value) -> Option<EffectiveRuntime> {
    if frame.get("type").and_then(Value::as_str) != Some("control_response") {
        return None;
    }
    let resp = frame.get("response")?;
    if resp.get("subtype").and_then(Value::as_str) != Some("success") {
        return None;
    }
    if !resp
        .get("request_id")
        .and_then(Value::as_str)
        .is_some_and(|id| id.starts_with(SETTINGS_REQUEST_PREFIX))
    {
        return None;
    }
    let applied = resp.get("response")?.get("applied")?.as_object()?;
    let field = |k: &str| {
        applied
            .get(k)
            .and_then(Value::as_str)
            .filter(|v| !v.is_empty())
            .map(str::to_string)
    };
    Some(EffectiveRuntime { model: field("model"), effort: field("effort") })
}

/// The `agentruntime` event's payload (`mps_events::AgentRuntime`). An absent value is
/// omitted, not null; what the CLI reported is sent only while a process runs.
#[derive(Debug, Clone, PartialEq, serde::Serialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct AgentRuntimeEvent {
    pub blockid: String,
    pub running: bool,
    pub restart_pending: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub effort: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub permission_mode: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub effective_model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub effective_effort: Option<String>,
    /// The model the last reply of this process came from (the API's own `model` field), when it has replied: srv drops
    /// what it saw from an earlier process that ran another model, so this is never the previous model's.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub observed_model: Option<String>,
}

/// The `agentruntime` event for one pane (persisted, so a menu that mounts late
/// still gets the latest). `running` is `None` when no process is alive — then
/// there is nothing for the menu to compare against. `effective` is what the
/// CLI reported using, when it has (see [`EffectiveRuntime`]).
pub fn agent_runtime_event(
    block_id: &str,
    running: Option<&SpawnRuntime>,
    restart_pending: bool,
    effective: Option<&EffectiveRuntime>,
) -> AgentRuntimeEvent {
    let effective = effective.filter(|_| running.is_some());
    AgentRuntimeEvent {
        blockid: block_id.to_string(),
        running: running.is_some(),
        restart_pending,
        model: running.and_then(|rt| rt.model.clone()),
        effort: running.and_then(|rt| rt.effort.clone()),
        permission_mode: running.and_then(|rt| rt.permission_mode.clone()),
        effective_model: effective.and_then(|e| e.model.clone()),
        effective_effort: effective.and_then(|e| e.effort.clone()),
        observed_model: None,
    }
}

/// The model the last reply of `block_id`'s running process came from: none while nothing runs or before its first reply
/// (a process started on another model has dropped what an earlier one's reply named: `context_reading::drop_model_other_than`).
fn observed_model(block_id: &str, running: bool) -> Option<String> {
    running.then(|| crate::backend::context_reading::get(block_id)).flatten().and_then(|r| r.model)
}

pub fn publish_agent_runtime(
    broker: &crate::backend::mps::Broker,
    block_id: &str,
    running: Option<&SpawnRuntime>,
    restart_pending: bool,
    effective: Option<&EffectiveRuntime>,
) {
    let mut payload = agent_runtime_event(block_id, running, restart_pending, effective);
    payload.observed_model = observed_model(block_id, running.is_some());
    crate::backend::agent_runtime_latest::record(&payload);
    broker.publish_event::<crate::backend::mps_events::AgentRuntime>(&payload, vec![format!("block:{block_id}")], 1);
}

/// The `agentruntime` event of a container agent: each turn is its own exec, so there is no process to describe, only the
/// model its last reply came from (`observed`), which the pane's chip holds against the model the pane is set to run.
pub fn container_reply_event(block_id: &str, observed: Option<String>) -> AgentRuntimeEvent {
    let mut event = agent_runtime_event(block_id, None, false, None);
    event.observed_model = observed;
    event
}

/// Tell the pane which model a container agent's last reply came from, when that changed since it was last said.
pub fn publish_container_reply(broker: &crate::backend::mps::Broker, block_id: &str) {
    let observed = crate::backend::context_reading::get(block_id).and_then(|r| r.model);
    let said = crate::backend::agent_runtime_latest::get(block_id).and_then(|e| e.observed_model);
    if observed == said {
        return;
    }
    let event = container_reply_event(block_id, observed);
    crate::backend::agent_runtime_latest::record(&event);
    broker.publish_event::<crate::backend::mps_events::AgentRuntime>(&event, vec![format!("block:{block_id}")], 1);
}

pub struct SeededLaunch {
    /// The argv to store as `cmd:args`.
    pub cli_args: Vec<String>,
    /// The value for `agent:runtime`, or `None` for a provider whose model the
    /// menu does not wire (the pane keeps whatever the menu falls back to).
    pub runtime: Option<Value>,
}

/// The value of `--flag value` or `--flag=value` in `flags`, if present; the last one when it repeats.
pub(crate) fn flag_value<'a>(flags: &'a [String], names: &[&str]) -> Option<&'a str> {
    // The LAST occurrence wins, as the CLI reads a repeated flag (observed on CLI
    // 2.1.285: `--model opus --model haiku` sends Haiku, and the reverse sends Opus;
    // the frontend's `modelFromFlags` agrees). Returning the first decided on Opus
    // and handed Haiku an `--effort` it does not take.
    let mut found = None;
    let mut it = flags.iter();
    while let Some(f) = it.next() {
        for n in names {
            if f == n {
                if let Some(v) = it.next() {
                    found = Some(v.as_str());
                }
                break;
            }
            if let Some(v) = f.strip_prefix(&format!("{n}=")) {
                found = Some(v);
                break;
            }
        }
    }
    found
}

/// `args` without any `--model` / `-m` (and its value) or `--model=…`.
fn without_model_flags(args: Vec<String>) -> Vec<String> {
    let mut out = Vec::with_capacity(args.len());
    let mut it = args.into_iter();
    while let Some(a) = it.next() {
        if a == "--model" || a == "-m" {
            it.next();
        } else if !a.starts_with("--model=") {
            out.push(a);
        }
    }
    out
}

/// `base` without any of [`OWNED_FLAGS`] (and their values).
fn without_owned_flags(base: Vec<String>) -> Vec<String> {
    let mut out = Vec::with_capacity(base.len());
    let mut it = base.into_iter();
    while let Some(a) = it.next() {
        if OWNED_FLAGS.contains(&a.as_str()) {
            it.next();
            continue;
        }
        if OWNED_FLAGS.iter().any(|f| a.starts_with(&format!("{f}="))) {
            continue;
        }
        out.push(a);
    }
    out
}

/// What the user last picked in the Runtime menu for an agent (`last_runtime`
/// on `db_agents`), already validated. Each setting is optional: only what was
/// picked is here, and the rest keeps coming from the definition.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Remembered {
    pub permission_mode: Option<String>,
    pub model: Option<String>,
    pub effort: Option<String>,
}

const PERMISSION_MODES: &[&str] = &["bypass", "auto", "acceptEdits", "plan", "default"];
const EFFORT_LEVELS: &[&str] = &["low", "medium", "high", "xhigh", "max"];
/// The flag a control-protocol (persistent) agent is launched with; its
/// presence in the catalog args is what makes `bypass` become `default`.
const CONTROL_PROTOCOL_FLAG: &str = "--permission-prompt-tool";

impl Remembered {
    /// Parse the stored JSON for `provider_id`. Only Claude is covered: its
    /// model namespace is known here (`opus` / `sonnet` / `haiku` or a concrete
    /// `claude-…` id), and anything else, or anything malformed, is dropped
    /// setting by setting.
    pub fn parse(provider_id: &str, raw: &str) -> Remembered {
        if provider_id != "claude" || raw.is_empty() {
            return Remembered::default();
        }
        let Ok(Value::Object(obj)) = serde_json::from_str::<Value>(raw) else {
            return Remembered::default();
        };
        let get = |k: &str| obj.get(k).and_then(Value::as_str).filter(|v| !v.is_empty());
        Remembered {
            permission_mode: get("permissionMode")
                .filter(|m| PERMISSION_MODES.contains(m))
                .map(str::to_string),
            effort: get("effort").filter(|e| EFFORT_LEVELS.contains(e)).map(str::to_string),
            model: get("model")
                .filter(|m| matches!(*m, "opus" | "sonnet" | "haiku") || m.starts_with("claude-"))
                .map(str::to_string),
        }
    }

    fn is_empty(&self) -> bool {
        self.permission_mode.is_none() && self.model.is_none() && self.effort.is_none()
    }
}

/// `args` without the permission flags (`--permission-mode X`,
/// `--dangerously-skip-permissions`).
fn without_permission_flags(args: Vec<String>) -> Vec<String> {
    let mut out = Vec::with_capacity(args.len());
    let mut it = args.into_iter();
    while let Some(a) = it.next() {
        if a == "--permission-mode" {
            it.next();
            continue;
        }
        if a == "--dangerously-skip-permissions" || a.starts_with("--permission-mode=") {
            continue;
        }
        out.push(a);
    }
    out
}

/// `flags` without the `names` flags (and their values), `--flag=value` too.
fn without_flags(flags: Vec<String>, names: &[&str]) -> Vec<String> {
    let mut out = Vec::with_capacity(flags.len());
    let mut it = flags.into_iter();
    while let Some(f) = it.next() {
        if names.contains(&f.as_str()) {
            it.next();
            continue;
        }
        if names.iter().any(|n| f.starts_with(&format!("{n}="))) {
            continue;
        }
        out.push(f);
    }
    out
}

/// Lay what the user last picked over the definition, the way the frontend's
/// launch does (`resolveLaunchRuntime`): the remembered setting beats the
/// definition's flag for it, and that flag is taken out of the pane's copy.
///
/// Returns `(base, pane_flags, permission_mode)`: the catalog args (their
/// permission flags replaced when a mode is remembered), the flags to hand to
/// [`seed_launch`] and to store as `agent:provider_flags`, and the mode the
/// menu must show (`None` = leave what `seed_launch` says).
pub fn apply_remembered(
    provider_id: &str,
    base: Vec<String>,
    provider_flags: &str,
    remembered: &Remembered,
) -> (Vec<String>, String, Option<String>) {
    if provider_id != "claude" || remembered.is_empty() {
        return (base, provider_flags.to_string(), None);
    }
    let mut flags: Vec<String> = provider_flags.split_whitespace().map(str::to_string).collect();
    let mut base = base;
    let mut front: Vec<String> = Vec::new();

    // The model that will run: remembered, else the definition's, else the default.
    let model = remembered
        .model
        .clone()
        .or_else(|| flag_value(&flags, &["--model", "-m"]).map(str::to_string));
    if let Some(m) = &remembered.model {
        flags = without_flags(flags, &["--model", "-m"]);
        front.extend(["--model".to_string(), m.clone()]);
    }
    if let Some(e) = &remembered.effort {
        flags = without_flags(flags, &["--effort"]);
        if model.as_deref().map_or(true, model_takes_effort) {
            front.extend(["--effort".to_string(), e.clone()]);
        }
    }
    // A model that takes no `--effort` must not be left with the definition's.
    if model.as_deref().is_some_and(|m| !model_takes_effort(m)) {
        flags = without_flags(flags, &["--effort"]);
    }

    let mut mode_for_menu = None;
    if let Some(mode) = &remembered.permission_mode {
        let control = base.iter().any(|a| a == CONTROL_PROTOCOL_FLAG);
        base = without_permission_flags(base);
        flags = without_permission_flags(flags);
        let wire = if control && mode == "bypass" { "default" } else { mode.as_str() };
        if wire == "bypass" {
            front.push("--dangerously-skip-permissions".to_string());
        } else {
            front.extend(["--permission-mode".to_string(), wire.to_string()]);
        }
        mode_for_menu = Some(mode.clone());
    }

    front.extend(flags);
    (base, front.join(" "), mode_for_menu)
}

/// The models this provider's accounts list, when AgentMux knows them: Codex's
/// from its CLI's per-account cache (`codex_models`); empty otherwise.
fn account_listed_models(provider_id: &str) -> Vec<String> {
    if provider_id == "codex" {
        crate::backend::codex_models::installed_common_model_ids()
    } else {
        Vec::new()
    }
}

/// The model a pane starts on: the first its accounts list, when known, else
/// the catalog default (`default_model_for`). For Codex an unknown list (a
/// fresh sign-in before its first turn) gives `""`: no `--model`, so the CLI
/// picks one the account offers rather than a catalog id it may not run.
/// `None` for a provider whose model the runtime menu does not wire.
fn launch_default_model(provider_id: &str, listed: &[String]) -> Option<String> {
    let catalog = default_model_for(provider_id)?;
    Some(match listed.first() {
        Some(first) => first.clone(),
        None if provider_id == "codex" => String::new(),
        None => catalog.to_string(),
    })
}

/// Build `cmd:args` and `agent:runtime` for a freshly opened pane.
///
/// `base` is the catalog argv for the pane's controller. `provider_flags` is
/// the agent definition's own flags: they are appended last, exactly as the
/// frontend does, and a `--model` / `--effort` among them is the agent's own
/// choice — it becomes the runtime the menu shows and no second flag is added,
/// so the two cannot disagree.
pub fn seed_launch(
    provider_id: &str,
    base: Vec<String>,
    provider_flags: &str,
) -> SeededLaunch {
    let flags: Vec<String> = provider_flags
        .split_whitespace()
        .map(str::to_string)
        .collect();
    let listed = account_listed_models(provider_id);
    let Some(default_model) = launch_default_model(provider_id, &listed) else {
        let mut cli_args = base;
        cli_args.extend(flags);
        return SeededLaunch {
            cli_args,
            runtime: None,
        };
    };

    let flag_model = flag_value(&flags, &["--model", "-m"]);
    let flag_effort = flag_value(&flags, &["--effort"]);
    let model = flag_model.map(str::to_string).unwrap_or(default_model);
    let effort = flag_effort.unwrap_or(DEFAULT_EFFORT).to_string();

    let mut cli_args = without_owned_flags(base);
    // Codex reads its prompt from stdin via a trailing `-`, so it must stay last
    // however many flags land after the catalog args: held back here, put back
    // after the definition's own flags below. (The spawn path re-normalizes it
    // too, `build_codex_argv`, but the stored `cmd:args` should be right as is.)
    let marker = if provider_id == "codex" && cli_args.last().map(String::as_str) == Some("-") {
        cli_args.pop()
    } else {
        None
    };
    match provider_id {
        "claude" => {
            if flag_model.is_none() {
                cli_args.extend(["--model".to_string(), model.clone()]);
            }
            // Haiku takes no `--effort` (the pinned CLI drops it; older CLIs forwarded
            // it and the API answered 400); the frontend skips it the same way.
            if flag_effort.is_none() && model_takes_effort(&model) {
                cli_args.extend(["--effort".to_string(), effort.clone()]);
            }
        }
        "codex" => {
            if flag_model.is_none() && !model.is_empty() {
                cli_args.extend(["--model".to_string(), model.clone()]);
            }
        }
        _ => {}
    }
    cli_args.extend(flags);
    cli_args.extend(marker);

    SeededLaunch {
        cli_args,
        runtime: Some(json!({
            "permissionMode": DEFAULT_PERMISSION_MODE,
            "model": model,
            "effort": effort,
        })),
    }
}

/// Whether `--effort` is passed for `model`. Haiku takes none (the pinned CLI drops
/// it; older CLIs forwarded it and the API answered HTTP 400 on
/// every turn). Matches the model id as well as the alias, case-insensitively —
/// this was `model == "haiku"`, so a concrete Haiku id still got the flag.
/// Mirrors `modelTakesEffort` in frontend/app/view/agent/runtime-capabilities.ts.
pub(crate) fn model_takes_effort(model: &str) -> bool {
    !model.to_ascii_lowercase().contains("haiku")
}

/// The model a Claude Code agent pointed at a custom server (`ANTHROPIC_BASE_URL` in its `cmd:env` that is
/// not Anthropic's) asks it for: `ANTHROPIC_MODEL`, else the alias (`sonnet`, `opus`, `haiku`) the CLI maps to
/// that tier's `ANTHROPIC_DEFAULT_*_MODEL`. None where the agent is not on a custom server, or names no model.
pub fn endpoint_model(meta: &MetaMapType) -> Option<String> {
    let env = meta.get("cmd:env")?.as_object()?;
    // Names are read without regard to case, as the launch does (`spawn_env::endpoint`).
    let all = |name: &str| {
        let mut spellings: Vec<_> = env.iter().filter(|(k, _)| k.eq_ignore_ascii_case(name)).collect();
        spellings.sort_by(|a, b| a.0.cmp(b.0));
        spellings.into_iter().filter_map(|(_, v)| v.as_str()).map(str::trim).filter(|v| !v.is_empty()).collect::<Vec<_>>()
    };
    let get = |name: &str| all(name).into_iter().next();
    all("ANTHROPIC_BASE_URL").into_iter().find(|u| !crate::backend::agent_env::is_anthropic_url(u))?;
    get("ANTHROPIC_MODEL").map(str::to_string).or_else(|| {
        [("ANTHROPIC_DEFAULT_SONNET_MODEL", "sonnet"), ("ANTHROPIC_DEFAULT_OPUS_MODEL", "opus"), ("ANTHROPIC_DEFAULT_HAIKU_MODEL", "haiku")]
            .into_iter()
            .find(|(name, _)| get(name).is_some())
            .map(|(_, alias)| alias.to_string())
    })
}

/// Claude model names: the aliases and concrete ids. A pane carried over from
/// before per-provider models can have one stored for a Codex agent; it must
/// never reach Codex, which rejects it (frontend `buildRuntimeArgs.ts` guards the
/// same way).
fn is_claude_model(m: &str) -> bool {
    matches!(m, "opus" | "sonnet" | "haiku") || m.starts_with("claude-")
}

/// A one-shot pane's (a container agent's) `cmd:args` with the `--model` and `--effort` the pane's runtime picker has
/// since moved past taken out, so that `with_runtime_flags` lays the runtime's own over them. The picker records a
/// container agent's choice in `agent:runtime` only (each turn reads `cmd:args` again, and no process restarts), but
/// `with_runtime_flags` never overrides a flag already there, so a `--model` stored at launch kept the turns on the
/// old model while the pane said the new one. The definition's own flags are the operator's choice and stay
/// (`provider_flags_pin`), and a pane with no runtime choice keeps the flags it has.
pub fn runtime_over_stale_flags(meta: &MetaMapType, args: Vec<String>) -> Vec<String> {
    let raw_provider = crate::backend::obj::meta_get_string(meta, "agentProvider", "");
    if crate::backend::providers::resolve_provider_alias(&raw_provider) != "claude" {
        return args;
    }
    let (pins_model, pins_effort) = provider_flags_pin(meta);
    let chose = |key: &str| meta.get("agent:runtime").and_then(|r| r.get(key)).and_then(Value::as_str).is_some_and(|v| !v.is_empty());
    let mut args = args;
    if chose("model") && !pins_model {
        args = without_model_flags(args);
    }
    if chose("effort") && !pins_effort {
        args = without_flags(args, &["--effort"]);
    }
    args
}

/// `args` as stored in `cmd:args`, plus any runtime flag it lacks, taken from
/// the pane's `agent:runtime` (or the defaults when it has none).
///
/// Never overrides a flag already present: the frontend's rebuild and
/// [`seed_launch`] put them there, and a definition's own `--model` is the
/// agent's choice. Leaves alone a provider the menu does not wire, an unknown
/// provider, and an empty argv (nothing to extend). Idempotent.
pub fn with_runtime_flags(meta: &MetaMapType, args: Vec<String>) -> Vec<String> {
    let raw_provider = crate::backend::obj::meta_get_string(meta, "agentProvider", "");
    let listed = account_listed_models(crate::backend::providers::resolve_provider_alias(&raw_provider));
    let args = with_runtime_flags_listed(meta, args, &listed);
    crate::backend::agent_mcp_flag::with_mcp_config_flag(meta, args)
}

/// [`with_runtime_flags`], given the models the provider's accounts list.
fn with_runtime_flags_listed(meta: &MetaMapType, args: Vec<String>, listed: &[String]) -> Vec<String> {
    if args.is_empty() {
        return args;
    }
    // `agentProvider` is written from the definition's `provider` verbatim, and
    // that may be a legacy alias ("claude-code", "codex-cli"). Resolve it, or a
    // pane on an alias — exactly the old, pre-existing kind this backstop exists
    // for — would silently get nothing (ReAgent P1 on #4116). Unknown → "".
    let raw_provider = crate::backend::obj::meta_get_string(meta, "agentProvider", "");
    let provider_id = crate::backend::providers::resolve_provider_alias(&raw_provider);
    // An agent pointed at a server of its own asks that server for the model its environment names, not
    // for a Claude model the server does not have (a local Ollama answers `claude-sonnet-5-5` with 404).
    if provider_id == "claude" {
        if let Some(model) = endpoint_model(meta) {
            let mut out = without_flags(without_model_flags(args), &["--effort"]);
            out.extend(["--model".to_string(), model]);
            return out;
        }
    }
    let Some(default_model) = launch_default_model(provider_id, listed) else {
        return args;
    };
    let runtime = |key: &str| {
        meta.get("agent:runtime")
            .and_then(|r| r.get(key))
            .and_then(Value::as_str)
            .filter(|v| !v.is_empty())
            .map(str::to_string)
    };

    let mut args = args;
    let mut have_model = flag_value(&args, &["--model", "-m"]).map(str::to_string);
    // A Codex model already in the stored argv (an older pane's `--model
    // gpt-5.5`) that no account lists any more is dropped and chosen again
    // below, unless it is the agent definition's own choice.
    if provider_id == "codex" && !listed.is_empty() {
        let definition_flags: Vec<String> = crate::backend::obj::meta_get_string(meta, "agent:provider_flags", "")
            .split_whitespace()
            .map(str::to_string)
            .collect();
        let definition_model = flag_value(&definition_flags, &["--model", "-m"]);
        if let Some(m) = have_model.as_deref() {
            if !listed.iter().any(|l| l == m) && definition_model != Some(m) {
                args = without_model_flags(args);
                have_model = None;
            }
        }
    }
    let have_effort = flag_value(&args, &["--effort"]).is_some();
    let model = have_model.clone().unwrap_or_else(|| {
        runtime("model")
            .filter(|m| match provider_id {
                // A model no Codex account lists any more (gpt-5.5 on
                // 2026-10-22) would fail every turn: the default instead.
                "codex" => !is_claude_model(m) && (listed.is_empty() || listed.iter().any(|l| l == m)),
                _ => true,
            })
            .unwrap_or_else(|| default_model.clone())
    });

    let mut out = args;
    match provider_id {
        "claude" => {
            if have_model.is_none() {
                out.extend(["--model".to_string(), model.clone()]);
            }
            if !have_effort && model_takes_effort(&model) {
                let effort = runtime("effort").unwrap_or_else(|| DEFAULT_EFFORT.to_string());
                out.extend(["--effort".to_string(), effort]);
            }
        }
        "codex" => {
            if have_model.is_none() && !model.is_empty() {
                // The stdin marker `-` must end up last even when the stored
                // argv has flags after it (provider_flags were appended past it).
                let marker = out.iter().rposition(|a| a == "-").map(|i| out.remove(i));
                out.extend(["--model".to_string(), model]);
                out.extend(marker);
            }
        }
        _ => {}
    }
    out
}

/// Write the three keys that must travel together into a new pane's meta:
/// `cmd:args` (what runs), `agent:runtime` (what the menu shows) and
/// `agent:provider_flags` (what the frontend's per-send rebuild reapplies — it
/// starts from the catalog and would drop the definition's flags on the first
/// send otherwise, #2872). One call, so no caller can write one without the
/// others.
pub fn apply_to_meta(meta: &mut MetaMapType, seeded: SeededLaunch, provider_flags: &str) {
    meta.insert("cmd:args".to_string(), json!(seeded.cli_args));
    if let Some(runtime) = seeded.runtime {
        meta.insert("agent:runtime".to_string(), runtime);
    }
    meta.insert("agent:provider_flags".to_string(), json!(provider_flags));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ss(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| x.to_string()).collect()
    }

    #[test]
    fn the_spawn_runtime_is_read_from_the_final_argv() {
        let rt = spawn_runtime_from_args(&ss(&[
            "--input-format",
            "stream-json",
            "--permission-mode",
            "default",
            "--model",
            "opus",
            "--effort",
            "max",
        ]));
        assert_eq!(rt.model.as_deref(), Some("opus"));
        assert_eq!(rt.effort.as_deref(), Some("max"));
        assert_eq!(rt.permission_mode.as_deref(), Some("default"));
    }

    #[test]
    fn a_flag_the_argv_lacks_is_none_which_means_the_cli_default() {
        let rt = spawn_runtime_from_args(&ss(&["--permission-mode", "default", "--resume", "sid"]));
        assert_eq!(rt.model, None);
        assert_eq!(rt.effort, None);
    }

    #[test]
    fn every_spelling_of_a_flag_is_read_and_the_last_one_wins() {
        assert_eq!(
            spawn_runtime_from_args(&ss(&["--model=opus"]))
                .model
                .as_deref(),
            Some("opus")
        );
        assert_eq!(
            spawn_runtime_from_args(&ss(&["-m", "gpt-5.5"]))
                .model
                .as_deref(),
            Some("gpt-5.5")
        );
        assert_eq!(
            spawn_runtime_from_args(&ss(&["--effort=low"]))
                .effort
                .as_deref(),
            Some("low")
        );
        assert_eq!(
            spawn_runtime_from_args(&ss(&["--model", "sonnet", "--model", "haiku"]))
                .model
                .as_deref(),
            Some("haiku")
        );
        assert_eq!(
            spawn_runtime_from_args(&ss(&["--dangerously-skip-permissions"]))
                .permission_mode
                .as_deref(),
            Some("bypass")
        );
        // a flag with no value is not a value
        assert_eq!(spawn_runtime_from_args(&ss(&["--model"])).model, None);
    }

    #[test]
    fn the_event_says_what_runs_and_whether_a_restart_is_coming() {
        let rt = SpawnRuntime {
            model: Some("sonnet".into()),
            effort: None,
            permission_mode: Some("default".into()),
        };
        let v = serde_json::to_value(agent_runtime_event("b1", Some(&rt), true, None)).unwrap();
        assert_eq!(v["blockid"], "b1");
        assert_eq!(v["running"], true);
        assert_eq!(v["model"], "sonnet");
        assert_eq!(v["permission_mode"], "default");
        assert_eq!(v["restart_pending"], true);
        assert!(
            v.get("effort").is_none(),
            "an absent flag is omitted, not null"
        );

        let none = serde_json::to_value(agent_runtime_event("b1", None, false, None)).unwrap();
        assert_eq!(none["running"], false);
        assert!(none.get("model").is_none());
        assert!(v.get("effective_model").is_none(), "nothing reported yet");
    }

    #[test]
    fn the_event_carries_what_the_cli_reported_only_while_a_process_runs() {
        let rt = SpawnRuntime { model: Some("sonnet".into()), ..Default::default() };
        let eff = EffectiveRuntime { model: Some("claude-sonnet-5-5".into()), effort: None };
        let v = serde_json::to_value(agent_runtime_event("b1", Some(&rt), false, Some(&eff))).unwrap();
        assert_eq!(v["effective_model"], "claude-sonnet-5-5");
        assert!(v.get("effective_effort").is_none(), "a null effort (Haiku) is omitted");
        // a stale report must not outlive its process
        let gone = serde_json::to_value(agent_runtime_event("b1", None, false, Some(&eff))).unwrap();
        assert!(gone.get("effective_model").is_none());
    }

    #[test]
    fn a_get_settings_answer_is_read_and_nothing_else_is() {
        let ok = json!({"type":"control_response","response":{
            "subtype":"success","request_id":"agentmux-settings-1",
            "response":{"applied":{"model":"claude-opus-5-5","effort":"medium","advisor":null}}}});
        assert_eq!(
            effective_from_control_response(&ok),
            Some(EffectiveRuntime { model: Some("claude-opus-5-5".into()), effort: Some("medium".into()) })
        );
        let haiku = json!({"type":"control_response","response":{
            "subtype":"success","request_id":"agentmux-settings-2",
            "response":{"applied":{"model":"claude-haiku-4-5-20251001","effort":null}}}});
        assert_eq!(effective_from_control_response(&haiku).unwrap().effort, None);

        // someone else's request id, an error answer, no `applied`, other frames
        for bad in [
            json!({"type":"control_response","response":{"subtype":"success","request_id":"other-1","response":{"applied":{"model":"x"}}}}),
            json!({"type":"control_response","response":{"subtype":"error","request_id":"agentmux-settings-3","error":"Unsupported"}}),
            json!({"type":"control_response","response":{"subtype":"success","request_id":"agentmux-settings-4","response":{}}}),
            json!({"type":"control_request","request_id":"agentmux-settings-5","request":{"subtype":"get_settings"}}),
            json!({"type":"result"}),
        ] {
            assert_eq!(effective_from_control_response(&bad), None, "{bad}");
        }
    }

    #[test]
    fn the_settings_request_is_a_get_settings_control_request() {
        let v: Value = serde_json::from_str(&settings_request_line()).unwrap();
        assert_eq!(v["type"], "control_request");
        assert_eq!(v["request"]["subtype"], "get_settings");
        assert!(v["request_id"].as_str().unwrap().starts_with(SETTINGS_REQUEST_PREFIX));
        assert_ne!(settings_request_line(), settings_request_line(), "each request has its own id");
    }

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| x.to_string()).collect()
    }
    fn after(args: &[String], flag: &str) -> Option<String> {
        args.iter()
            .position(|a| a == flag)
            .and_then(|i| args.get(i + 1))
            .cloned()
    }

    // ---- what the user last picked ----

    fn remembered(json: &str) -> Remembered {
        Remembered::parse("claude", json)
    }
    fn persistent_base() -> Vec<String> {
        s(&["-p", "--input-format", "stream-json", "--permission-prompt-tool", "stdio", "--permission-mode", "default"])
    }

    #[test]
    fn remembered_is_parsed_setting_by_setting_and_only_for_claude() {
        let r = remembered(r#"{"model":"opus","effort":"xhigh","permissionMode":"plan"}"#);
        assert_eq!(r.model.as_deref(), Some("opus"));
        assert_eq!(r.effort.as_deref(), Some("xhigh"));
        assert_eq!(r.permission_mode.as_deref(), Some("plan"));
        assert_eq!(remembered(r#"{"model":"claude-fable-5-1"}"#).model.as_deref(), Some("claude-fable-5-1"));
        // invalid settings are dropped on their own, the rest survive
        let r = remembered(r#"{"model":"gpt-5","effort":"ludicrous","permissionMode":"plan"}"#);
        assert_eq!((r.model, r.effort), (None, None));
        assert_eq!(r.permission_mode.as_deref(), Some("plan"));
        for bad in ["", "not json", "[]", "5", "null"] {
            assert_eq!(remembered(bad), Remembered::default(), "{bad:?}");
        }
        assert_eq!(Remembered::parse("codex", r#"{"model":"opus"}"#), Remembered::default());
    }

    #[test]
    fn nothing_remembered_changes_nothing() {
        let (base, flags, mode) = apply_remembered("claude", persistent_base(), "--model opus --add-dir /x", &Remembered::default());
        assert_eq!(base, persistent_base());
        assert_eq!(flags, "--model opus --add-dir /x");
        assert_eq!(mode, None);
    }

    #[test]
    fn a_remembered_model_and_effort_beat_the_definitions_flags() {
        let r = remembered(r#"{"model":"sonnet","effort":"low"}"#);
        let (base, flags, mode) = apply_remembered("claude", persistent_base(), "--model opus --effort max --add-dir /x", &r);
        assert_eq!(flags, "--model sonnet --effort low --add-dir /x");
        assert_eq!(mode, None);
        // and seed_launch then shows exactly that, with no second flag
        let out = seed_launch("claude", base, &flags);
        let rt = out.runtime.unwrap();
        assert_eq!((rt["model"].as_str(), rt["effort"].as_str()), (Some("sonnet"), Some("low")));
        assert_eq!(out.cli_args.iter().filter(|a| *a == "--model").count(), 1);
        assert_eq!(out.cli_args.iter().filter(|a| *a == "--effort").count(), 1);
    }

    #[test]
    fn a_setting_not_picked_keeps_the_definitions_flag() {
        let r = remembered(r#"{"model":"sonnet"}"#);
        let (_, flags, _) = apply_remembered("claude", persistent_base(), "--model opus --effort max", &r);
        assert_eq!(flags, "--model sonnet --effort max");
    }

    #[test]
    fn haiku_is_never_left_with_an_effort() {
        let r = remembered(r#"{"model":"haiku","effort":"high"}"#);
        let (_, flags, _) = apply_remembered("claude", persistent_base(), "--effort max", &r);
        assert_eq!(flags, "--model haiku");
        // remembered Haiku, definition's effort only
        let r = remembered(r#"{"model":"haiku"}"#);
        let (_, flags, _) = apply_remembered("claude", persistent_base(), "--model opus --effort max", &r);
        assert_eq!(flags, "--model haiku");
    }

    #[test]
    fn a_remembered_mode_replaces_the_catalog_and_definition_mode_flags() {
        let r = remembered(r#"{"permissionMode":"plan"}"#);
        let (base, flags, mode) = apply_remembered("claude", persistent_base(), "--dangerously-skip-permissions --add-dir /x", &r);
        assert!(!base.iter().any(|a| a == "--permission-mode"), "{base:?}");
        assert_eq!(flags, "--permission-mode plan --add-dir /x");
        assert_eq!(mode.as_deref(), Some("plan"));
        let out = seed_launch("claude", base, &flags);
        assert_eq!(after(&out.cli_args, "--permission-mode").as_deref(), Some("plan"));
        assert_eq!(out.cli_args.iter().filter(|a| *a == "--permission-mode").count(), 1);
        assert!(!out.cli_args.iter().any(|a| a == "--dangerously-skip-permissions"));
    }

    #[test]
    fn bypass_on_a_control_protocol_agent_is_default_on_the_wire_but_bypass_in_the_menu() {
        let r = remembered(r#"{"permissionMode":"bypass"}"#);
        let (_, flags, mode) = apply_remembered("claude", persistent_base(), "", &r);
        assert_eq!(flags, "--permission-mode default");
        assert_eq!(mode.as_deref(), Some("bypass"));
        // a one-shot agent (no control protocol) gets the real bypass flag
        let one_shot = s(&["-p", "--output-format", "stream-json"]);
        let (_, flags, _) = apply_remembered("claude", one_shot, "", &r);
        assert_eq!(flags, "--dangerously-skip-permissions");
    }

    #[test]
    fn other_providers_are_left_alone() {
        let r = Remembered { model: Some("opus".into()), ..Default::default() };
        let (base, flags, mode) = apply_remembered("codex", s(&["exec", "-"]), "--x", &r);
        assert_eq!((base, flags.as_str(), mode), (s(&["exec", "-"]), "--x", None));
    }

    #[test]
    fn claude_gets_the_models_and_effort_its_menu_will_show() {
        let out = seed_launch("claude", s(&["--permission-mode", "default"]), "");
        assert_eq!(after(&out.cli_args, "--model").as_deref(), Some("sonnet"));
        assert_eq!(after(&out.cli_args, "--effort").as_deref(), Some("high"));
        let rt = out.runtime.unwrap();
        assert_eq!(rt["model"], "sonnet");
        assert_eq!(rt["effort"], "high");
        assert_eq!(rt["permissionMode"], "bypass");
    }

    #[test]
    fn the_args_and_the_runtime_always_agree() {
        for (provider, flags) in [
            ("claude", ""),
            ("claude", "--model opus --effort max"),
            ("claude", "--model=claude-fable-5-1"),
            ("claude", "--model haiku"),
            ("codex", ""),
            ("codex", "--model gpt-5.4"),
        ] {
            let base = if provider == "codex" {
                s(&["exec", "--json", "-"])
            } else {
                s(&["--permission-mode", "default"])
            };
            let out = seed_launch(provider, base, flags);
            let rt = out.runtime.unwrap();
            let in_args = out
                .cli_args
                .iter()
                .enumerate()
                .find_map(|(i, a)| match a.as_str() {
                    "--model" => out.cli_args.get(i + 1).cloned(),
                    _ => a.strip_prefix("--model=").map(str::to_string),
                })
                // Codex with no known account list names none: runtime "".
                .unwrap_or_default();
            assert_eq!(rt["model"], in_args, "{provider} {flags:?}");
        }
    }

    // ReAgent P2 on #4152. A repeated flag: the LAST wins, as the CLI reads it
    // (observed on 2.1.285) and as the frontend's modelFromFlags does. flag_value
    // used to return the first, so `--model opus --model haiku` was decided as Opus
    // (and given --effort) while the CLI ran Haiku, which takes no effort.
    #[test]
    fn a_repeated_flag_is_decided_on_the_last_one_as_the_cli_reads_it() {
        let out = seed_launch("claude", s(&[]), "--model opus --model haiku");
        assert!(
            !out.cli_args.iter().any(|a| a == "--effort"),
            "{:?}",
            out.cli_args
        );
        assert_eq!(out.runtime.unwrap()["model"], "haiku");

        let meta = meta_with("claude", None);
        let filled = with_runtime_flags(&meta, s(&["--model", "opus", "--model", "haiku"]));
        assert!(!filled.iter().any(|a| a == "--effort"), "{filled:?}");

        // and the other way round: the last model takes effort
        let out = seed_launch("claude", s(&[]), "--model haiku --model opus");
        assert_eq!(after(&out.cli_args, "--effort").as_deref(), Some("high"));

        // a repeated --effort: the last one is the definition's choice
        let out = seed_launch("claude", s(&[]), "--effort low --effort max");
        assert_eq!(out.runtime.unwrap()["effort"], "max");
    }

    #[test]
    fn effort_is_for_models_that_take_it_whatever_the_haiku_id_looks_like() {
        for haiku in [
            "haiku",
            "Haiku",
            "claude-haiku-4-5",
            "claude-haiku-4-5-20251001",
        ] {
            assert!(!model_takes_effort(haiku), "{haiku}");
            // seeded
            let seeded = seed_launch("claude", s(&[]), &format!("--model {haiku}"));
            assert!(
                !seeded.cli_args.iter().any(|a| a == "--effort"),
                "{haiku}: {:?}",
                seeded.cli_args
            );
            // filled into a stored pane
            let meta = meta_with("claude", Some(json!({"model": haiku})));
            let filled = with_runtime_flags(&meta, s(&["-p"]));
            assert!(
                !filled.iter().any(|a| a == "--effort"),
                "{haiku}: {filled:?}"
            );
        }
        for other in [
            "sonnet",
            "opus",
            "claude-sonnet-5-5",
            "claude-opus-5-5",
            "claude-fable-5-1",
        ] {
            assert!(model_takes_effort(other), "{other}");
        }
    }

    #[test]
    fn haiku_gets_no_effort_flag() {
        let out = seed_launch("claude", s(&[]), "--model haiku");
        assert!(
            !out.cli_args.iter().any(|a| a == "--effort"),
            "{:?}",
            out.cli_args
        );
    }

    #[test]
    fn a_definitions_own_model_is_the_runtime_and_is_not_doubled() {
        let out = seed_launch("claude", s(&[]), "--model opus --effort max");
        assert_eq!(
            out.cli_args.iter().filter(|a| *a == "--model").count(),
            1,
            "{:?}",
            out.cli_args
        );
        assert_eq!(
            out.cli_args.iter().filter(|a| *a == "--effort").count(),
            1,
            "{:?}",
            out.cli_args
        );
        let rt = out.runtime.unwrap();
        assert_eq!(rt["model"], "opus");
        assert_eq!(rt["effort"], "max");
    }

    #[test]
    fn provider_flags_stay_last_as_in_the_frontend() {
        let out = seed_launch(
            "claude",
            s(&["--permission-mode", "default"]),
            "--add-dir /tmp",
        );
        assert_eq!(
            out.cli_args[out.cli_args.len() - 2..],
            s(&["--add-dir", "/tmp"])
        );
    }

    #[test]
    fn codex_keeps_its_stdin_marker_last() {
        let out = seed_launch("codex", s(&["exec", "--json", "-"]), "--model gpt-6-astra");
        assert_eq!(
            out.cli_args,
            s(&["exec", "--json", "--model", "gpt-6-astra", "-"])
        );
    }

    #[test]
    fn codex_keeps_its_stdin_marker_last_whatever_the_definition_adds() {
        // ReAgent P1 on #4114: a definition's own --model (flag_model is Some)
        // skipped the old marker handling and left `-` mid-argv.
        for flags in [
            "--model gpt-5.4",
            "-m gpt-5.4",
            "--model=gpt-5.4",
            "--add-dir /tmp",
            "--model gpt-5.4 --add-dir /tmp",
            "",
        ] {
            let out = seed_launch("codex", s(&["exec", "--json", "-"]), flags);
            assert_eq!(
                out.cli_args.last().map(String::as_str),
                Some("-"),
                "{flags:?}: {:?}",
                out.cli_args
            );
            assert_eq!(
                out.cli_args.iter().filter(|a| *a == "-").count(),
                1,
                "{flags:?}: {:?}",
                out.cli_args
            );
        }
    }

    #[test]
    fn a_codex_definitions_model_is_the_runtime_with_the_marker_last() {
        let out = seed_launch("codex", s(&["exec", "--json", "-"]), "--model gpt-5.4");
        assert_eq!(
            out.cli_args,
            s(&["exec", "--json", "--model", "gpt-5.4", "-"])
        );
        assert_eq!(out.runtime.unwrap()["model"], "gpt-5.4");
    }

    #[test]
    fn a_catalog_base_that_grows_a_model_flag_cannot_double_it() {
        let out = seed_launch(
            "claude",
            s(&["--model", "opus", "--permission-mode", "default"]),
            "",
        );
        assert_eq!(after(&out.cli_args, "--model").as_deref(), Some("sonnet"));
        assert_eq!(out.cli_args.iter().filter(|a| *a == "--model").count(), 1);
    }

    #[test]
    fn a_provider_the_menu_does_not_wire_is_left_alone() {
        for id in [
            "gemini",
            "kimi",
            "qwen",
            "openclaw",
            "copilot",
            "pi",
            "muxcode",
        ] {
            let out = seed_launch(id, s(&["--yolo"]), "--x y");
            assert!(out.runtime.is_none(), "{id}");
            assert_eq!(out.cli_args, s(&["--yolo", "--x", "y"]), "{id}");
        }
    }

    #[test]
    fn the_meta_a_pane_opens_with_has_all_three_keys_in_agreement() {
        let mut meta = MetaMapType::new();
        let seeded = seed_launch(
            "claude",
            s(&["--permission-mode", "default"]),
            "--model opus",
        );
        apply_to_meta(&mut meta, seeded, "--model opus");
        let args: Vec<String> = serde_json::from_value(meta["cmd:args"].clone()).unwrap();
        assert_eq!(after(&args, "--model").as_deref(), Some("opus"));
        assert_eq!(meta["agent:runtime"]["model"], "opus");
        assert_eq!(meta["agent:provider_flags"], "--model opus");
    }

    #[test]
    fn a_provider_without_a_runtime_still_records_its_flags() {
        let mut meta = MetaMapType::new();
        apply_to_meta(
            &mut meta,
            seed_launch("gemini", s(&["--yolo"]), "--x y"),
            "--x y",
        );
        assert!(!meta.contains_key("agent:runtime"));
        assert_eq!(meta["agent:provider_flags"], "--x y");
    }

    fn meta_with(provider: &str, runtime: Option<Value>) -> MetaMapType {
        let mut m = MetaMapType::new();
        m.insert("agentProvider".to_string(), json!(provider));
        if let Some(r) = runtime {
            m.insert("agent:runtime".to_string(), r);
        }
        m
    }

    /// #49047: a container agent's picker writes `agent:runtime` only, and the `--model` stored at launch outranked it, so
    /// the turns ran on the old model while the chip said the new one.
    #[test]
    fn a_one_shot_panes_runtime_choice_outranks_the_flags_stored_at_launch() {
        let meta = meta_with("claude", Some(json!({"model": "sonnet", "effort": "high"})));
        let stored = s(&["-p", "--model", "claude-fable-5-2", "--effort", "max", "--verbose"]);
        let args = with_runtime_flags(&meta, runtime_over_stale_flags(&meta, stored.clone()));
        assert_eq!(after(&args, "--model").as_deref(), Some("sonnet"));
        assert_eq!(after(&args, "--effort").as_deref(), Some("high"));
        assert!(args.contains(&"--verbose".to_string()), "the other flags stay");
        // Without the fix the stored flag won.
        assert_eq!(after(&with_runtime_flags(&meta, stored), "--model").as_deref(), Some("claude-fable-5-2"));
    }

    #[test]
    fn the_definitions_own_model_and_a_pane_with_no_choice_keep_their_flags() {
        let mut pinned = meta_with("claude", Some(json!({"model": "sonnet", "effort": "high"})));
        pinned.insert("agent:provider_flags".to_string(), json!("--model claude-fable-5-2"));
        let args = runtime_over_stale_flags(&pinned, s(&["-p", "--model", "claude-fable-5-2", "--effort", "max"]));
        assert_eq!(after(&args, "--model").as_deref(), Some("claude-fable-5-2"), "the operator's pin stays");
        assert_eq!(after(&args, "--effort"), None, "an effort the definition does not pin is left to the runtime's own");
        let none = meta_with("claude", None);
        assert_eq!(runtime_over_stale_flags(&none, s(&["-p", "--model", "opus"])), s(&["-p", "--model", "opus"]));
        let codex = meta_with("codex", Some(json!({"model": "gpt-5.4"})));
        assert_eq!(runtime_over_stale_flags(&codex, s(&["exec", "--model", "x"])), s(&["exec", "--model", "x"]));
    }

    /// #3680: a Claude agent working in the user's own project gets the config AgentMux wrote
    /// outside that project, once, and no other provider is given the flag (srv hands them the
    /// servers from the same file).
    #[test]
    fn a_user_project_turn_is_pointed_at_the_agents_config_outside_it_once() {
        let data = tempfile::tempdir().unwrap();
        let project = tempfile::tempdir().unwrap();
        let project_str = project.path().to_string_lossy().into_owned();
        crate::backend::mcp_config_file::with_data_home(data.path(), || {
            let path = crate::backend::mcp_config_file::relocated_path(&project_str).unwrap();
            crate::backend::mcp_config_file::write_relocated(&path, r#"{"mcpServers":{"agentmux":{}}}"#).unwrap();
            let mut meta = meta_with("claude", None);
            meta.insert("cmd:cwd".to_string(), json!(project_str));
            let out = with_runtime_flags(&meta, s(&["--model", "sonnet"]));
            let at = out.iter().position(|a| a == "--mcp-config").expect("a Claude turn is pointed at its config");
            assert_eq!(out[at + 1], path.to_string_lossy());
            assert_eq!(with_runtime_flags(&meta, out.clone()).iter().filter(|a| *a == "--mcp-config").count(), 1, "added once");

            let mut codex = meta_with("codex", None);
            codex.insert("cmd:cwd".to_string(), json!(project_str));
            assert!(!with_runtime_flags(&codex, s(&["exec", "-"])).iter().any(|a| a == "--mcp-config"));
        });
    }

    #[test]
    fn a_stored_pane_with_no_flags_gets_what_its_menu_shows() {
        let meta = meta_with(
            "claude",
            Some(json!({"model": "opus", "effort": "max", "permissionMode": "bypass"})),
        );
        let out = with_runtime_flags(&meta, s(&["--permission-mode", "default"]));
        assert_eq!(after(&out, "--model").as_deref(), Some("opus"));
        assert_eq!(after(&out, "--effort").as_deref(), Some("max"));
    }

    #[test]
    fn a_pane_with_no_runtime_at_all_gets_the_defaults() {
        let out = with_runtime_flags(
            &meta_with("claude", None),
            s(&["--permission-mode", "default"]),
        );
        assert_eq!(after(&out, "--model").as_deref(), Some("sonnet"));
        assert_eq!(after(&out, "--effort").as_deref(), Some("high"));
    }

    #[test]
    fn flags_already_present_are_never_overridden_or_doubled() {
        let meta = meta_with("claude", Some(json!({"model": "sonnet", "effort": "low"})));
        let args = s(&["--model", "opus", "--effort", "max"]);
        assert_eq!(with_runtime_flags(&meta, args.clone()), args);
    }

    #[test]
    fn a_model_flag_without_an_effort_still_gets_the_runtimes_effort() {
        let meta = meta_with("claude", Some(json!({"model": "sonnet", "effort": "low"})));
        let out = with_runtime_flags(&meta, s(&["--model", "opus"]));
        assert_eq!(after(&out, "--model").as_deref(), Some("opus"));
        assert_eq!(after(&out, "--effort").as_deref(), Some("low"));
    }

    #[test]
    fn haiku_gets_no_effort_whether_it_comes_from_the_args_or_the_runtime() {
        let from_args = with_runtime_flags(&meta_with("claude", None), s(&["--model", "haiku"]));
        assert!(!from_args.iter().any(|a| a == "--effort"), "{from_args:?}");
        let from_runtime = with_runtime_flags(
            &meta_with("claude", Some(json!({"model": "haiku"}))),
            s(&["-p"]),
        );
        assert!(
            !from_runtime.iter().any(|a| a == "--effort"),
            "{from_runtime:?}"
        );
        assert_eq!(after(&from_runtime, "--model").as_deref(), Some("haiku"));
    }

    #[test]
    fn it_is_idempotent() {
        let meta = meta_with("claude", Some(json!({"model": "opus", "effort": "max"})));
        let once = with_runtime_flags(&meta, s(&["--permission-mode", "default"]));
        assert_eq!(with_runtime_flags(&meta, once.clone()), once);
    }

    #[test]
    fn codex_gets_its_model_before_the_stdin_marker() {
        let meta = meta_with("codex", Some(json!({"model": "gpt-5.4"})));
        let out = with_runtime_flags(&meta, s(&["exec", "--json", "-"]));
        assert_eq!(out, s(&["exec", "--json", "--model", "gpt-5.4", "-"]));
    }

    #[test]
    fn codex_keeps_its_stdin_marker_last_even_when_flags_sit_after_it() {
        let meta = meta_with("codex", Some(json!({"model": "gpt-5.4"})));
        let out = with_runtime_flags(&meta, s(&["exec", "--json", "-", "--add-dir", "/tmp"]));
        assert_eq!(
            out,
            s(&[
                "exec",
                "--json",
                "--add-dir",
                "/tmp",
                "--model",
                "gpt-5.4",
                "-"
            ])
        );
    }

    #[test]
    fn a_claude_model_stored_on_a_codex_pane_never_reaches_codex() {
        for stale in ["opus", "sonnet", "haiku", "claude-sonnet-5-5"] {
            let meta = meta_with("codex", Some(json!({ "model": stale })));
            // No account list in tests: the CLI picks, so no `--model` at all.
            let out = with_runtime_flags(&meta, s(&["exec", "-"]));
            assert_eq!(out, s(&["exec", "-"]), "{stale}");
            let listed = s(&["gpt-6-astra"]);
            let out = with_runtime_flags_listed(&meta, s(&["exec", "-"]), &listed);
            assert_eq!(after(&out, "--model").as_deref(), Some("gpt-6-astra"), "{stale}");
        }
    }

    /// Codex's accounts list their own models (SPEC_CODEX_OAUTH_IN_CONNECTORS_AND_EMAIL_LABELS_2026_10_22.md §4):
    /// a pane srv opens starts on the first of them, and a stored model none
    /// lists is replaced by it rather than failing every turn.
    #[test]
    fn a_codex_pane_starts_on_and_keeps_to_what_its_accounts_list() {
        let listed = s(&["gpt-7-nova", "gpt-6-astra"]);
        assert_eq!(launch_default_model("codex", &listed).as_deref(), Some("gpt-7-nova"));
        assert_eq!(launch_default_model("codex", &[]).as_deref(), Some(""), "no list yet: none, the CLI picks");
        assert_eq!(seed_launch("codex", s(&["exec", "-"]), "").cli_args, s(&["exec", "-"]));
        assert_eq!(launch_default_model("aider", &listed), None, "a provider the menu doesn't wire");

        let run = |model: &str| {
            let meta = meta_with("codex", Some(json!({ "model": model })));
            after(&with_runtime_flags_listed(&meta, s(&["exec", "-"]), &listed), "--model")
        };
        assert_eq!(run("gpt-6-astra").as_deref(), Some("gpt-6-astra"), "a listed pick is kept");
        assert_eq!(run("gpt-5.5").as_deref(), Some("gpt-7-nova"), "a retired one is replaced");

        // Already in the stored argv (an older pane): replaced too, once, and
        // the stdin marker stays last; but the definition's own model is kept.
        let mut meta = meta_with("codex", Some(json!({ "model": "gpt-5.5" })));
        let out = with_runtime_flags_listed(&meta, s(&["exec", "--model", "gpt-5.5", "-"]), &listed);
        assert_eq!(out, s(&["exec", "--model", "gpt-7-nova", "-"]));
        meta.insert("agent:provider_flags".to_string(), json!("--model gpt-5.5"));
        let out = with_runtime_flags_listed(&meta, s(&["exec", "-", "--model", "gpt-5.5"]), &listed);
        assert_eq!(after(&out, "--model").as_deref(), Some("gpt-5.5"), "the definition's choice");
    }

    #[test]
    fn a_pane_recorded_under_a_legacy_provider_alias_is_still_filled() {
        // ReAgent P1 on #4116: `agentProvider` is the definition's provider as typed.
        for alias in ["claude-code", "claude_code"] {
            let meta = meta_with(alias, Some(json!({"model": "opus", "effort": "max"})));
            let out = with_runtime_flags(&meta, s(&["--permission-mode", "default"]));
            assert_eq!(after(&out, "--model").as_deref(), Some("opus"), "{alias}");
            assert_eq!(after(&out, "--effort").as_deref(), Some("max"), "{alias}");
        }
        let meta = meta_with("codex-cli", Some(json!({"model": "gpt-5.4"})));
        assert_eq!(
            with_runtime_flags(&meta, s(&["exec", "--json", "-"])),
            s(&["exec", "--json", "--model", "gpt-5.4", "-"])
        );
    }

    #[test]
    fn it_leaves_alone_what_it_cannot_judge() {
        // not wired, unknown, no provider recorded, and an empty argv
        for provider in ["gemini", "kimi", "mystery", ""] {
            let args = s(&["--yolo"]);
            assert_eq!(
                with_runtime_flags(&meta_with(provider, None), args.clone()),
                args,
                "{provider:?}"
            );
        }
        assert!(with_runtime_flags(&meta_with("claude", None), vec![]).is_empty());
    }

    fn endpoint_meta(env: Value) -> MetaMapType {
        let mut m = meta_with("claude", Some(json!({"model": "sonnet", "effort": "high", "permissionMode": "bypass"})));
        m.insert("cmd:env".to_string(), env);
        m
    }

    #[test]
    fn an_agent_on_a_custom_server_asks_it_for_its_own_model_not_a_claude_one() {
        let meta = endpoint_meta(json!({"ANTHROPIC_BASE_URL": "http://192.0.2.68:11434", "ANTHROPIC_MODEL": "flint:40b-a2b"}));
        // srv's own default (`--model claude-sonnet-5-5 --effort high`) is already in the stored argv.
        let args = ss(&["--print", "--model", "claude-sonnet-5-5", "--effort", "high", "--resume", "sid"]);
        let out = with_runtime_flags_listed(&meta, args, &[]);
        assert_eq!(out, ss(&["--print", "--resume", "sid", "--model", "flint:40b-a2b"]));
        // Idempotent: a second pass changes nothing.
        assert_eq!(with_runtime_flags_listed(&meta, out.clone(), &[]), out);
    }

    #[test]
    fn with_no_model_named_the_tiers_alias_is_used_and_anthropic_itself_is_left_alone() {
        let tier = endpoint_meta(json!({"ANTHROPIC_BASE_URL": "http://localhost:11434", "ANTHROPIC_DEFAULT_SONNET_MODEL": "qwen3-coder:30b"}));
        assert_eq!(endpoint_model(&tier).as_deref(), Some("sonnet"));
        let none = endpoint_meta(json!({"ANTHROPIC_BASE_URL": "http://localhost:11434"}));
        assert_eq!(endpoint_model(&none), None);
        let anthropic = endpoint_meta(json!({"ANTHROPIC_BASE_URL": "https://api.anthropic.com", "ANTHROPIC_MODEL": "claude-opus-5-5"}));
        assert_eq!(endpoint_model(&anthropic), None);
        let out = with_runtime_flags_listed(&anthropic, ss(&["--print"]), &[]);
        assert!(out.contains(&"--model".to_string()) && !out.contains(&"claude-opus-5-5".to_string()), "{out:?}");
    }

    #[test]
    fn the_endpoint_names_are_read_in_any_case() {
        let meta = endpoint_meta(json!({"anthropic_base_url": "http://localhost:11434", "Anthropic_Model": "flint:40b-a2b"}));
        assert_eq!(endpoint_model(&meta).as_deref(), Some("flint:40b-a2b"));
        let both = endpoint_meta(json!({"ANTHROPIC_BASE_URL": "https://api.anthropic.com", "anthropic_base_url": "http://localhost:11434", "ANTHROPIC_MODEL": "m"}));
        assert_eq!(endpoint_model(&both).as_deref(), Some("m"), "a spelling that is not Anthropic's decides");
    }

    #[test]
    fn an_agent_with_no_endpoint_keeps_the_model_flags_it_has() {
        let meta = meta_with("claude", Some(json!({"model": "sonnet", "effort": "high", "permissionMode": "bypass"})));
        let args = ss(&["--print", "--model", "opus", "--effort", "max"]);
        assert_eq!(with_runtime_flags_listed(&meta, args.clone(), &[]), args);
    }

    #[test]
    fn the_event_names_the_model_of_the_running_process_last_reply_and_nothing_before_it() {
        let block = format!("rt-{}", uuid::Uuid::new_v4());
        assert_eq!(observed_model(&block, true), None, "no reply yet");
        crate::backend::context_reading::observe_claude_frame(
            &block,
            &serde_json::json!({"type": "assistant", "message": {"id": "m1", "model": "claude-fable-5-2",
                "usage": {"input_tokens": 2, "cache_creation_input_tokens": 1000, "cache_read_input_tokens": 99_000}}}),
        );
        assert_eq!(observed_model(&block, true).as_deref(), Some("claude-fable-5-2"));
        assert_eq!(observed_model(&block, false), None, "nothing runs: nothing is said");
        crate::backend::context_reading::drop_model_other_than(&block, "sonnet");
        assert_eq!(observed_model(&block, true), None, "a process started on another model has not replied yet");
        crate::backend::context_reading::forget(&block);
    }

    #[test]
    fn a_container_agents_event_names_only_the_model_of_its_last_reply() {
        let event = container_reply_event("blk", Some("claude-fable-5-2".to_string()));
        assert!(!event.running, "no process to describe: each turn is its own exec");
        assert_eq!(event.observed_model.as_deref(), Some("claude-fable-5-2"));
        assert_eq!(event.model, None);
        assert_eq!(container_reply_event("blk", None).observed_model, None);
    }

    #[test]
    fn a_container_agents_reply_model_is_said_when_it_changes_and_not_again_until_it_does() {
        let block = format!("ct-{}", uuid::Uuid::new_v4());
        let broker = crate::backend::mps::Broker::new();
        publish_container_reply(&broker, &block);
        assert!(crate::backend::agent_runtime_latest::get(&block).is_none(), "nothing to say before a reply");
        crate::backend::context_reading::observe_claude_frame(
            &block,
            &serde_json::json!({"type": "assistant", "message": {"id": "m1", "model": "claude-fable-5-2",
                "usage": {"input_tokens": 2, "cache_creation_input_tokens": 1000, "cache_read_input_tokens": 99_000}}}),
        );
        publish_container_reply(&broker, &block);
        let said = crate::backend::agent_runtime_latest::get(&block).unwrap();
        assert_eq!(said.observed_model.as_deref(), Some("claude-fable-5-2"));
        assert!(!said.running);
        // A turn started on another model drops that reply: the pane is told it has none yet.
        crate::backend::context_reading::drop_model_other_than(&block, "sonnet");
        publish_container_reply(&broker, &block);
        assert_eq!(crate::backend::agent_runtime_latest::get(&block).unwrap().observed_model, None);
        crate::backend::context_reading::forget(&block);
        crate::backend::agent_runtime_latest::forget(&block);
    }
}
