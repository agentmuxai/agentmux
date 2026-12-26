// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Counts what an agent's calls used against the Kanban task they belong to, as they pass through `transcript::append`
//! (`docs/specs/SPEC_TOKEN_ANALYSIS_PER_KANBAN_TASK_2026_11_22.md` sections 4.1 to 4.4). srv counts: no agent
//! reports or adds up its own tokens.
//!
//! One call is one deduplicated message id. Claude writes a call's usage again on each of its content-block lines,
//! and only the output grows: the first sight of a call counts it, a later line of it adds what grew. Each counted
//! call is kept (id, where it was counted, what was counted) with the counters in one write, so a replay, a restart
//! or an upgrade adds nothing twice, however far back it goes. The task and its stage are decided when the call is
//! counted, never rebuilt later. Counts, ids, model names and times only: nothing of a line is kept.
//!
//! Which task a call belongs to, in this order (`basis` of its row):
//! 1. `held`, or `shared` when the agent held several: the task it held at that time;
//! 2. `named`: the agent holds none, and the call issued a `Tasks` action naming one (only its number is read);
//! 3. `spawned`: a worker of a leader that holds one, until the worker takes one of its own;
//! 4. `unattributed`: none of these. Kept per agent and day with an empty task, never spread over tasks.
//!
//! The counters are written in batches, about once a second, by one thread; a crash loses at most the batch not yet
//! written, together with the ids of its calls.

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex, Once, OnceLock};
use std::time::Duration;

use serde_json::Value;

use crate::backend::storage::store::Store;
use crate::backend::token_cause::{self, CauseState};
use crate::backend::storage::work_spend::{stage_at, CallKnown, CountedCall, SpendAdd, SpendKey, SpendMove, AFTER_RELEASE};
use crate::backend::storage::work_waste::{count, ToolGrowth, WasteBatch, WasteCount};
use crate::backend::usage_of::{buckets_of, usage_of, Buckets, CallKind, CallUsage, Source};

/// How many calls of a zone are kept in memory: the lines of one call are close together.
const RING: usize = 32;
/// Written to the ledger this often.
const FLUSH_EVERY: Duration = Duration::from_secs(1);
/// The `Tasks` actions that act on a task by number: a call issuing one is working on that task. Not `claim` (it
/// makes the agent a holder), `get` or `list` (they read), or `enqueue` (it names no task yet).
const TASK_ACTIONS: [&str; 18] = [
    "update", "complete", "submit", "ask", "release", "hold", "unhold", "accept", "send_back", "edit", "move", "start", "answer", "cancel", "reopen", "retry",
    "take_back", "reassign",
];

/// What the ledger needs to know of the world besides the task store.
pub trait Directory {
    /// The names the Kanban's history may know an agent by: the transcript zone has its definition uid, and the history
    /// records the name a task was held under (its slug, or one it had before a rename).
    fn names_of(&self, uid: &str) -> Vec<String>;
    /// The definition uid of the leader whose worker `uid` is.
    fn leader_of(&self, uid: &str) -> Option<String>;
}

/// The registries of this srv.
struct Live;

impl Directory for Live {
    fn names_of(&self, uid: &str) -> Vec<String> {
        let entry = crate::backend::identity_spawn::row_store()
            .and_then(|s| s.shared_def_registry())
            .and_then(|r| r.slug_index().ok())
            .and_then(|index| index.get(uid).map(|e| std::iter::once(e.slug.clone()).chain(e.former.iter().cloned()).collect::<Vec<_>>()));
        entry.filter(|names| !names.is_empty()).unwrap_or_else(|| vec![uid.to_string()])
    }

    fn leader_of(&self, uid: &str) -> Option<String> {
        crate::backend::agent_seat::worker_of(crate::backend::identity_spawn::row_store()?, uid)
    }
}

