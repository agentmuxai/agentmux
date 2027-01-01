// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! How full each agent's context is, as srv sees it
//! (`docs/specs/SPEC_AGENT_SELF_COMPACTION_2026_10_23.md` §3.2), for
//! `Agents context`, the self-compact rate limit and the turn-end hint.
//!
//! Claude: the main agent's per-call usage from `message_start` and `assistant`
//! frames (input + cache creation + cache read), as the pane's own meter reads
//! it (`frontend/app/view/agent/main-agent-usage.ts`); subagent frames carry a
//! `parent_tool_use_id` and are skipped. The window and the auto-compact point
//! come from the CLI's `get_context_usage` answer. Codex: the reading srv takes
//! from its session file after each turn (`subprocess/codex_context.rs`).

use std::collections::HashMap;
use std::sync::{Arc, LazyLock, OnceLock};

use serde::Serialize;
use serde_json::Value;

use crate::backend::usage_of::{CallKind, Source};

/// `agent:compacthints`: the turn-end hint (§3.5), on unless `false`.
pub const SETTING_HINTS: &str = "agent:compacthints";
/// `agent:compacthintat`: the context size, in tokens, from which the hint
/// suggests compacting.
pub const SETTING_HINT_AT: &str = "agent:compacthintat";
pub const DEFAULT_HINT_AT: u64 = 400000; // plain digits: settings-defaults.test.ts reads it
/// `agent:compactbackstopat`: the context size, in tokens, over which srv itself compacts a container agent between
/// turns (`compact_backstop`), because it ignored the hint. 0 turns it off.
pub const SETTING_BACKSTOP_AT: &str = "agent:compactbackstopat";
pub const DEFAULT_BACKSTOP_AT: u64 = 600000; // plain digits, as above
/// `agent:freshhintat`: from this many tokens, a turn that finished a task
/// suggests a fresh session instead.
pub const SETTING_FRESH_HINT_AT: &str = "agent:freshhintat";
pub const DEFAULT_FRESH_HINT_AT: u64 = 150000; // plain digits, as above
/// Below this the hint never fires, and it fires again only after the context
/// has dropped below it.
const HINT_REARM_BELOW: u64 = 250_000;
/// The key the turn-end hint is held under (`reactive::held_notes`).
pub const HINT_NOTE_KEY: &str = "compact-hint";
/// No self-compaction this soon after the last one, in calls or in time: also
/// what stops a compact, catch-up, compact loop.
pub const MIN_CALLS_BETWEEN: u64 = 50;
pub const MIN_MS_BETWEEN: u64 = 10 * 60 * 1000;
/// The least an ACP context must hold for a fall to less than half of it to be read as the harness's own compaction:
/// a short conversation's figure can halve for other reasons.
const OWN_COMPACTION_FROM: u64 = 50_000;

/// One pane's reading.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct ContextReading {
    pub model: Option<String>,
    /// Tokens in context at the last main-agent call.
    pub tokens: Option<u64>,
    pub window: Option<u64>,
    /// The window the route catalog gives the model of a route agent, when the model is one of a route's. The harness
    /// assumes 200K for a model id it does not know, so its own figure (`window`) is not the one to size the hint by.
    #[serde(skip)]
    pub catalog_window: Option<u64>,
    /// Where the CLI compacts on its own, when it said.
    pub auto_compact_at: Option<u64>,
    /// A compaction is running now.
    pub compacting: bool,
    /// Main-agent API calls since the last compaction (or since srv started).
    pub calls_since_compaction: u64,
    /// The reading comes from an ACP harness's `usage_update`, which is not one per model call.
    #[serde(skip)]
    pub from_acp: bool,
    /// When the last compaction finished (unix ms).
    pub last_compaction_ms: Option<u64>,
    /// Compactions finished since this pane's reading began (kept in memory, as the rest is).
    pub compactions: u64,
    /// When the tokens were last read (unix ms).
    pub observed_ms: Option<u64>,
    /// When the agent last asked to compact itself (unix ms).
    #[serde(skip)]
    pub last_self_compact_ms: Option<u64>,
    /// A self-compaction is waiting for the turn to end.
    #[serde(skip)]
    pub compact_scheduled: bool,
    /// The hint fired and the context hasn't dropped below the re-arm point.
    #[serde(skip)]
    pub hinted: bool,
    /// This turn finished a Kanban task (`Tasks complete` or `submit`).
    #[serde(skip)]
    pub task_boundary: bool,
    /// The next spawn is an `Agents fresh` one: it starts on the handoff alone,
    /// without the continuation packet (which says "continue as if uninterrupted").
    #[serde(skip)]
    pub fresh_by_choice: bool,
    #[serde(skip)]
    last_message_id: Option<String>,
    /// An ACP agent's compaction in progress: see [`begin_acp_compaction`].
    #[serde(skip)]
    acp_compaction: Option<AcpCompaction>,
    /// Whether the harness's announced commands include `compact`. `None` until it announces them.
    #[serde(skip)]
    acp_offers_compact: Option<bool>,
    /// An automatic `/compact` was sent for this stay at or above `agent:compactat`. A later look under that point clears it.
    #[serde(skip)]
    acp_auto_sent: bool,
}

/// What an ACP agent's context held when AgentMux sent it `/compact`, and whether the turn that carried it has ended.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct AcpCompaction {
    before: u64,
    /// The id of the `/compact` prompt, once it is written: only that prompt's end ends the compaction, not the end of
    /// the turn before it that resolves in the gap between the two.
    carrier: Option<u64>,
    turn_over: bool,
}

impl ContextReading {
    /// The window to judge the context by: the route catalog's for a route agent, else what the harness reported.
    pub fn window_in_use(&self) -> Option<u64> {
        self.catalog_window.or(self.window)
    }
}

static BY_BLOCK: LazyLock<parking_lot::Mutex<HashMap<String, ContextReading>>> = LazyLock::new(Default::default);
static CONFIG: OnceLock<Arc<crate::backend::wconfig::ConfigState>> = OnceLock::new();

/// Attach the live settings (bootstrap), so the hint's settings can be read.
pub fn install_config(config: Arc<crate::backend::wconfig::ConfigState>) {
    // The account usage notices read their thresholds from the same live settings.
    crate::backend::agy_vertex::install_config(Arc::clone(&config));
    crate::backend::agy_vertex::spend::install_config(Arc::clone(&config));
    crate::backend::account_usage::install_config(Arc::clone(&config));
    let _ = CONFIG.set(config);
}

fn hints_on() -> bool {
    CONFIG.get().and_then(|c| c.extra_bool(SETTING_HINTS)).unwrap_or(true)
}

fn hint_at() -> u64 {
    CONFIG.get().and_then(|c| c.extra_u64(SETTING_HINT_AT)).unwrap_or(DEFAULT_HINT_AT)
}

/// The size over which srv compacts a container agent itself, or `None` when the setting is 0 (off).
pub fn backstop_at() -> Option<u64> {
    Some(CONFIG.get().and_then(|c| c.extra_u64(SETTING_BACKSTOP_AT)).unwrap_or(DEFAULT_BACKSTOP_AT)).filter(|at| *at > 0)
}

