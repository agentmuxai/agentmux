// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The person's side of the turn gate (docs/specs/SPEC_SENSITIVE_JEKT_TURN_GATE_2026_11_26.md §5): the calls a marked agent was
//! refused wait here for the person, who answers in the agent's own pane or from its Swarm row.
//!
//! - **One panel per agent.** The refused calls are kept per block, the same call counted once, and announced as a `turn:gate` event.
//! - **Allow** lets exactly that call run once: bound to its method, route and body, single use, valid for [`ALLOW_FOR_MS`].
//!   It does not lift the mark. **Don't allow** drops the call from the panel. **Clear the mark** lifts the whole mark.
//! - **Only `enforce` asks.** Under `shadow` the gate counts and nothing waits for the person; the windows are told which agents are marked, so the Swarm can say so, and draw no panel.
//!
//! The answer is given only through the window-only command `turn.gate.answer`; nothing in this module trusts who is calling.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

use serde::Serialize;
use sha2::{Digest, Sha256};

use super::mps::Broker;
use super::turn_gate::{self, Mark};

/// The wire name of the event that carries a panel.
pub const EVENT_TURN_GATE: &str = "turn:gate";

/// How long an Allow stays good for the call it was given for.
pub const ALLOW_FOR_MS: u64 = 10 * 60 * 1000;
/// How many events are kept for a window that opens while an agent needs the person.
const REPLAY_EVENTS: usize = 64;
/// How many different calls one panel lists: further ones are refused all the same, and shown as the count of the last.
const MAX_CALLS: usize = 12;
/// How much of a call's words the panel shows.
const SUMMARY_CHARS: usize = 160;
/// The fields of a call's body that say what it is about; the panel shows these and never the rest.
const SUMMARY_KEYS: &[&str] = &["agent_id", "agentid", "id", "name", "to", "target", "command", "cmd", "url", "host", "scope", "title", "file_path", "notebook_path", "query"];

/// One call the gate refused, as the panel draws it.
#[derive(Clone, Debug, Serialize, PartialEq, Eq, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct TurnGateCall {
    pub id: String,
    pub row: String,
    pub summary: String,
    pub count: u32,
}

/// An agent that needs the person as its pane and the Swarm draw it: what marked it and the calls that wait; `cleared` when it no longer does.
#[derive(Clone, Debug, Serialize, PartialEq, Eq, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct TurnGateView {
    pub block_id: String,
    pub from: String,
    pub trust: String,
    pub calls: Vec<TurnGateCall>,
    #[ts(type = r#""marked" | "cleared""#)]
    pub status: &'static str,
}

/// What the person said to a panel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Answer {
    Allow,
    Deny,
    Clear,
}

impl Answer {
    pub fn parse(word: &str) -> Option<Self> {
        match word {
            "allow" => Some(Self::Allow),
            "deny" => Some(Self::Deny),
            "clear" => Some(Self::Clear),
            _ => None,
        }
    }
}

struct Open {
    call: TurnGateCall,
    digest: String,
}

struct Grant {
    block_id: String,
    digest: String,
    until_ms: u64,
}

#[derive(Default)]
struct Panels {
    open: HashMap<String, Vec<Open>>,
    grants: Vec<Grant>,
    /// Allows of the agent's own tools that were just used: an identical question in the next moments is the same call asked twice.
    used: Vec<Grant>,
}

static PANELS: Mutex<Option<Panels>> = Mutex::new(None);

fn with_panels<T>(f: impl FnOnce(&mut Panels) -> T) -> T {
    f(PANELS.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_with(Panels::default))
}

/// Where a panel is announced, and whether the gate is asking at all.
struct Wiring {
    broker: Arc<Broker>,
    on: Box<dyn Fn() -> bool + Send + Sync>,
}

static WIRING: OnceLock<Wiring> = OnceLock::new();

/// Announce panels on `broker` from now on, while `on` says the gate is on (`shadow` or `enforce`): the windows show which agents are
/// marked in `shadow` too, and draw the panel only under `enforce`.
pub fn attach(broker: Arc<Broker>, on: impl Fn() -> bool + Send + Sync + 'static) {
    let _ = WIRING.set(Wiring { broker, on: Box::new(on) });
}

/// A JSON value as text with every object's keys in order, so two bodies that differ only in the order of their keys are the same.
fn canonical(value: &serde_json::Value) -> String {
    match value {
        serde_json::Value::Object(map) => {
            let sorted: std::collections::BTreeMap<&String, &serde_json::Value> = map.iter().collect();
            let fields: Vec<String> = sorted.iter().map(|(key, v)| format!("{}:{}", serde_json::Value::String((*key).clone()), canonical(v))).collect();
            format!("{{{}}}", fields.join(","))
        }
        serde_json::Value::Array(items) => format!("[{}]", items.iter().map(canonical).collect::<Vec<_>>().join(",")),
        other => other.to_string(),
    }
}

/// What identifies a call: its method, route and body, whatever order the body's keys came in.
pub fn call_digest(method: &str, path: &str, body: &[u8]) -> String {
    let body = serde_json::from_slice::<serde_json::Value>(body).map_or_else(|_| body.to_vec(), |v| canonical(&v).into_bytes());
    let mut hash = Sha256::new();
    for part in [method.as_bytes(), path.as_bytes(), body.as_slice()] {
        hash.update((part.len() as u64).to_le_bytes());
        hash.update(part);
    }
    format!("{:x}", hash.finalize()).chars().take(24).collect()
}

