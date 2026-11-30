// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Counts what an agent's calls used against the Kanban task it held, as they pass through `transcript::append`
//! (`docs/specs/SPEC_TOKEN_ANALYSIS_PER_KANBAN_TASK_2026_11_22.md` sections 4.1 to 4.4). srv counts: no agent
//! reports or adds up its own tokens.
//!
//! One call is one deduplicated message id. Claude writes a call's usage again on each of its content-block lines,
//! and only the output grows: the first sight of a call counts it, a later line of it adds what grew. The calls
//! last counted from a zone are kept with the counters in one write, so a replay, a restart or an upgrade adds nothing
//! twice. The task and its stage are decided when the call is counted (the task the agent held then, by
//! `Store::work_holds_at`, and the stage the board puts it in), never rebuilt later. Counts, ids, model names and times
//! only: nothing of a line is kept.
//!
//! The counters are written in batches, about once a second, by one thread; a crash loses at most the batch not yet
//! written, together with its dedup state.

use std::collections::HashSet;
use std::sync::{LazyLock, Mutex, Once, OnceLock};
use std::time::Duration;

use crate::backend::storage::store::Store;
use crate::backend::storage::work_spend::{stage_of, SeenCall, SpendAdd, SpendKey};
use crate::backend::usage_of::{usage_of, Buckets, CallKind, CallUsage, Source};

/// How many calls of a zone are remembered: the lines of one call are close together.
const RING: usize = 32;
/// Written to the ledger this often.
const FLUSH_EVERY: Duration = Duration::from_secs(1);

#[derive(Default)]
struct Inner {
    zones: std::collections::HashMap<String, Vec<SeenCall>>,
    loaded: HashSet<String>,
    pending: Vec<SpendAdd>,
    dirty: HashSet<String>,
    /// The calls counted and not yet written (`(zone, id)` and when), so a replay inside one batch adds nothing.
    new_ids: Vec<(String, String, i64)>,
    unflushed: HashSet<(String, String)>,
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
    static HOST: OnceLock<String> = OnceLock::new();
    let host = HOST.get_or_init(crate::backend::reactive::registry::local_host_label);
    LEDGER.note(&store, host, &names_of_uid, zone, records, agentmux_common::time::now_ms());
    FLUSHER.call_once(|| {
        let _ = std::thread::Builder::new().name("token-ledger".into()).spawn(|| loop {
            std::thread::sleep(FLUSH_EVERY);
            if let Some(store) = crate::backend::work_store_handle::get() {
                LEDGER.flush(&store);
            }
        });
    });
}