/// Told when a container agent's turn has ended well, so the compaction backstop can look at its context. A container
/// has no per-response event of its own, as a route agent's spend watcher gives one.
pub type TurnEndObserver = Box<dyn Fn(&str) + Send + Sync>;
static TURN_END_OBSERVER: OnceLock<TurnEndObserver> = OnceLock::new();

/// Register what [`container_turn_ended`] tells (bootstrap, once).
pub fn observe_container_turn_ends(observer: TurnEndObserver) {
    let _ = TURN_END_OBSERVER.set(observer);
}

/// A container agent's turn has ended well.
pub fn container_turn_ended(block_id: &str) {
    if let Some(observer) = TURN_END_OBSERVER.get() {
        observer(block_id);
    }
}

fn fresh_hint_at() -> u64 {
    CONFIG.get().and_then(|c| c.extra_u64(SETTING_FRESH_HINT_AT)).unwrap_or(DEFAULT_FRESH_HINT_AT)
}

fn with<R>(block_id: &str, f: impl FnOnce(&mut ContextReading) -> R) -> R {
    f(BY_BLOCK.lock().entry(block_id.to_string()).or_default())
}

/// `block_id`'s reading now.
pub fn get(block_id: &str) -> Option<ContextReading> {
    BY_BLOCK.lock().get(block_id).cloned()
}

/// Tokens in `block_id`'s context at its last reading, or 0 when there is none: for log lines, so what a compaction
/// or a note about one cost can be counted from the logs.
pub fn tokens_now(block_id: &str) -> u64 {
    BY_BLOCK.lock().get(block_id).and_then(|r| r.tokens).unwrap_or(0)
}

/// A harness was asked for a new conversation in this pane: what the old one held says nothing about it, so its first,
/// small reading is not taken for a compaction.
pub fn new_session(block_id: &str) {
    if let Some(r) = BY_BLOCK.lock().get_mut(block_id) {
        r.tokens = None;
        r.hinted = false;
        r.acp_auto_sent = false;
    }
    crate::backend::reactive::held_notes::forget_key(block_id, HINT_NOTE_KEY);
}

/// A process was started on `model`: a reply from another model, seen before it, says nothing about it. Its model is dropped
/// until the first reply of the new process names its own; the rest of the reading (the conversation's size) stands.
pub fn drop_model_other_than(block_id: &str, model: &str) {
    if let Some(r) = BY_BLOCK.lock().get_mut(block_id) {
        if r.model.as_deref().is_some_and(|seen| !crate::backend::model_label::same_model(seen, model)) {
            r.model = None;
        }
    }
}

/// Forget `block_id` (its pane closed).
pub fn forget(block_id: &str) {
    BY_BLOCK.lock().remove(block_id);
}

/// Take one Claude stream frame into `block_id`'s reading; frames that say
/// nothing about context are ignored.
pub fn observe_claude_frame(block_id: &str, frame: &Value) {
    let kind = frame.get("type").and_then(Value::as_str);
    if kind == Some("system") {
        match frame.get("subtype").and_then(Value::as_str) {
            Some("compact_boundary") => {
                with(block_id, |r| {
                    r.compacting = false;
                    r.calls_since_compaction = 0;
                    r.last_compaction_ms = Some(agentmux_common::time::now_ms_u64());
                    r.compactions += 1;
                    r.tokens = None;
                });
                // A held hint about the old size is stale now.
                crate::backend::reactive::held_notes::forget_key(block_id, HINT_NOTE_KEY);
            }
            Some("status") => {
                let compacting = frame.get("status").and_then(Value::as_str) == Some("compacting");
                with(block_id, |r| r.compacting = compacting);
            }
            _ => {}
        }
        return;
    }
    // The one reading of a call's usage (`usage_of`); a subagent's call has its own context, often its own model.
    let Some(call) = crate::backend::usage_of::usage_of_value(frame) else { return };
    if call.source != Source::Claude || call.kind == CallKind::Subagent {
        return;
    }
    let tokens = call.buckets.prompt();
    if tokens == 0 {
        return;
    }
    let (id, model) = (call.message_id, call.model);
    with(block_id, |r| {
        // One call is reported by its message_start and its assistant frames:
        // count it once.
        if id.is_none() || id != r.last_message_id {
            r.calls_since_compaction += 1;
        }
        r.last_message_id = id;
        r.tokens = Some(tokens);
        r.observed_ms = Some(agentmux_common::time::now_ms_u64());
        if model.is_some() {
            r.catalog_window = model.as_deref().and_then(crate::backend::model_gateway::catalog::window_of_model);
            r.model = model;
        }
        // A route agent's hint is sized by its catalog window, so it is re-armed below that window's share, not the fixed one.
        let rearm_below = if r.catalog_window.is_some() { window_scaled(r.window_in_use(), hint_at(), fresh_hint_at()).2 } else { HINT_REARM_BELOW };
        if tokens < rearm_below {
            r.hinted = false;
        }
    });
}

/// The CLI's `get_context_usage` answer for `block_id`.
pub fn set_auto_compact(block_id: &str, auto_compact_at: Option<u64>, window: Option<u64>) {
    with(block_id, |r| {
        r.auto_compact_at = auto_compact_at;
        if window.is_some() {
            r.window = window;
        }
    });
}

/// A Codex turn's reading, from its session file.
pub fn observe_codex(block_id: &str, tokens: u64, window: Option<u64>, model: Option<String>) {
    with(block_id, |r| {
        r.calls_since_compaction += 1;
        r.tokens = Some(tokens);
        r.window = window.or(r.window);
        if model.is_some() {
            r.model = model;
        }
        if tokens < HINT_REARM_BELOW {
            r.hinted = false;
        }
        // A Codex turn gets no turn-end note; its boundary ends with the turn.
        r.task_boundary = false;
    });
}

/// A turn ended without giving its turn-end hint (an error result).
pub fn clear_task_boundary(block_id: &str) {
    with(block_id, |r| r.task_boundary = false);
}

/// What the §3.5 rule says for a reading: `fresh` from `fresh_at` tokens
/// when this turn finished a task, else `compact` from `hint_at` tokens;
/// otherwise `none`.
pub fn hint_of(r: &ContextReading, hint_at: u64, fresh_at: u64, now_ms: u64) -> &'static str {
    hint_of_at(r, (hint_at, fresh_at, HINT_REARM_BELOW), now_ms)
}

/// [`hint_of`] with the three sizes given: the compact hint's, the fresh hint's and the re-arm point.
fn hint_of_at(r: &ContextReading, (hint_at, fresh_at, rearm_below): (u64, u64, u64), now_ms: u64) -> &'static str {
    let Some(tokens) = r.tokens else { return "none" };
    if r.compacting || r.compact_scheduled || refusal_reason(r, now_ms).is_some() {
        return "none";
    }
    if r.task_boundary && tokens >= fresh_at {
        return "fresh";
    }
    if tokens < rearm_below || tokens < hint_at {
        return "none";
    }
    "compact"
}

/// The hint's sizes for a harness whose window is `window`: the settings' sizes assume a 1M window, so a smaller one
/// gets them as shares of it (compact hint from 40%, fresh hint from 15%, re-arm below 25%) when those are lower.
pub fn window_scaled(window: Option<u64>, hint_at: u64, fresh_at: u64) -> (u64, u64, u64) {
    match window.filter(|w| *w > 0) {
        Some(w) => (hint_at.min(w / 100 * 40), fresh_at.min(w / 100 * 15), HINT_REARM_BELOW.min(w / 100 * 25)),
        None => (hint_at, fresh_at, HINT_REARM_BELOW),
    }
}