/// A call in words for the person: its route and the fields that say what it is about. Never the whole body.
pub fn summarize(path: &str, body: &[u8]) -> String {
    let mut words = vec![path.to_string()];
    if let Ok(serde_json::Value::Object(fields)) = serde_json::from_slice::<serde_json::Value>(body) {
        for key in SUMMARY_KEYS {
            let shown = match fields.get(*key) {
                Some(serde_json::Value::String(s)) => s.clone(),
                Some(v @ (serde_json::Value::Number(_) | serde_json::Value::Bool(_))) => v.to_string(),
                _ => continue,
            };
            words.push(format!("{key}={}", shown.chars().map(|c| if c.is_control() { ' ' } else { c }).take(60).collect::<String>()));
        }
    }
    words.join(" ").chars().take(SUMMARY_CHARS).collect()
}

/// Words for the person that a caller wrote about its own call, cut and cleaned as [`summarize`]'s are.
pub fn clean_words(words: &str) -> String {
    words.chars().map(|c| if c.is_control() { ' ' } else { c }).take(SUMMARY_CHARS).collect()
}

/// The panel of the agent in `block_id` as it stands.
pub fn view(block_id: &str) -> TurnGateView {
    match turn_gate::mark_of(block_id) {
        Some(Mark { from, trust, .. }) => {
            let calls = with_panels(|p| p.open.get(block_id).map(|o| o.iter().map(|o| o.call.clone()).collect::<Vec<_>>()).unwrap_or_default());
            TurnGateView { block_id: block_id.to_string(), from, trust, calls, status: "marked" }
        }
        None => TurnGateView { block_id: block_id.to_string(), from: String::new(), trust: String::new(), calls: Vec::new(), status: "cleared" },
    }
}

/// Tell the windows how the agent in `block_id` stands now. Nothing while the gate is off.
pub fn announce(block_id: &str) {
    let Some(wiring) = WIRING.get().filter(|w| (w.on)()) else { return };
    wiring.broker.publish_event::<super::mps_events::TurnGate>(&view(block_id), vec![], REPLAY_EVENTS);
}

/// The agent in `block_id` is no longer marked: its panel and the Allows it was given go.
pub fn forget(block_id: &str) {
    with_panels(|p| {
        p.open.remove(block_id);
        p.grants.retain(|g| g.block_id != block_id);
        p.used.retain(|g| g.block_id != block_id);
    });
    announce(block_id);
}

/// A call of the agent in `block_id` was refused: put it on the agent's panel (the same call again only counts) and announce it.
pub fn refused(block_id: &str, row: &str, summary: &str, digest: &str) {
    with_panels(|p| {
        let open = p.open.entry(block_id.to_string()).or_default();
        if let Some(held) = open.iter_mut().find(|o| o.digest == digest) {
            held.call.count = held.call.count.saturating_add(1);
        } else if open.len() < MAX_CALLS {
            let call = TurnGateCall { id: digest.to_string(), row: row.to_string(), summary: summary.to_string(), count: 1 };
            open.push(Open { call, digest: digest.to_string() });
        }
    });
    announce(block_id);
}

/// Whether the person allowed this call for the agent in `block_id`: if so the Allow is used up.
pub fn take_grant(block_id: &str, digest: &str, now_ms: u64) -> bool {
    with_panels(|p| {
        p.grants.retain(|g| g.until_ms > now_ms);
        match p.grants.iter().position(|g| g.block_id == block_id && g.digest == digest) {
            Some(at) => {
                p.grants.remove(at);
                true
            }
            None => false,
        }
    })
}

/// How long an Allow of one of the agent's own tools, just used, also covers the identical question: a hook that two settings sources both
/// name asks twice for one call, and the second must not refuse what the person allowed.
const SAME_CALL_MS: u64 = 2_000;

/// [`take_grant`] for a question from the hook of the agent's own tools: the Allow is used up by the first, and the identical question
/// within [`SAME_CALL_MS`] is the same call.
pub fn take_harness_grant(block_id: &str, digest: &str, now_ms: u64) -> bool {
    let same = |g: &Grant| g.block_id == block_id && g.digest == digest;
    let again = with_panels(|p| {
        p.used.retain(|g| g.until_ms > now_ms);
        p.used.iter().any(same)
    });
    if again {
        return true;
    }
    let taken = take_grant(block_id, digest, now_ms);
    if taken {
        with_panels(|p| p.used.push(Grant { block_id: block_id.to_string(), digest: digest.to_string(), until_ms: now_ms + SAME_CALL_MS }));
    }
    taken
}

/// The person's answer to the panel of the agent in `block_id`, about the call `call_id` (not used by Clear). `answered`, or `too_late`
/// when there was nothing to answer.
pub fn answer(block_id: &str, answer: Answer, call_id: &str, now_ms: u64) -> &'static str {
    let outcome = match answer {
        Answer::Clear => {
            // The mark going takes its panel and its Allows with it.
            if turn_gate::clear(block_id) { "answered" } else { "too_late" }
        }
        Answer::Allow | Answer::Deny => {
            let taken = with_panels(|p| {
                let open = p.open.get_mut(block_id)?;
                let at = open.iter().position(|o| o.call.id == call_id)?;
                let call = open.remove(at);
                if answer == Answer::Allow {
                    p.grants.push(Grant { block_id: block_id.to_string(), digest: call.digest, until_ms: now_ms + ALLOW_FOR_MS });
                }
                Some(())
            });
            announce(block_id);
            if taken.is_some() { "answered" } else { "too_late" }
        }
    };
    tracing::info!(block_id, ?answer, outcome, "[gate] the person answered an agent's panel");
    outcome
}

#[cfg(test)]
#[path = "turn_gate_panel_tests.rs"]
mod tests;