#[derive(Default)]
struct Inner {
    /// The calls of each zone seen lately, with what was counted.
    zones: HashMap<String, Vec<CountedCall>>,
    pending: Vec<SpendAdd>,
    moves: Vec<SpendMove>,
    /// Calls counted or grown and not yet written, and those being written now: a call in either is known.
    dirty: HashMap<(String, String), CountedCall>,
    inflight: HashMap<(String, String), CountedCall>,
    /// What made the next call of each zone (`token_cause.rs`).
    causes: HashMap<String, CauseState>,
    /// The latest main call of each zone: its id and how much prompt it held, to tell what grew before the next.
    last: HashMap<String, (String, u64)>,
    /// Tool-result weights and waste counts not yet written.
    waste: WasteBatch,
    /// The message each zone's stream is in, by the `parent_tool_use_id` it runs under (empty for the agent's own).
    streaming: HashMap<(String, String), String>,
}

#[derive(Default)]
pub struct Ledger {
    inner: Mutex<Inner>,
}

static LEDGER: LazyLock<Ledger> = LazyLock::new(Ledger::default);
static FLUSHER: Once = Once::new();

/// Counts the calls in `records` (newline-terminated lines an agent wrote to `zone`). Called for every transcript
/// write of the agent's own output; a line that holds no usage costs a substring test.
pub fn note_records(zone: &str, records: &[u8]) {
    let Some(store) = crate::backend::work_store_handle::get() else { return };
    LEDGER.note(&store, local_host(), &Live, zone, records, agentmux_common::time::now_ms());
    start_flusher();
}

/// Takes in the fragments of replies in progress an agent wrote to `zone`: Claude gives a call's final output only there.
pub fn note_fragments(zone: &str, records: &[u8]) {
    let Some(store) = crate::backend::work_store_handle::get() else { return };
    LEDGER.note_fragments(&store, zone, records, agentmux_common::time::now_ms());
}

/// Takes in the records srv wrote for a prompt it delivered, for the cause of the call that answers it.
pub fn note_prompt(zone: &str, records: &[u8]) {
    LEDGER.note_prompt(zone, records);
}

/// Counts calls a provider-specific reader found (`FoundCall`), for the agent whose transcript is `zone`.
pub fn note_found(zone: &str, found: &[FoundCall]) {
    let Some(store) = crate::backend::work_store_handle::get() else { return };
    LEDGER.note_found(&store, local_host(), &Live, zone, found);
    start_flusher();
}

fn local_host() -> &'static str {
    static HOST: OnceLock<String> = OnceLock::new();
    HOST.get_or_init(crate::backend::reactive::registry::local_host_label)
}

fn start_flusher() {
    FLUSHER.call_once(|| {
        let _ = std::thread::Builder::new().name("token-ledger".into()).spawn(|| loop {
            std::thread::sleep(FLUSH_EVERY);
            if let Some(store) = crate::backend::work_store_handle::get() {
                LEDGER.flush(&store);
            }
        });
    });
}

/// A call a provider-specific reader found in the provider's own file: its durable id and when it was made.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FoundCall {
    pub id: String,
    pub at_ms: i64,
    pub call: CallUsage,
}

fn provider_of(source: Source) -> &'static str {
    match source {
        Source::Claude => "claude",
        Source::Codex => "codex",
        Source::Response => "route",
        Source::Dsh => "dsh",
    }
}

fn id_of(call: &CallUsage) -> Option<String> {
    Some(format!("{}|{}", call.message_id.as_deref()?, call.request_id.as_deref().unwrap_or_default()))
}

/// What grew since `counted`: each bucket's excess over what was counted.
fn growth(now: &Buckets, counted: &Buckets) -> Buckets {
    let up = |a: u64, b: u64| a.saturating_sub(b);
    Buckets {
        uncached_input: up(now.uncached_input, counted.uncached_input),
        cache_read: up(now.cache_read, counted.cache_read),
        cache_write_5m: up(now.cache_write_5m, counted.cache_write_5m),
        cache_write_1h: up(now.cache_write_1h, counted.cache_write_1h),
        output: up(now.output, counted.output),
        reasoning: up(now.reasoning, counted.reasoning),
    }
}