/// What a turn-end hint is worked out and worded for: the kind of agent it goes to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HintFor {
    /// The agent can start a fresh session (`Agents fresh`).
    pub fresh_allowed: bool,
    /// The sizes are shares of the harness's window (an ACP harness) and not the settings' own.
    pub window_scaled: bool,
    /// The agent can compact (`Agents compact`); when it can't, the note names `Agents fresh` alone.
    pub compact_offered: bool,
}

impl HintFor {
    /// A Claude or Codex agent: the settings' sizes, both actions.
    pub const NATIVE: Self = Self { fresh_allowed: true, window_scaled: false, compact_offered: true };

    /// An ACP harness, which compacts only when it announced a compaction command.
    pub fn acp(compact_offered: bool) -> Self {
        Self { fresh_allowed: true, window_scaled: true, compact_offered }
    }
}

/// The hint for `block_id` now, by the live settings (`none` when they're off).
pub fn hint(block_id: &str) -> &'static str {
    hint_for(block_id, HintFor::NATIVE)
}

/// [`hint`] for an agent of `kind`: one that may not be able to start a fresh session has a finished task count for
/// nothing, so only the compact hint can come.
pub fn hint_for(block_id: &str, kind: HintFor) -> &'static str {
    if !hints_on() {
        return "none";
    }
    get(block_id).map_or("none", |mut r| {
        r.task_boundary &= kind.fresh_allowed;
        let scaled = kind.window_scaled || r.catalog_window.is_some();
        let sizes = if scaled { window_scaled(r.window_in_use(), hint_at(), fresh_hint_at()) } else { (hint_at(), fresh_hint_at(), HINT_REARM_BELOW) };
        hint_of_at(&r, sizes, agentmux_common::time::now_ms_u64())
    })
}

/// Why a self-compaction (or a fresh session) can't be scheduled now, or `None`, saying when it will be allowed. The count
/// of calls does not stop an ACP agent whose context is already past its fresh-start point: a harness's updates are not one
/// per model call and its context may grow far in few of them, and it may have no compaction to shed it with. The ten
/// minutes between two always hold: they are what stops a compact, catch-up, compact loop.
pub fn refusal_reason(r: &ContextReading, now_ms: u64) -> Option<String> {
    if r.compact_scheduled {
        return Some("already scheduled".to_string());
    }
    if r.compacting {
        return Some("already compacting".to_string());
    }
    let left = |t: Option<u64>| t.map_or(0, |t| MIN_MS_BETWEEN.saturating_sub(now_ms.saturating_sub(t)));
    let wait_ms = left(r.last_self_compact_ms).max(left(r.last_compaction_ms));
    if wait_ms > 0 {
        return Some(format!("too soon: the last compaction was under 10 minutes ago; allowed again in {} min", wait_ms.div_ceil(60_000)));
    }
    if r.last_compaction_ms.is_none() || r.calls_since_compaction >= MIN_CALLS_BETWEEN {
        return None;
    }
    let open_at = r.from_acp.then(|| window_scaled(r.window, hint_at(), fresh_hint_at()).1);
    if open_at.is_some_and(|at| r.tokens.unwrap_or(0) >= at) {
        return None;
    }
    let calls = format!("allowed after {} more calls", MIN_CALLS_BETWEEN - r.calls_since_compaction);
    Some(match open_at {
        Some(at) => format!("too soon: fewer than {MIN_CALLS_BETWEEN} calls since the last compaction; {calls}, or once your context reaches {}K tokens", at / 1000),
        None => format!("too soon: fewer than {MIN_CALLS_BETWEEN} calls since the last compaction; {calls}"),
    })
}

/// Mark a self-compaction scheduled for `block_id`, unless it can't be:
/// `Err(reason)`.
pub fn schedule_compact(block_id: &str, now_ms: u64) -> Result<(), String> {
    with(block_id, |r| {
        if let Some(why) = refusal_reason(r, now_ms) {
            return Err(why);
        }
        r.compact_scheduled = true;
        Ok(())
    })
}

/// `block_id`'s agent finished a task in this turn.
pub fn note_task_boundary(block_id: &str) {
    with(block_id, |r| r.task_boundary = true);
}

/// The next spawn of `block_id` is the agent's own `Agents fresh`.
pub fn mark_fresh_by_choice(block_id: &str) {
    with(block_id, |r| r.fresh_by_choice = true);
}

/// Whether this spawn is an `Agents fresh` one; read once, by the spawn.
pub fn take_fresh_by_choice(block_id: &str) -> bool {
    with(block_id, |r| std::mem::take(&mut r.fresh_by_choice))
}

/// The scheduled fresh session was started (`sent`), or given up: one that
/// started counts toward the rate limit and starts the reading over.
pub fn fresh_sent(block_id: &str, sent: bool) {
    with(block_id, |r| {
        r.compact_scheduled = false;
        r.acp_auto_sent = false;
        // A start that went leaves its flag for the spawn to read: the handoff
        // may only have been queued behind a spawn that hasn't reached it yet.
        if !sent {
            r.fresh_by_choice = false;
        }
        if sent {
            let now = agentmux_common::time::now_ms_u64();
            r.last_self_compact_ms = Some(now);
            r.last_compaction_ms = Some(now);
            r.calls_since_compaction = 0;
            r.tokens = None;
            r.hinted = false;
        }
    });
}

/// The scheduled self-compaction was sent (`sent`), or given up or refused by
/// the controller: only one that went counts toward the rate limit.
pub fn compact_sent(block_id: &str, sent: bool) {
    with(block_id, |r| {
        r.compact_scheduled = false;
        if sent {
            r.last_self_compact_ms = Some(agentmux_common::time::now_ms_u64());
        }
    });
}

/// Says in the log why a turn that ended with a large (or unread) context gave no compaction hint, so "why did this agent
/// never get the note" can be answered from the log. Nothing is logged for a context below the hint's size or with the
/// hints off.
fn log_withheld(block_id: &str, r: &ContextReading, verdict: &str) {
    if !hints_on() {
        return;
    }
    let Some(tokens) = r.tokens else {
        tracing::info!(block_id, "compaction hint withheld: no reading of this agent's context");
        return;
    };
    if tokens < hint_at() {
        return;
    }
    let why: String = if verdict == "compact" && r.hinted {
        "the hint was already given for this climb".into()
    } else if r.compacting {
        "a compaction is marked as running".into()
    } else if r.compact_scheduled {
        "a compaction is waiting to be sent".into()
    } else {
        refusal_reason(r, agentmux_common::time::now_ms_u64()).unwrap_or_else(|| "below the re-arm size".into())
    };
    tracing::info!(block_id, tokens, why = %why, "compaction hint withheld");
}

/// At the end of a turn: the hint's note text when it's due. A compact hint
/// is marked given, so it isn't repeated before the context drops and crosses
/// again; a fresh hint belongs to the task that just finished, comes with each
/// one and leaves the compact hint's mark alone. A task boundary counts for
/// the turn it happened in only.
pub fn take_turn_end_hint(block_id: &str) -> Option<String> {
    take_turn_end_hint_for(block_id, true)
}

