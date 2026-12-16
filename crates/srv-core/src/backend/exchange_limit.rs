// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A limit on how long two agents may message each other with nobody else involved.
//!
//! Every message that wants an answer starts a turn in its recipient, and the answer starts one in the sender, so two agents
//! can keep each other busy without end. `ack_policy` refuses the empty replies; this refuses the substantive ones once a pair
//! has exchanged more than [`DEFAULT_MAX`] turn-starting messages in [`DEFAULT_WINDOW_MINUTES`] minutes with no person and no
//! Kanban action in between. Counted at the sender's srv, for every message it sends (to a pane here, to another computer, to
//! the cloud relay).
//!
//! What starts a count again: a person's message to either agent (typed, a Swarm broadcast), a Kanban action by either agent, a
//! message to either agent from its leader, or the window passing. Memory only: a restart forgets.

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};

/// The setting: the most turn-starting messages one pair may exchange in the window (`0` turns the limit off).
pub const SETTING_MAX: &str = "message:exchange_limit_max";
/// The setting: the window, in minutes.
pub const SETTING_WINDOW_MINUTES: &str = "message:exchange_limit_window_minutes";

pub const DEFAULT_MAX: usize = 12;
pub const DEFAULT_WINDOW_MINUTES: i64 = 15;
/// Pairs and agents kept before the stale ones are dropped.
const MAX_KEPT: usize = 4096;
/// How many of the last message ids a note names.
const LAST_IDS: usize = 3;

/// The numbers in force.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    pub max: usize,
    pub window_ms: i64,
}

/// The limits the settings give: the defaults when a setting is absent or not a whole number above zero (the window), or off
/// when the maximum is `0`.
pub fn limits(extra: &HashMap<String, serde_json::Value>) -> Limits {
    let max = extra.get(SETTING_MAX).and_then(serde_json::Value::as_u64).map_or(DEFAULT_MAX, |m| m as usize);
    let minutes = extra.get(SETTING_WINDOW_MINUTES).and_then(serde_json::Value::as_i64).filter(|m| *m > 0).unwrap_or(DEFAULT_WINDOW_MINUTES);
    Limits { max, window_ms: minutes * 60_000 }
}

/// What counting one more message found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    /// Within the limit: the message is counted.
    Counted,
    /// Over it: the message is not counted and must not be sent. `first` is true the first time this pair trips in a window,
    /// so the leaders are told once.
    Tripped { count: usize, last_ids: Vec<String>, first: bool },
}

#[derive(Default)]
pub struct Exchanges {
    /// The two agents (sorted) -> when each turn-starting message between them was sent, and its id.
    log: HashMap<(String, String), Vec<(i64, String)>>,
    /// An agent -> when something last started its pairs' counts again.
    floors: HashMap<String, i64>,
    /// The two agents -> when their trip was told to the leaders.
    told: HashMap<(String, String), i64>,
}

fn pair(a: &str, b: &str) -> (String, String) {
    if a <= b {
        (a.to_string(), b.to_string())
    } else {
        (b.to_string(), a.to_string())
    }
}

impl Exchanges {
    /// A reason to start `agent`'s counts again, at `now`.
    pub fn reset(&mut self, agent: &str, now: i64) {
        self.floors.insert(agent.to_string(), now);
        if self.floors.len() > MAX_KEPT {
            let cut = now.saturating_sub(24 * 60 * 60 * 1000);
            self.floors.retain(|_, at| *at >= cut);
        }
    }

    /// Counts a turn-starting message `msg_id` between `a` and `b` at `now`. `extra_floor` is a reset the caller knows of that
    /// this table does not (a person speaking in either agent's pane).
    pub fn admit(&mut self, a: &str, b: &str, msg_id: &str, now: i64, limits: Limits, extra_floor: i64) -> Verdict {
        if limits.max == 0 || a.is_empty() || b.is_empty() || a == b {
            return Verdict::Counted;
        }
        let key = pair(a, b);
        let floor = self.floors.get(a).copied().unwrap_or(0).max(self.floors.get(b).copied().unwrap_or(0)).max(extra_floor);
        let start = now.saturating_sub(limits.window_ms).max(floor);
        let sent = self.log.entry(key.clone()).or_default();
        sent.retain(|(at, _)| *at >= start);
        if sent.len() >= limits.max {
            let last_ids = sent.iter().rev().take(LAST_IDS).map(|(_, id)| id.clone()).collect();
            let count = sent.len();
            let first = self.told.get(&key).is_none_or(|at| *at < start);
            if first {
                self.told.insert(key, now);
            }
            return Verdict::Tripped { count, last_ids, first };
        }
        sent.push((now, msg_id.to_string()));
        self.told.remove(&key);
        if self.log.len() > MAX_KEPT {
            let cut = now.saturating_sub(limits.window_ms);
            self.log.retain(|_, v| v.last().is_some_and(|(at, _)| *at >= cut));
            self.told.retain(|_, at| *at >= cut);
        }
        Verdict::Counted
    }
}

static EXCHANGES: LazyLock<Mutex<Exchanges>> = LazyLock::new(Default::default);
/// A pane -> when a person last spoke in it.
static SPOKE_IN: LazyLock<Mutex<HashMap<String, i64>>> = LazyLock::new(Default::default);

/// A reason to start `agent`'s counts again (a Kanban action, a message from its leader).
pub fn reset(agent: &str) {
    EXCHANGES.lock().unwrap_or_else(|e| e.into_inner()).reset(agent, agentmux_common::time::now_ms());
}

/// The person spoke in the pane `block_id` (typed there, or a Swarm broadcast).
pub fn person_spoke(block_id: &str) {
    let mut spoke = SPOKE_IN.lock().unwrap_or_else(|e| e.into_inner());
    spoke.insert(block_id.to_string(), agentmux_common::time::now_ms());
    if spoke.len() > MAX_KEPT {
        let cut = agentmux_common::time::now_ms().saturating_sub(24 * 60 * 60 * 1000);
        spoke.retain(|_, at| *at >= cut);
    }
}

/// When a person last spoke in any of `blocks`, in ms (`0`: never).
pub fn last_spoke_in(blocks: &[String]) -> i64 {
    let spoke = SPOKE_IN.lock().unwrap_or_else(|e| e.into_inner());
    blocks.iter().filter_map(|b| spoke.get(b)).copied().max().unwrap_or(0)
}

/// [`Exchanges::admit`] on the process-wide table.
pub fn admit(a: &str, b: &str, msg_id: &str, limits: Limits, extra_floor: i64) -> Verdict {
    EXCHANGES.lock().unwrap_or_else(|e| e.into_inner()).admit(a, b, msg_id, agentmux_common::time::now_ms(), limits, extra_floor)
}

#[cfg(test)]
#[path = "exchange_limit_tests.rs"]
mod tests;