fn highest(a: &Buckets, b: &Buckets) -> Buckets {
    Buckets {
        uncached_input: a.uncached_input.max(b.uncached_input),
        cache_read: a.cache_read.max(b.cache_read),
        cache_write_5m: a.cache_write_5m.max(b.cache_write_5m),
        cache_write_1h: a.cache_write_1h.max(b.cache_write_1h),
        output: a.output.max(b.output),
        reasoning: a.reasoning.max(b.reasoning),
    }
}

/// The task a call was counted against, how, and the stage it is in.
struct Placed {
    work_id: String,
    stage: String,
    basis: &'static str,
}

/// The task the agent held at `at_ms` (under any of its `names`) and the stage it is in, with whether it held several.
fn held(store: &Store, names: &[String], at_ms: i64) -> Option<Placed> {
    let holds = names.iter().find_map(|name| store.work_holds_at(name, at_ms).ok().filter(|h| !h.is_empty()))?;
    placed(store, holds.first()?, if holds.len() > 1 { "shared" } else { "held" }, at_ms)
}

/// The task and the stage it was in at `at_ms`: a call counted late (a Codex turn's, read at its end) keeps the stage
/// it was made in, and one counted as it happens is in the stage the task is in.
fn placed(store: &Store, work_id: &str, basis: &'static str, at_ms: i64) -> Option<Placed> {
    let task = store.work_board_get(work_id).ok()??;
    let stage = stage_at(&task, store.work_review_since(work_id), at_ms);
    Some(Placed { work_id: work_id.to_string(), stage: stage.to_string(), basis })
}

/// The task a line's `Tasks` call names, as the board numbers it: only the number is read, never the call's text.
fn named_task(line: &str) -> Option<String> {
    if !line.contains("Tasks") {
        return None;
    }
    let v: Value = serde_json::from_str(line).ok()?;
    v.pointer("/message/content")?.as_array()?.iter().find_map(|block| {
        let is_tasks = block.get("type").and_then(Value::as_str) == Some("tool_use") && block.get("name").and_then(Value::as_str).is_some_and(|n| n == "Tasks" || n.ends_with("__Tasks"));
        let input = block.get("input").filter(|_| is_tasks)?;
        TASK_ACTIONS.contains(&input.get("action").and_then(Value::as_str)?).then_some(())?;
        match input.get("id")? {
            Value::Number(n) => Some(n.to_string()),
            Value::String(s) if s.len() <= 40 && !s.is_empty() => Some(s.clone()),
            _ => None,
        }
    })
}

/// The day `at_ms` falls on (UTC), the stage an unattributed row carries.
fn day_of(at_ms: i64) -> String {
    chrono::DateTime::from_timestamp_millis(at_ms).map(|d| d.format("%Y-%m-%d").to_string()).unwrap_or_default()
}

fn place(store: &Store, dir: &dyn Directory, agent: &str, line: &str, at_ms: i64) -> Placed {
    if let Some(p) = held(store, &dir.names_of(agent), at_ms) {
        return p;
    }
    if let Some(p) = named_task(line).and_then(|r| store.work_board_get(&r).ok().flatten()).and_then(|t| placed(store, &t.item.id, "named", at_ms)) {
        return p;
    }
    if let Some(p) = dir.leader_of(agent).and_then(|leader| held(store, &dir.names_of(&leader), at_ms)) {
        return Placed { basis: "spawned", ..p };
    }
    Placed { work_id: String::new(), stage: day_of(at_ms), basis: "unattributed" }
}