/// [`take_turn_end_hint`] for an agent that can't start a fresh session when `fresh_allowed` is false
/// (`Agents fresh` is refused in a container): it is never told to, and gets the compact wording alone.
pub fn take_turn_end_hint_for(block_id: &str, fresh_allowed: bool) -> Option<String> {
    take_hint_for_kind(block_id, HintFor { fresh_allowed, ..HintFor::NATIVE })
}

/// [`take_turn_end_hint_for`] for an agent of any `kind`.
pub fn take_hint_for_kind(block_id: &str, kind: HintFor) -> Option<String> {
    let verdict = hint_for(block_id, kind);
    with(block_id, |r| {
        r.task_boundary = false;
        if verdict == "none" || (verdict == "compact" && r.hinted) {
            log_withheld(block_id, r, verdict);
            return None;
        }
        if verdict == "compact" {
            r.hinted = true;
        }
        let k = |n: u64| format!("{}K", n / 1000);
        let of = r.window_in_use().map(|w| format!(" of {}", k(w))).unwrap_or_default();
        let size = format!("Your context is {}{of} tokens.", k(r.tokens.unwrap_or(0)));
        Some(hint_text(&size, verdict, kind.compact_offered))
    })
}

/// The note: `size` says how full the context is, `verdict` is `fresh` or `compact`, and a harness that offers no compaction
/// is told `Agents fresh` alone, so it is never pointed at an action that would be refused.
fn hint_text(size: &str, verdict: &str, compact_offered: bool) -> String {
    match (verdict, compact_offered) {
        ("fresh", true) => format!(
            "[AgentMux] {size} You finished a task: if your next work is unrelated, start fresh with \
             Agents fresh and a handoff (task number, spec or file paths, open PRs, decisions, the next step); \
             if it continues this work, compact instead (Agents compact). Either runs when this turn ends."
        ),
        ("fresh", false) => format!(
            "[AgentMux] {size} You finished a task: if your next work is unrelated, start fresh with \
             Agents fresh and a handoff (task number, spec or file paths, open PRs, decisions, the next step); \
             it runs when this turn ends. Your harness has no compaction AgentMux can start."
        ),
        (_, true) => format!(
            "[AgentMux] {size} If your next work continues this task, compact now: \
             Agents compact, with a focus saying what to keep (PR and task numbers, files you're editing, \
             decisions, the next step); it runs when this turn ends."
        ),
        (_, false) => format!(
            "[AgentMux] {size} Your harness has no compaction AgentMux can start, so every call re-reads all of it: \
             at a good stopping point, start fresh with Agents fresh and a handoff (task number, spec or file paths, \
             open PRs, decisions, the next step); it runs when this turn ends."
        ),
    }
}

/// At the end of a turn that ended well: take the hint and hold it, so it rides the agent's next message.
/// The persistent controller's reader and a container's turn both end a turn this way; `fresh_allowed` is
/// whether the agent can start a fresh session.
pub fn hold_turn_end_hint(block_id: &str, fresh_allowed: bool) {
    hold_hint_for_kind(block_id, HintFor { fresh_allowed, ..HintFor::NATIVE });
}

/// [`hold_turn_end_hint`] for an agent of any `kind` (an ACP harness's turn end).
pub fn hold_hint_for_kind(block_id: &str, kind: HintFor) {
    if let Some(note) = take_hint_for_kind(block_id, kind) {
        crate::backend::reactive::held_notes::hold(block_id, HINT_NOTE_KEY, &note);
    }
}

/// The key the result of an ACP agent's compaction is held under.
pub const COMPACTION_NOTE_KEY: &str = "compaction-result";

/// The model an ACP harness says it runs (its `session/new` answer's config): kept as the pane's model, as a reply's would be.
pub fn observe_acp_model(block_id: &str, model: &str) {
    with(block_id, |r| r.model = Some(model.to_string()));
}

/// An ACP harness's `usage_update`: `used` tokens in the conversation of a `window`-token context. Each one is a call.
/// The first one after a compaction's turn is the size the compaction left, and says so in a note for the agent.
pub fn observe_acp(block_id: &str, used: u64, window: Option<u64>) {
    let (note, own) = with(block_id, |r| {
        // With none of ours in progress, a context that fell to under half is one the harness compacted by itself.
        let own = r.acp_compaction.is_none() && r.tokens.is_some_and(|before| before >= OWN_COMPACTION_FROM && used < before / 2);
        r.calls_since_compaction += 1;
        r.from_acp = true;
        r.tokens = Some(used);
        r.window = window.filter(|w| *w > 0).or(r.window);
        r.observed_ms = Some(agentmux_common::time::now_ms_u64());
        if used < window_scaled(r.window, hint_at(), fresh_hint_at()).2 {
            r.hinted = false;
        }
        if own {
            r.compactions += 1;
            r.last_compaction_ms = r.observed_ms;
            r.calls_since_compaction = 0;
        }
        (finish_acp_compaction(r), own)
    });
    if own {
        // A held hint about the old size is stale now.
        crate::backend::reactive::held_notes::forget_key(block_id, HINT_NOTE_KEY);
    }
    if let Some(note) = note {
        crate::backend::reactive::held_notes::forget_key(block_id, HINT_NOTE_KEY);
        crate::backend::reactive::held_notes::hold(block_id, COMPACTION_NOTE_KEY, &note);
    }
}

/// `/compact` is about to be sent to an ACP agent: remember the size it holds. The answer is the first `usage_update` after
/// the turn that carries it, because a reading during it may be of the summarizing call.
pub fn begin_acp_compaction(block_id: &str) {
    with(block_id, |r| {
        r.compacting = true;
        r.acp_compaction = Some(AcpCompaction { before: r.tokens.unwrap_or(0), carrier: None, turn_over: false });
    });
}

/// The `/compact` of a compaction begun for `block_id` was written to the harness as prompt `prompt_id`. A `/compact` nobody
/// begun (a person typed it) carries no compaction.
pub fn acp_compaction_carried_by(block_id: &str, prompt_id: u64) {
    with(block_id, |r| {
        if let Some(c) = r.acp_compaction.as_mut() {
            c.carrier = Some(prompt_id);
        }
    });
}

/// `/compact` could not be sent to an ACP agent.
pub fn cancel_acp_compaction(block_id: &str) {
    with(block_id, |r| {
        r.compacting = false;
        r.acp_compaction = None;
    });
}

/// The context fact, and the `Agents compact` refusal, when this harness cannot be compacted:
/// it announced no commands, or its list left `compact` out.
pub const ACP_NO_COMPACT: &str = "this harness can't be compacted by AgentMux; start fresh";

/// The harness announced its commands. `offers_compact` is whether `compact` is one of them.
pub fn note_acp_commands(block_id: &str, offers_compact: bool) {
    with(block_id, |r| r.acp_offers_compact = Some(offers_compact));
}

/// A new process has announced nothing yet: the previous process's answer does not apply to it.
pub fn forget_acp_commands(block_id: &str) {
    if let Some(r) = BY_BLOCK.lock().get_mut(block_id) {
        r.acp_offers_compact = None;
    }
}