/// The names the Kanban's history may know an agent by: the transcript zone has its definition uid, and the history
/// records the name it held a task under (its slug, or one it had before a rename). The uid itself when the registry
/// does not know it.
fn names_of_uid(uid: &str) -> Vec<String> {
    let entry = crate::backend::identity_spawn::row_store()
        .and_then(|s| s.shared_def_registry())
        .and_then(|r| r.slug_index().ok())
        .and_then(|index| index.get(uid).map(|e| std::iter::once(e.slug.clone()).chain(e.former.iter().cloned()).collect::<Vec<_>>()));
    entry.filter(|names| !names.is_empty()).unwrap_or_else(|| vec![uid.to_string()])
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

/// The task the agent held at `at_ms` (under any of its `names`) and the stage it is in, with whether it held several.
fn attribute(store: &Store, names: &[String], at_ms: i64) -> Option<(String, &'static str, bool)> {
    let holds = names.iter().find_map(|name| store.work_holds_at(name, at_ms).ok().filter(|h| !h.is_empty()))?;
    let id = holds.first()?;
    let task = store.work_board_get(id).ok()??;
    Some((id.clone(), stage_of(&task), holds.len() > 1))
}

impl Ledger {
    /// Count the calls in `records`; returns how many were new. `names_of` gives the names an agent's uid goes by in
    /// the Kanban's history.
    pub fn note(&self, store: &Store, host: &str, names_of: &dyn Fn(&str) -> Vec<String>, zone: &str, records: &[u8], at_ms: i64) -> usize {
        let Some(agent) = crate::backend::audit_activity::agent_of_zone(zone) else { return 0 };
        let mut new_calls = 0;
        for raw in records.split(|b| *b == b'\n') {
            let Some(call) = std::str::from_utf8(raw).ok().and_then(usage_of) else { continue };
            // Only Claude's lines carry an id that repeats; the other sources join in with their own readers.
            if call.source != Source::Claude {
                continue;
            }
            let Some(id) = id_of(&call) else { continue };
            let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            if inner.loaded.insert(zone.to_string()) {
                let seen = store.work_spend_seen(zone);
                inner.zones.insert(zone.to_string(), seen);
            }
            let seen_at = inner.zones.get(zone).and_then(|ring| ring.iter().position(|s| s.id == id));
            let add = match seen_at {
                Some(i) => {
                    let ring = inner.zones.get_mut(zone).expect("loaded");
                    let grown = growth(&call.buckets, &ring[i].counted);
                    if grown == Buckets::default() {
                        continue;
                    }
                    ring[i].counted = highest(&ring[i].counted, &call.buckets);
                    SpendAdd { key: ring[i].key.clone(), calls: 0, buckets: grown, at: at_ms }
                }
                None => {
                    // Not among the last calls: counted before (a replay from far back) or really new.
                    if inner.unflushed.contains(&(zone.to_string(), id.clone())) || store.work_spend_call_counted(zone, &id) {
                        continue;
                    }
                    let Some((work_id, stage, shared)) = attribute(store, &names_of(agent), at_ms) else { continue };
                    let key = SpendKey {
                        work_id,
                        stage: stage.to_string(),
                        agent: agent.to_string(),
                        host: host.to_string(),
                        provider: "claude".to_string(),
                        model: call.model.clone().unwrap_or_default(),
                        cause: if call.kind == CallKind::Subagent { "subagent" } else { "" }.to_string(),
                        basis: if shared { "shared" } else { "held" }.to_string(),
                    };
                    let ring = inner.zones.get_mut(zone).expect("loaded");
                    ring.push(SeenCall { id: id.clone(), key: key.clone(), counted: call.buckets });
                    if ring.len() > RING {
                        ring.remove(0);
                    }
                    new_calls += 1;
                    inner.unflushed.insert((zone.to_string(), id.clone()));
                    inner.new_ids.push((zone.to_string(), id, at_ms));
                    SpendAdd { key, calls: 1, buckets: call.buckets, at: at_ms }
                }
            };
            inner.pending.push(add);
            inner.dirty.insert(zone.to_string());
        }
        new_calls
    }

    /// Write what has been counted. A write that fails is kept for the next one.
    pub fn flush(&self, store: &Store) {
        let (adds, seen, ids) = {
            let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            if inner.pending.is_empty() && inner.dirty.is_empty() {
                return;
            }
            let adds = std::mem::take(&mut inner.pending);
            let dirty: Vec<String> = inner.dirty.drain().collect();
            let seen: Vec<(String, Vec<SeenCall>)> = dirty.into_iter().filter_map(|z| inner.zones.get(&z).cloned().map(|r| (z, r))).collect();
            (adds, seen, std::mem::take(&mut inner.new_ids))
        };
        if let Err(e) = store.work_spend_apply(&adds, &seen, &ids) {
            tracing::warn!(error = %e, "token ledger: a batch was not written, kept for the next");
            let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            inner.dirty.extend(seen.into_iter().map(|(z, _)| z));
            inner.pending.splice(0..0, adds);
            inner.new_ids.splice(0..0, ids);
            return;
        }
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        for (zone, id, _) in ids {
            inner.unflushed.remove(&(zone, id));
        }
    }
}

#[cfg(test)]
#[path = "token_ledger_tests.rs"]
mod tests;