impl Ledger {
    /// Count the calls in `records`; returns how many were new.
    pub fn note(&self, store: &Store, host: &str, dir: &dyn Directory, zone: &str, records: &[u8], at_ms: i64) -> usize {
        let Some(agent) = crate::backend::audit_activity::agent_of_zone(zone) else { return 0 };
        let mut new_calls = 0;
        for raw in records.split(|b| *b == b'\n') {
            let Ok(text) = std::str::from_utf8(raw) else { continue };
            if let Some(call) = usage_of(text) {
                // Only Claude's lines carry an id that repeats; the other sources join in with their own readers.
                if let Some(id) = id_of(&call).filter(|_| call.source == Source::Claude) {
                    new_calls += self.count(store, host, dir, (zone, agent), &id, &call, text, at_ms);
                }
            }
            // The call above answers what came before this line; what this line is shapes the next call.
            if token_cause::wants(text) {
                let (repeats, compactions) = {
                    let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
                    let state = inner.causes.entry(zone.to_string()).or_default();
                    state.see(text);
                    state.take_waste()
                };
                if repeats + compactions > 0 {
                    self.note_waste(store, dir, agent, at_ms, [(count::REPEAT, repeats), (count::COMPACTION, compactions)]);
                }
            }
        }
        new_calls
    }

    /// Take in the records srv itself wrote for the agent's prompts (a message it delivered): they shape the cause of
    /// the call that answers them. No call is counted from them.
    pub fn note_prompt(&self, zone: &str, records: &[u8]) {
        for raw in records.split(|b| *b == b'\n') {
            let Ok(text) = std::str::from_utf8(raw) else { continue };
            if token_cause::wants(text) {
                self.inner.lock().unwrap_or_else(|e| e.into_inner()).causes.entry(zone.to_string()).or_default().see(text);
            }
        }
    }