/// The context-fact sentence when this harness cannot be compacted, else nothing.
pub fn acp_compact_note(r: &ContextReading) -> Option<&'static str> {
    (r.acp_offers_compact == Some(false)).then_some(ACP_NO_COMPACT)
}

/// Whether a clean turn's end should send one automatic `/compact`. `compact_at` of 0 sends nothing. A context under the
/// point clears the last send, so the next crossing can send again. A compaction already running or waiting for its
/// reading, or one the agent scheduled, is left to finish.
pub fn acp_auto_compact_due(block_id: &str, compact_at: u64) -> bool {
    if compact_at == 0 {
        return false;
    }
    with(block_id, |r| {
        let Some(tokens) = r.tokens else { return false };
        if tokens < compact_at {
            r.acp_auto_sent = false;
            return false;
        }
        !(r.acp_auto_sent || r.compacting || r.compact_scheduled || r.acp_compaction.is_some())
    })
}

/// The automatic `/compact` for this stay above the compact point was written to the harness.
pub fn mark_acp_auto_compact_sent(block_id: &str) {
    with(block_id, |r| r.acp_auto_sent = true);
}

/// The prompt `prompt_id` of an ACP agent ended, `ok` or by an error. When it is the one that carried the compaction:
/// `Some(note)` if it did not run (an error), else the compaction waits for the next reading of the size. Any other
/// prompt's end leaves the compaction alone.
pub fn acp_compaction_turn_ended(block_id: &str, prompt_id: u64, ok: bool) -> Option<String> {
    with(block_id, |r| {
        let carried = r.acp_compaction.as_mut().filter(|c| c.carrier == Some(prompt_id))?;
        r.compacting = false;
        if ok {
            carried.turn_over = true;
            return None;
        }
        r.acp_compaction = None;
        Some("[AgentMux] The compaction did not run: the harness answered with an error. Your context is unchanged.".to_string())
    })
}

/// A reading after a compaction's turn: the compaction is done. The note says what it left.
fn finish_acp_compaction(r: &mut ContextReading) -> Option<String> {
    if !r.acp_compaction.is_some_and(|c| c.turn_over) {
        return None;
    }
    let before = r.acp_compaction.take()?.before;
    r.compactions += 1;
    r.last_compaction_ms = Some(agentmux_common::time::now_ms_u64());
    r.calls_since_compaction = 0;
    let after = r.tokens.unwrap_or(0);
    let k = |n: u64| format!("{}K", n / 1000);
    Some(match before {
        0 => format!("[AgentMux] Compacted: your context is now {} tokens.", k(after)),
        // Under nine tenths of what it was: a few thousand tokens off a 400K context is no compaction.
        b if after.saturating_mul(10) < b.saturating_mul(9) => format!("[AgentMux] Compacted: {} to {} tokens.", k(b), k(after)),
        b => format!(
            "[AgentMux] The compaction ran, but your context is still {} tokens (it was {}): if your next work is unrelated, start fresh with Agents fresh and a handoff.",
            k(after),
            k(b)
        ),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn block() -> String {
        format!("ctx-{}", uuid::Uuid::new_v4())
    }

    fn call(id: &str, tokens: u64) -> Value {
        json!({"type": "assistant", "message": {"id": id, "model": "claude-opus-5-5",
               "usage": {"input_tokens": 2, "cache_creation_input_tokens": 1000, "cache_read_input_tokens": tokens - 1002}}})
    }

    #[test]
    fn a_process_started_on_another_model_drops_the_model_a_reply_before_it_named() {
        let b = block();
        observe_claude_frame(&b, &call("m1", 100_000));
        assert_eq!(get(&b).unwrap().model.as_deref(), Some("claude-opus-5-5"));
        drop_model_other_than(&b, "opus");
        assert_eq!(get(&b).unwrap().model.as_deref(), Some("claude-opus-5-5"), "the same model by its alias: kept");
        drop_model_other_than(&b, "sonnet");
        let r = get(&b).unwrap();
        assert_eq!((r.model, r.tokens), (None, Some(100_000)), "another model: its name goes, the conversation's size stays");
        observe_claude_frame(&b, &call("m2", 110_000));
        assert_eq!(get(&b).unwrap().model.as_deref(), Some("claude-opus-5-5"), "the next reply names its own");
        drop_model_other_than("no-such-block", "sonnet");
        forget(&b);
    }

    #[test]
    fn a_main_agent_call_is_read_once_and_a_subagents_is_not() {
        let b = block();
        observe_claude_frame(&b, &json!({"type": "stream_event", "event": {"type": "message_start", "message": {
            "id": "m1", "model": "claude-opus-5-5", "usage": {"input_tokens": 5, "cache_read_input_tokens": 99_995}}}}));
        observe_claude_frame(&b, &call("m1", 100_000));
        let r = get(&b).unwrap();
        assert_eq!((r.tokens, r.calls_since_compaction, r.model.as_deref()), (Some(100_000), 1, Some("claude-opus-5-5")));
        let mut sub = call("s1", 20_000);
        sub["parent_tool_use_id"] = json!("toolu_1");
        observe_claude_frame(&b, &sub);
        assert_eq!(get(&b).unwrap().tokens, Some(100_000), "the subagent's fill is ignored");
        observe_claude_frame(&b, &call("m2", 150_000));
        assert_eq!(get(&b).unwrap().calls_since_compaction, 2);
        forget(&b);
    }

    #[test]
    fn a_compaction_resets_the_count_and_the_status_frames_mark_it() {
        let b = block();
        observe_claude_frame(&b, &call("m1", 900_000));
        observe_claude_frame(&b, &json!({"type": "system", "subtype": "status", "status": "compacting"}));
        assert!(get(&b).unwrap().compacting);
        crate::backend::reactive::held_notes::hold(&b, HINT_NOTE_KEY, "[AgentMux] Your context is 900K");
        observe_claude_frame(&b, &json!({"type": "system", "subtype": "compact_boundary"}));
        let (sent, guard) = crate::backend::reactive::held_notes::attach(&b, "next");
        assert_eq!(sent, "next", "the hint about the old size is dropped");
        guard.delivered();
        let r = get(&b).unwrap();
        assert!(!r.compacting && r.calls_since_compaction == 0 && r.last_compaction_ms.is_some() && r.tokens.is_none());
        forget(&b);
    }

    #[test]
    fn each_compaction_is_counted_and_a_token_read_says_when_it_was_made() {
        let b = block();
        observe_claude_frame(&b, &call("m1", 100_000));
        let first = get(&b).unwrap();
        assert_eq!(first.compactions, 0, "nothing has compacted yet");
        assert!(first.observed_ms.is_some(), "a token read is stamped");
        observe_claude_frame(&b, &json!({"type": "system", "subtype": "compact_boundary"}));
        observe_claude_frame(&b, &call("m2", 20_000));
        observe_claude_frame(&b, &json!({"type": "system", "subtype": "compact_boundary"}));
        assert_eq!(get(&b).unwrap().compactions, 2);
        forget(&b);
        assert!(get(&b).is_none(), "forgotten with its pane");
    }

    fn reading(tokens: u64) -> ContextReading {
        ContextReading { tokens: Some(tokens), window: Some(1_000_000), ..Default::default() }
    }

    #[test]
    fn the_hint_fires_from_its_threshold_and_not_below_the_rearm_point() {
        assert_eq!(hint_of(&reading(399_999), 400_000, 150_000, 0), "none");
        assert_eq!(hint_of(&reading(400_000), 400_000, 150_000, 0), "compact");
        assert_eq!(hint_of(&reading(240_000), 100_000, 150_000, 0), "none", "never below 250K");
        assert_eq!(hint_of(&ContextReading { compact_scheduled: true, ..reading(500_000) }, 400_000, 150_000, 0), "none");
        assert_eq!(hint_of(&ContextReading { tokens: None, ..reading(0) }, 400_000, 150_000, 0), "none");
        // A finished task: fresh from its own, lower threshold.
        let done = |t| ContextReading { task_boundary: true, ..reading(t) };
        assert_eq!(hint_of(&done(149_999), 400_000, 150_000, 0), "none");
        assert_eq!(hint_of(&done(150_000), 400_000, 150_000, 0), "fresh");
        assert_eq!(hint_of(&done(500_000), 400_000, 150_000, 0), "fresh", "fresh wins over compact at a boundary");
    }

    #[test]
    fn a_self_compaction_is_rate_limited() {
        let now = 100 * MIN_MS_BETWEEN;
        let fresh = reading(500_000);
        assert_eq!(refusal_reason(&fresh, now), None, "no compaction yet");
        let just_compacted = ContextReading { last_compaction_ms: Some(now - 1000), calls_since_compaction: 80, ..fresh.clone() };
        assert!(refusal_reason(&just_compacted, now).unwrap().contains("10 minutes"));
        let few_calls = ContextReading { last_compaction_ms: Some(now - 2 * MIN_MS_BETWEEN), calls_since_compaction: 10, ..fresh.clone() };
        assert!(refusal_reason(&few_calls, now).unwrap().contains("50 calls"));
        let ok = ContextReading { last_compaction_ms: Some(now - 2 * MIN_MS_BETWEEN), calls_since_compaction: 50, ..fresh };
        assert_eq!(refusal_reason(&ok, now), None);
    }

    /// An ACP agent past its fresh-start point is not held by the count of calls: its updates are not one per model call and it
    /// may have no compaction to shed the context with. The refusal says when the way opens.
    #[test]
    fn an_acp_agent_past_its_fresh_point_is_not_held_by_the_call_count() {
        let now = 100 * MIN_MS_BETWEEN;
        let after = |tokens, from_acp, calls| ContextReading {
            last_compaction_ms: Some(now - 2 * MIN_MS_BETWEEN),
            calls_since_compaction: calls,
            from_acp,
            ..reading(tokens)
        };
        assert_eq!(refusal_reason(&after(300_000, true, 10), now), None, "300K on a 1M window is past 150K");
        let below = refusal_reason(&after(100_000, true, 10), now).unwrap();
        assert!(below.contains("40 more calls") && below.contains("150K tokens"), "{below}");
        let native = refusal_reason(&after(300_000, false, 10), now).unwrap();
        assert!(native.contains("40 more calls") && !native.contains("reaches"), "a Claude agent keeps the count: {native}");
        let recent = ContextReading { last_compaction_ms: Some(now - 4 * 60_000), ..after(300_000, true, 10) };
        assert!(refusal_reason(&recent, now).unwrap().contains("allowed again in 6 min"), "the ten minutes always hold");
    }

    #[test]
    fn scheduling_holds_one_request_until_it_is_sent() {
        let b = block();
        observe_claude_frame(&b, &call("m1", 500_000));
        assert_eq!(schedule_compact(&b, 1), Ok(()));
        assert_eq!(schedule_compact(&b, 2), Err("already scheduled".to_string()));
        compact_sent(&b, false);
        assert_eq!(schedule_compact(&b, 3), Ok(()), "one that never went doesn't count");
        compact_sent(&b, true);
        let now = agentmux_common::time::now_ms_u64();
        assert!(schedule_compact(&b, now).unwrap_err().contains("10 minutes"), "one that went does");
        forget(&b);
    }

    #[test]
    fn the_turn_end_hint_is_given_once_per_crossing() {
        let b = block();
        observe_claude_frame(&b, &call("m1", 512_000));
        set_auto_compact(&b, Some(600_000), Some(1_000_000));
        let note = take_turn_end_hint(&b).expect("due at 512K");
        assert!(note.starts_with("[AgentMux] Your context is 512K of 1000K tokens."), "{note}");
        assert_eq!(take_turn_end_hint(&b), None, "not again while it stays high");
        observe_claude_frame(&b, &call("m2", 60_000));
        observe_claude_frame(&b, &call("m3", 450_000));
        assert!(take_turn_end_hint(&b).is_some(), "again after dropping below 250K and crossing");
        forget(&b);
    }

    #[test]
    fn a_finished_task_hints_fresh_for_that_turn_only() {
        let b = block();
        observe_claude_frame(&b, &call("m1", 200_000));
        note_task_boundary(&b);
        let note = take_turn_end_hint(&b).expect("a task finished at 200K");
        assert!(note.contains("Agents fresh"), "{note}");
        assert!(!get(&b).unwrap().hinted, "a fresh hint doesn't use up the compact hint");
        note_task_boundary(&b);
        clear_task_boundary(&b);
        assert!(!get(&b).unwrap().task_boundary, "a failed turn leaves no boundary behind");
        note_task_boundary(&b);
        observe_codex(&b, 200_000, None, None);
        assert!(!get(&b).unwrap().task_boundary, "nor does a Codex turn");
        mark_fresh_by_choice(&b);
        assert!(take_fresh_by_choice(&b) && !take_fresh_by_choice(&b), "the spawn reads it once");
        assert!(!get(&b).unwrap().task_boundary, "the boundary is used up");
        mark_fresh_by_choice(&b);
        fresh_sent(&b, true);
        assert!(take_fresh_by_choice(&b), "a started fresh session keeps its flag for the spawn");
        let r = get(&b).unwrap();
        assert!(r.tokens.is_none() && r.calls_since_compaction == 0 && r.last_self_compact_ms.is_some());
        forget(&b);
    }

    /// A container agent can't start a fresh session, so a finished task never gives it the fresh note: it
    /// gets the compact note when its context is large, and nothing when it is not.
    #[test]
    fn an_agent_that_cannot_start_fresh_is_never_told_to() {
        let b = block();
        observe_claude_frame(&b, &call("m1", 200_000));
        note_task_boundary(&b);
        assert_eq!(take_turn_end_hint_for(&b, false), None, "a finished task at 200K: nothing, not the fresh note");
        assert!(!get(&b).unwrap().task_boundary, "and the boundary is used up for that turn");

        observe_claude_frame(&b, &call("m2", 500_000));
        note_task_boundary(&b);
        let note = take_turn_end_hint_for(&b, false).expect("due at 500K");
        assert!(note.contains("Agents compact") && !note.contains("Agents fresh"), "{note}");
        note_task_boundary(&b);
        assert_eq!(take_turn_end_hint_for(&b, false), None, "the compact hint is given once, finished task or not");
        observe_claude_frame(&b, &call("m3", 60_000));
        observe_claude_frame(&b, &call("m4", 450_000));
        assert!(take_turn_end_hint_for(&b, false).is_some(), "again after dropping below 250K and crossing");

        // A host agent is unchanged: the same finished task at 200K gives the fresh note.
        let host = block();
        observe_claude_frame(&host, &call("m1", 200_000));
        note_task_boundary(&host);
        assert!(take_turn_end_hint_for(&host, true).expect("fresh").contains("Agents fresh"));
        forget(&b);
        forget(&host);
    }

    /// The note is held under its own key, so it rides the agent's next message once and a second turn at the same
    /// size adds none.
    #[test]
    fn the_held_turn_end_hint_rides_the_next_message_once() {
        let b = block();
        observe_claude_frame(&b, &call("m1", 500_000));
        hold_turn_end_hint(&b, false);
        hold_turn_end_hint(&b, false);
        let (message, held) = crate::backend::reactive::held_notes::attach(&b, "next");
        assert!(message.contains("compact now"), "{message}");
        assert_eq!(message.matches("[AgentMux] Your context is").count(), 1, "{message}");
        held.delivered();
        let (plain, held) = crate::backend::reactive::held_notes::attach(&b, "after");
        assert_eq!(plain, "after", "nothing held again at the same size");
        held.delivered();
        forget(&b);
    }

    /// A route agent's reply names the route's model: the hint is sized by the catalog's window (DeepSeek V3.2's 164K), not by
    /// the settings' 1M-window sizes or the 200K the harness assumes for an id it does not know.
    #[test]
    fn a_route_agents_hint_is_sized_by_the_catalog_window() {
        let route_call = |id: &str, model: &str, tokens: u64| {
            let mut c = call(id, tokens);
            c["message"]["model"] = json!(model);
            c
        };
        let (plain, route) = (block(), block());
        observe_claude_frame(&plain, &call("m1", 70_000));
        observe_claude_frame(&route, &route_call("m1", "deepseek.v3.2", 70_000));
        let r = get(&route).unwrap();
        assert_eq!((r.catalog_window, r.window_in_use()), (Some(164_000), Some(164_000)));
        assert_eq!(get(&plain).unwrap().catalog_window, None, "a model that is no route's has none");
        // 40% of 164K is 65.6K: 70K is past it, and only the route agent is told.
        let compact_hint = |b: &str| hint_for(b, HintFor::NATIVE);
        assert_eq!(compact_hint(&plain), "none", "the settings' sizes assume a 1M window");
        assert_ne!(compact_hint(&route), "none");
        let note = take_hint_for_kind(&route, HintFor::NATIVE).unwrap();
        assert!(note.contains("of 164K"), "{note}");
        forget(&plain);
        forget(&route);
    }

    /// The hint is given once, then again only after the context has dropped below the window's own re-arm point: for a
    /// 164K route window that is 25% of it (41K), not the fixed 250K that would clear the mark on every reply.
    #[test]
    fn a_route_agent_hinted_once_is_not_hinted_again_until_it_drops_under_a_quarter_of_its_window() {
        let route_call = |id: &str, tokens: u64| {
            let mut c = call(id, tokens);
            c["message"]["model"] = json!("deepseek.v3.2");
            c
        };
        let b = block();
        observe_claude_frame(&b, &route_call("m1", 70_000));
        assert!(take_hint_for_kind(&b, HintFor::NATIVE).is_some(), "past 40% of 164K it is told");
        observe_claude_frame(&b, &route_call("m2", 80_000));
        assert!(take_hint_for_kind(&b, HintFor::NATIVE).is_none(), "a reply at 80K is not told again");
        observe_claude_frame(&b, &route_call("m3", 45_000));
        assert!(get(&b).unwrap().hinted, "45K is still over a quarter of the window");
        observe_claude_frame(&b, &route_call("m4", 30_000));
        assert!(!get(&b).unwrap().hinted, "under a quarter of 164K the hint is armed again");
        observe_claude_frame(&b, &route_call("m5", 70_000));
        assert!(take_hint_for_kind(&b, HintFor::NATIVE).is_some());
        forget(&b);
    }

    #[test]
    fn a_codex_turn_counts_and_reads() {
        let b = block();
        observe_codex(&b, 94_399, Some(258_400), Some("gpt-6-astra".into()));
        let r = get(&b).unwrap();
        assert_eq!((r.tokens, r.window, r.calls_since_compaction), (Some(94_399), Some(258_400), 1));
        forget(&b);
    }

    #[test]
    fn a_smaller_window_gets_the_hint_sizes_as_shares_of_it() {
        assert_eq!(window_scaled(Some(1_000_000), 400_000, 150_000), (400_000, 150_000, 250_000), "the settings' own sizes fit a 1M window");
        assert_eq!(window_scaled(Some(256_000), 400_000, 150_000), (102_400, 38_400, 64_000));
        assert_eq!(window_scaled(Some(128_000), 400_000, 150_000), (51_200, 19_200, 32_000));
        assert_eq!(window_scaled(None, 400_000, 150_000), (400_000, 150_000, 250_000), "no window known: the settings");
        assert_eq!(window_scaled(Some(256_000), 50_000, 20_000), (50_000, 20_000, 64_000), "a setting lower than the share stays");
    }

    #[test]
    fn an_acp_agent_on_a_256k_window_is_hinted_from_40_percent_and_told_what_works() {
        let b = block();
        observe_acp(&b, 90_000, Some(256_000));
        assert_eq!(take_hint_for_kind(&b, HintFor::acp(true)), None, "under 40% of the window");
        observe_acp(&b, 110_000, Some(256_000));
        let note = take_hint_for_kind(&b, HintFor::acp(true)).expect("over 40%");
        assert!(note.starts_with("[AgentMux] Your context is 110K of 256K tokens.") && note.contains("Agents compact"), "{note}");
        assert_eq!(take_hint_for_kind(&b, HintFor::acp(true)), None, "once per crossing");
        observe_acp(&b, 60_000, Some(256_000));
        observe_acp(&b, 120_000, Some(256_000));
        assert!(take_hint_for_kind(&b, HintFor::acp(true)).is_some(), "again after dropping below 25% of the window");
        forget(&b);
    }

    #[test]
    fn a_harness_with_no_compaction_is_told_agents_fresh_alone() {
        let b = block();
        observe_acp(&b, 600_000, Some(1_000_000));
        let note = take_hint_for_kind(&b, HintFor::acp(false)).expect("over 40%");
        assert!(note.contains("Agents fresh") && !note.contains("Agents compact"), "{note}");
        note_task_boundary(&b);
        observe_acp(&b, 300_000, Some(1_000_000));
        let fresh = take_hint_for_kind(&b, HintFor::acp(false)).expect("a finished task at 300K");
        assert!(fresh.contains("Agents fresh") && !fresh.contains("Agents compact"), "{fresh}");
        forget(&b);
    }

    #[test]
    fn a_compaction_the_acp_harness_makes_by_itself_counts() {
        let b = block();
        observe_acp(&b, 250_000, Some(1_000_000));
        observe_acp(&b, 260_624, Some(1_000_000));
        observe_acp(&b, 21_514, Some(1_000_000));
        let r = get(&b).unwrap();
        assert_eq!((r.compactions, r.calls_since_compaction, r.tokens), (1, 0, Some(21_514)));
        assert!(r.last_compaction_ms.is_some());
        observe_acp(&b, 30_000, Some(1_000_000));
        let r = get(&b).unwrap();
        assert_eq!((r.compactions, r.calls_since_compaction), (1, 1));
        forget(&b);
    }

    #[test]
    fn a_new_sessions_first_reading_is_no_compaction() {
        let b = block();
        observe_acp(&b, 200_000, Some(1_000_000));
        new_session(&b);
        assert_eq!(get(&b).unwrap().tokens, None);
        observe_acp(&b, 20_000, Some(1_000_000));
        assert_eq!(get(&b).unwrap().compactions, 0);
        forget(&b);
    }

    #[test]
    fn a_small_fall_or_a_small_context_is_no_compaction() {
        let b = block();
        observe_acp(&b, 200_000, Some(1_000_000));
        observe_acp(&b, 100_000, Some(1_000_000));
        observe_acp(&b, 40_000, Some(1_000_000));
        assert_eq!(get(&b).unwrap().compactions, 1, "half is not under half; 100K to 40K is");
        observe_acp(&b, 2_000, Some(1_000_000));
        assert_eq!(get(&b).unwrap().compactions, 1, "a context under 50K can halve for other reasons");
        forget(&b);
    }

    #[test]
    fn the_acp_reading_counts_calls_and_keeps_the_last_window() {
        let b = block();
        observe_acp(&b, 10_000, Some(200_000));
        observe_acp(&b, 12_000, None);
        let r = get(&b).unwrap();
        assert_eq!((r.tokens, r.window, r.calls_since_compaction), (Some(12_000), Some(200_000), 2));
        forget(&b);
    }

    fn held_for(block: &str) -> String {
        let (message, _held) = crate::backend::reactive::held_notes::attach(block, "next");
        message
    }

    #[test]
    fn an_acp_compaction_says_what_it_left_at_the_first_reading_after_its_turn() {
        let b = block();
        observe_acp(&b, 400_000, Some(1_000_000));
        begin_acp_compaction(&b);
        assert!(get(&b).unwrap().compacting, "the hint holds back while it runs");
        acp_compaction_carried_by(&b, 7);
        observe_acp(&b, 380_000, Some(1_000_000));
        assert!(get(&b).unwrap().compacting, "a reading during the turn is not the answer");
        assert_eq!(acp_compaction_turn_ended(&b, 7, true), None);
        assert!(!get(&b).unwrap().compacting);
        assert_eq!(held_for(&b), "next", "nothing is said before the next reading");
        observe_acp(&b, 55_000, Some(1_000_000));
        assert!(held_for(&b).contains("Compacted: 400K to 55K tokens."));
        let r = get(&b).unwrap();
        assert_eq!((r.compactions, r.calls_since_compaction, r.compacting), (1, 0, false));
        forget(&b);
    }

    #[test]
    fn a_compaction_that_leaves_the_size_says_so_and_names_fresh() {
        let b = block();
        observe_acp(&b, 400_000, Some(1_000_000));
        begin_acp_compaction(&b);
        acp_compaction_carried_by(&b, 7);
        acp_compaction_turn_ended(&b, 7, true);
        observe_acp(&b, 398_000, Some(1_000_000));
        let note = held_for(&b);
        assert!(note.contains("still 398K tokens (it was 400K)") && note.contains("Agents fresh"), "{note}");
        forget(&b);
    }

    #[test]
    fn a_compaction_whose_turn_ended_in_an_error_says_it_did_not_run() {
        let b = block();
        observe_acp(&b, 400_000, Some(1_000_000));
        begin_acp_compaction(&b);
        acp_compaction_carried_by(&b, 7);
        let note = acp_compaction_turn_ended(&b, 7, false).expect("an error end");
        assert!(note.contains("did not run"), "{note}");
        let r = get(&b).unwrap();
        assert!(!r.compacting && r.compactions == 0);
        assert_eq!(acp_compaction_turn_ended(&b, 7, true), None, "nothing is left to finish");
        forget(&b);
    }

    /// The turn before a compaction can end after the compaction began: its end is not the compaction's (#8943).
    #[test]
    fn the_end_of_an_earlier_prompt_does_not_end_the_compaction() {
        let b = block();
        observe_acp(&b, 400_000, Some(1_000_000));
        begin_acp_compaction(&b);
        assert_eq!(acp_compaction_turn_ended(&b, 6, false), None, "before the /compact is written, no prompt carries it");
        acp_compaction_carried_by(&b, 7);
        assert_eq!(acp_compaction_turn_ended(&b, 6, false), None, "an earlier prompt's error does not drop it");
        assert!(get(&b).unwrap().compacting);
        observe_acp(&b, 390_000, Some(1_000_000));
        assert_eq!(held_for(&b), "next", "a reading during the compaction is not its answer");
        assert_eq!(acp_compaction_turn_ended(&b, 7, true), None);
        observe_acp(&b, 60_000, Some(1_000_000));
        assert!(held_for(&b).contains("Compacted: 400K to 60K tokens."));
        forget(&b);
    }

    #[test]
    fn a_compact_nobody_began_carries_no_compaction() {
        let b = block();
        observe_acp(&b, 400_000, Some(1_000_000));
        acp_compaction_carried_by(&b, 7);
        assert_eq!(acp_compaction_turn_ended(&b, 7, false), None);
        forget(&b);
    }

    #[test]
    fn a_compaction_that_could_not_be_sent_is_dropped() {
        let b = block();
        observe_acp(&b, 400_000, Some(1_000_000));
        begin_acp_compaction(&b);
        cancel_acp_compaction(&b);
        observe_acp(&b, 410_000, Some(1_000_000));
        assert_eq!(held_for(&b), "next");
        assert_eq!(get(&b).unwrap().compactions, 0);
        forget(&b);
    }

    #[test]
    fn an_automatic_compact_is_one_per_crossing_and_off_at_zero() {
        let b = block();
        observe_acp(&b, 600_000, Some(1_000_000));
        assert!(acp_auto_compact_due(&b, 600_000));
        assert!(!acp_auto_compact_due(&b, 0), "0 sends nothing");
        mark_acp_auto_compact_sent(&b);
        assert!(!acp_auto_compact_due(&b, 600_000), "already sent for this stay");
        observe_acp(&b, 100_000, Some(1_000_000));
        assert!(!acp_auto_compact_due(&b, 600_000), "under the point clears it");
        observe_acp(&b, 600_000, Some(1_000_000));
        begin_acp_compaction(&b);
        assert!(!acp_auto_compact_due(&b, 600_000), "a compaction is already running");
        cancel_acp_compaction(&b);
        assert!(acp_auto_compact_due(&b, 600_000));
        note_acp_commands(&b, false);
        assert_eq!(acp_compact_note(&get(&b).unwrap()), Some(ACP_NO_COMPACT));
        note_acp_commands(&b, true);
        assert_eq!(acp_compact_note(&get(&b).unwrap()), None);
        forget_acp_commands(&b);
        assert_eq!(acp_compact_note(&get(&b).unwrap()), None);
        mark_acp_auto_compact_sent(&b);
        fresh_sent(&b, true);
        observe_acp(&b, 600_000, Some(1_000_000));
        assert!(acp_auto_compact_due(&b, 600_000), "a fresh session can cross again");
        forget(&b);
    }
}