    /// Count `counts` of waste against the task the agent holds now; nothing for an agent that holds none.
    fn note_waste<const N: usize>(&self, store: &Store, dir: &dyn Directory, agent: &str, at_ms: i64, counts: [(&'static str, u64); N]) {
        let p = place(store, dir, agent, "", at_ms);
        if p.work_id.is_empty() {
            return;
        }
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        for (name, n) in counts.into_iter().filter(|(_, n)| *n > 0) {
            inner.waste.counts.push(WasteCount { work_id: p.work_id.clone(), name, n });
        }
    }

    /// Count calls a reader found in a provider's own file (`codex_usage.rs`): each has its own durable id and the time
    /// it was made. Returns how many were new.
    pub fn note_found(&self, store: &Store, host: &str, dir: &dyn Directory, zone: &str, found: &[FoundCall]) -> usize {
        let Some(agent) = crate::backend::audit_activity::agent_of_zone(zone) else { return 0 };
        found.iter().map(|f| self.count(store, host, dir, (zone, agent), &f.id, &f.call, "", f.at_ms)).sum()
    }

    /// Count one call of `id`, or what grew of it. `text` is the line it came from (what a `Tasks` call names), empty
    /// when there is none. Returns 1 when the call was new.
    #[allow(clippy::too_many_arguments)]
    fn count(&self, store: &Store, host: &str, dir: &dyn Directory, (zone, agent): (&str, &str), id: &str, call: &CallUsage, text: &str, at_ms: i64) -> usize {
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        match recall(&mut inner, store, zone, id) {
            CallKnown::Counted(mut c) => {
                // A later line of a call that was counted without a task of its own (overhead, or a worker's call
                // under its leader's) may show the task it names: the call moves there.
                let moved = matches!(c.key.basis.as_str(), "unattributed" | "spawned") && rename(&mut inner, store, &mut c, text, at_ms);
                if growth(&call.buckets, &c.counted) == Buckets::default() && !moved {
                    return 0;
                }
                grow(&mut inner, store, c, &call.buckets, at_ms);
                return 0;
            }
            CallKnown::Unreadable => return 0,
            CallKnown::No => {
                let p = place(store, dir, agent, text, at_ms);
                let cause = if call.kind == CallKind::Subagent { "subagent".to_string() } else { inner.causes.get(zone).map(|c| c.cause().to_string()).unwrap_or_default() };
                let key = SpendKey {
                    work_id: p.work_id,
                    stage: p.stage,
                    agent: agent.to_string(),
                    host: host.to_string(),
                    provider: provider_of(call.source).to_string(),
                    model: call.model.clone().unwrap_or_default(),
                    cause,
                    basis: p.basis.to_string(),
                };
                note_weight(&mut inner, zone, id, &key, call);
                remember(&mut inner, CountedCall { zone: zone.to_string(), id: id.to_string(), at: at_ms, key: key.clone(), counted: call.buckets });
                inner.pending.push(SpendAdd { key, calls: 1, buckets: call.buckets, at: at_ms });
                1
            }
        }
    }

    /// A `message_delta` holds a call's final output and names no message: it is the one the last `message_start` under
    /// the same parent opened. It adds to a call already counted from its line, and never makes one.
    pub fn note_fragments(&self, store: &Store, zone: &str, records: &[u8], at_ms: i64) {
        for raw in records.split(|b| *b == b'\n') {
            let Ok(text) = std::str::from_utf8(raw) else { continue };
            if !(text.contains("message_start") || text.contains("message_delta")) {
                continue;
            }
            let Ok(line) = serde_json::from_str::<Value>(text) else { continue };
            if line.get("type").and_then(Value::as_str) != Some("stream_event") {
                continue;
            }
            let at = (zone.to_string(), line.get("parent_tool_use_id").and_then(Value::as_str).unwrap_or_default().to_string());
            let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            match line.pointer("/event/type").and_then(Value::as_str) {
                Some("message_start") => {
                    if let Some(id) = line.pointer("/event/message/id").and_then(Value::as_str) {
                        inner.streaming.insert(at, id.to_string());
                    }
                }
                Some("message_delta") => {
                    let Some((usage, _)) = line.pointer("/event/usage").and_then(buckets_of) else { continue };
                    // The delta repeats the input and cache totals without the kind of each write, which would count a
                    // one-hour write again as a five-minute one: the line already has them, so only output is taken.
                    let buckets = Buckets { output: usage.output, reasoning: usage.reasoning, ..Buckets::default() };
                    let Some(message) = inner.streaming.remove(&at) else { continue };
                    let counted = inner.zones.get(zone).and_then(|ring| ring.iter().rev().find(|c| c.id.split('|').next() == Some(message.as_str()))).cloned();
                    if let Some(c) = counted {
                        grow(&mut inner, store, c, &buckets, at_ms);
                    }
                }
                _ => {}
            }
        }
    }

    /// Write what has been counted. A write that fails is kept for the next one.
    pub fn flush(&self, store: &Store) {
        let (adds, moves, calls) = {
            let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            if inner.pending.is_empty() && inner.dirty.is_empty() && inner.moves.is_empty() && inner.waste.is_empty() {
                return;
            }
            let calls = std::mem::take(&mut inner.dirty);
            inner.inflight = calls.clone();
            (std::mem::take(&mut inner.pending), std::mem::take(&mut inner.moves), calls)
        };
        let waste = std::mem::take(&mut self.inner.lock().unwrap_or_else(|e| e.into_inner()).waste);
        let list: Vec<CountedCall> = calls.values().cloned().collect();
        let result = store.work_spend_apply(&adds, &moves, &list);
        let waste_result = if waste.is_empty() { Ok(()) } else { store.work_waste_apply(&waste) };
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        inner.inflight.clear();
        if let Err(e) = waste_result {
            tracing::warn!(error = %e, "token ledger: waste counts were not written, kept for the next");
            inner.waste.weights.splice(0..0, waste.weights);
            inner.waste.counts.splice(0..0, waste.counts);
        }
        if let Err(e) = result {
            tracing::warn!(error = %e, "token ledger: a batch was not written, kept for the next");
            inner.pending.splice(0..0, adds);
            inner.moves.splice(0..0, moves);
            for (k, c) in calls {
                inner.dirty.entry(k).or_insert(c);
            }
        }
    }
}

/// Add what `buckets` holds beyond what was counted for the call `c`.
fn grow(inner: &mut Inner, store: &Store, mut c: CountedCall, buckets: &Buckets, at_ms: i64) {
    let grown = growth(buckets, &c.counted);
    c.counted = highest(&c.counted, buckets);
    // The growth of a call whose task has closed since (released, cancelled or failed) is later spend, not part of the
    // final figure: it goes to its own line, while the call keeps the stage it was counted in.
    let mut key = c.key.clone();
    let closed = key.stage != AFTER_RELEASE && !key.work_id.is_empty() && placed(store, &key.work_id, "", at_ms).is_some_and(|p| p.stage == AFTER_RELEASE);
    remember(inner, c);
    if grown == Buckets::default() {
        return;
    }
    if closed {
        key.stage = AFTER_RELEASE.to_string();
    }
    inner.pending.push(SpendAdd { key, calls: 0, buckets: grown, at: at_ms });
}

/// How much the prompt grew between the zone's previous main call and this new one, when the call follows a tool's
/// answer: that growth is the size of what the tool returned (less what the previous call itself wrote, which is in
/// the prompt too). Kept per tool name for the task the call is counted against; never the answer. A prompt that did
/// not grow (a compaction, a cache that was dropped) says nothing.
fn note_weight(inner: &mut Inner, zone: &str, id: &str, key: &SpendKey, call: &CallUsage) {
    if call.kind != CallKind::Main || call.source != Source::Claude {
        return;
    }
    let prompt = call.buckets.prompt();
    let Some((prev_id, prev_prompt)) = inner.last.insert(zone.to_string(), (id.to_string(), prompt)) else { return };
    let Some(tool) = key.cause.strip_prefix("tool").map(|rest| rest.strip_prefix(':').unwrap_or("tool")).filter(|t| !t.is_empty()) else { return };
    if key.work_id.is_empty() || prompt < prev_prompt {
        return;
    }
    let wrote = inner.zones.get(zone).and_then(|ring| ring.iter().find(|c| c.id == prev_id)).map_or(0, |c| c.counted.output + c.counted.reasoning);
    let growth = prompt.saturating_sub(prev_prompt).saturating_sub(wrote);
    inner.waste.weights.push(ToolGrowth { work_id: key.work_id.clone(), tool: tool.to_string(), growth });
}

/// Move `call`, counted as overhead, to the task its line names, when it names one: its counts go from the overhead
/// row to the task's, and what is kept for it says so. Whether it moved.
fn rename(inner: &mut Inner, store: &Store, call: &mut CountedCall, line: &str, at_ms: i64) -> bool {
    let Some(p) = named_task(line).and_then(|r| store.work_board_get(&r).ok().flatten()).and_then(|t| placed(store, &t.item.id, "named", at_ms)) else { return false };
    let to = SpendKey { work_id: p.work_id, stage: p.stage, basis: p.basis.to_string(), ..call.key.clone() };
    inner.moves.push(SpendMove { from: call.key.clone(), to: to.clone(), calls: 1, buckets: call.counted, at: at_ms });
    call.key = to;
    true
}

/// What is known of the call `id`: in memory (this zone's lately seen calls, or what waits to be written), else in the
/// ledger. A call found is brought into the zone's recent calls.
fn recall(inner: &mut Inner, store: &Store, zone: &str, id: &str) -> CallKnown {
    if let Some(c) = inner.zones.get(zone).and_then(|ring| ring.iter().find(|c| c.id == id)) {
        return CallKnown::Counted(c.clone());
    }
    let key = (zone.to_string(), id.to_string());
    if let Some(c) = inner.dirty.get(&key).or_else(|| inner.inflight.get(&key)) {
        return CallKnown::Counted(c.clone());
    }
    store.work_spend_call(zone, id)
}

/// Keep `call` as the latest of its id: in its zone's recent calls, and to be written.
fn remember(inner: &mut Inner, call: CountedCall) {
    let ring = inner.zones.entry(call.zone.clone()).or_default();
    ring.retain(|c| c.id != call.id);
    ring.push(call.clone());
    if ring.len() > RING {
        ring.remove(0);
    }
    inner.dirty.insert((call.zone.clone(), call.id.clone()), call);
}

#[cfg(test)]
#[path = "token_ledger_tests.rs"]
mod tests;
