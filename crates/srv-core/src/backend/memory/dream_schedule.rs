// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Which queued dream runs next, and why a dream waits (SPEC_DREAMS §3, §5).
//!
//! A trigger only adds a dream to the queue; this module decides whether a queued dream may run now. It is a pure
//! decision over facts the caller reads (the person's activity, the host's load, the queue, the memory), so every rule
//! is tested without a machine and the caller's loop stays small. It reads nothing and runs nothing.
//!
//! Not here yet (step 4 of the build): the pull-forward into a quota window about to reset, and the cheaper-route
//! choice beyond the `cheaper_route` flag below.

use std::collections::HashMap;

use crate::backend::storage::dreams::{memory_kind, trigger, Dream};

/// What is true of the machine and the settings right now.
#[derive(Debug, Clone, Copy, Default)]
pub struct Signals {
    /// The switch "Pause all dreams": holds every queued pass and keeps the queue.
    pub paused: bool,
    /// A pass is running: one at a time.
    pub pass_running: bool,
    /// The person has used the keyboard or mouse in the last minute.
    pub person_active: bool,
    /// The host-pressure signal says the machine is busy.
    pub host_under_load: bool,
    /// The account the pass would use is short of quota.
    pub account_short: bool,
    /// The person set a cheaper route (the API account or a cheaper model), so a short account does not hold a pass.
    pub cheaper_route: bool,
    /// The most one agent's passes may spend a day, in millionths of a dollar; `None` is no cap.
    pub daily_cap_micro_usd: Option<u64>,
    /// The most all agents' passes may spend in a day on the private route, in millionths of a dollar; `None` is no cap.
    pub fleet_cap_micro_usd: Option<u64>,
    /// What all agents' passes spent in the last day, in millionths of a dollar.
    pub fleet_spent_micro_usd: u64,
}

/// One queued dream and the facts about its memory.
#[derive(Debug, Clone)]
pub struct Candidate<'a> {
    pub dream: &'a Dream,
    /// The agent is in a turn now (only an `idle` dream waits for it to end).
    pub agent_mid_turn: bool,
    /// A memory version was written since the last pass.
    pub memory_changed: bool,
    /// The agent has session text since the last pass.
    pub new_session_text: bool,
    /// How many `__conflict_` copies the memory holds: the clearest thing a pass can tidy.
    pub conflict_copies: usize,
    pub memory_bytes: u64,
    /// What this agent's passes spent today, in millionths of a dollar.
    pub spent_today_micro_usd: u64,
}

/// Why a dream waits. The strings are what the entry shows.
pub mod hold {
    pub const PAUSED: &str = "dreams are paused";
    pub const RUNNING: &str = "another pass is running";
    pub const PERSON_ACTIVE: &str = "you are using the machine";
    pub const HOST_LOAD: &str = "the machine is busy";
    pub const QUOTA: &str = "the account is short of quota";
    pub const UNCHANGED: &str = "nothing new since the last pass";
    pub const MID_TURN: &str = "the agent is in a turn";
    pub const DAILY_CAP: &str = "this agent's daily spend cap is reached";
    /// All agents' passes reached the day's budget on the private route; the rest wait and go first the next day.
    pub const NIGHTLY: &str = "nightly budget";
    /// A pass spent its whole budget on the proposer's call, so the check was not made and nothing was applied.
    pub const PASS_BUDGET: &str = "this pass reached its budget before the check";
    /// The check's answer alone could cost more than a pass may spend, so nothing was called.
    pub const CHECKER_TOO_DEAR: &str = "the check model could cost more than one pass may spend: choose a cheaper one (dreams:checkmodel)";
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    Run,
    Hold(&'static str),
}

/// May this dream run now, and if not, why.
///
/// A dream the person asked for ("Dream now") ignores the rules about their own activity, the host's load, an agent
/// mid-turn and an unchanged memory: they asked for it. It still waits for a pause, a pass already running, the
/// account's quota and the daily cap.
pub fn verdict(c: &Candidate, s: &Signals) -> Verdict {
    if s.paused {
        return Verdict::Hold(hold::PAUSED);
    }
    if s.pass_running {
        return Verdict::Hold(hold::RUNNING);
    }
    if s.account_short && !s.cheaper_route {
        return Verdict::Hold(hold::QUOTA);
    }
    if s.daily_cap_micro_usd.is_some_and(|cap| c.spent_today_micro_usd >= cap) {
        return Verdict::Hold(hold::DAILY_CAP);
    }
    if s.fleet_cap_micro_usd.is_some_and(|cap| s.fleet_spent_micro_usd >= cap) {
        return Verdict::Hold(hold::NIGHTLY);
    }
    if c.dream.trigger_kind == trigger::PERSON {
        return Verdict::Run;
    }
    if s.person_active {
        return Verdict::Hold(hold::PERSON_ACTIVE);
    }
    if s.host_under_load {
        return Verdict::Hold(hold::HOST_LOAD);
    }
    if !c.memory_changed && !c.new_session_text {
        return Verdict::Hold(hold::UNCHANGED);
    }
    if c.dream.trigger_kind == trigger::IDLE && c.agent_mid_turn {
        return Verdict::Hold(hold::MID_TURN);
    }
    Verdict::Run
}

/// The index of the dream to run next among those that may run now, or `None`. Order of value: one a person asked for,
/// then Global Memory, then the memory with the most conflict copies, then the largest, then the oldest.
pub fn pick(candidates: &[Candidate], s: &Signals) -> Option<usize> {
    candidates
        .iter()
        .enumerate()
        .filter(|(_, c)| verdict(c, s) == Verdict::Run)
        .min_by_key(|(_, c)| {
            (
                c.dream.trigger_kind != trigger::PERSON,
                c.dream.memory_kind != memory_kind::GLOBAL,
                std::cmp::Reverse(c.conflict_copies),
                std::cmp::Reverse(c.memory_bytes),
                c.dream.created_at_ms,
                c.dream.id.clone(),
            )
        })
        .map(|(i, _)| i)
}

/// How long after the person last typed to an agent they still count as using the machine.
pub const PERSON_ACTIVE_WINDOW_MS: i64 = 5 * 60_000;
/// The processor use, in percent of all cores, from which the machine counts as busy.
pub const HOST_BUSY_CPU_PERCENT: f32 = 80.0;
/// The share of memory that must be free: below one in ten the machine counts as busy.
pub const HOST_MIN_FREE_MEMORY_DIVISOR: u64 = 10;

/// Whether the person is using the machine: they typed to an agent in the last `PERSON_ACTIVE_WINDOW_MS`. A time in the
/// future (a clock that moved back) counts as active; no input yet since srv started does not.
pub fn person_active(last_typed_ms: Option<i64>, now_ms: i64) -> bool {
    last_typed_ms.is_some_and(|at| now_ms.saturating_sub(at) < PERSON_ACTIVE_WINDOW_MS)
}

/// Whether the machine is too busy for a background pass: processor use at or over `HOST_BUSY_CPU_PERCENT`, or less than a
/// tenth of its memory free. A machine that reports no memory (`total_bytes` of 0) is judged by its processor alone.
pub fn host_under_load(cpu_percent: f32, available_bytes: u64, total_bytes: u64) -> bool {
    cpu_percent >= HOST_BUSY_CPU_PERCENT || (total_bytes > 0 && available_bytes < total_bytes / HOST_MIN_FREE_MEMORY_DIVISOR)
}

/// Whether the nightly sweep (T4) is due for a memory: its last sweep was on an earlier local day. Days are counted
/// in the person's local time by the caller, so the sweep follows their day, not UTC.
pub fn nightly_due(last_sweep_local_day: Option<i64>, today_local_day: i64) -> bool {
    last_sweep_local_day.is_none_or(|d| d < today_local_day)
}

/// How long after an agent's last turn it counts as idle (T2).
pub const IDLE_AFTER_MS: i64 = 30 * 60_000;
/// Enough has built up (T3): this many memory versions, or this many changed bytes, since the last pass.
pub const BUILT_UP_VERSIONS: usize = 5;
pub const BUILT_UP_BYTES: u64 = 8 * 1024;

/// Whether an agent has been idle long enough for T2. One whose last turn cannot be told is not.
pub fn idle_due(last_turn_ms: Option<i64>, now_ms: i64) -> bool {
    last_turn_ms.is_some_and(|at| now_ms.saturating_sub(at) >= IDLE_AFTER_MS)
}

/// Whether enough has built up in a memory for T3.
pub fn built_up(versions: usize, changed_bytes: u64) -> bool {
    versions >= BUILT_UP_VERSIONS || changed_bytes >= BUILT_UP_BYTES
}

/// How much of a note one version changed: the bytes of the lines it added or of the lines it took away, whichever is
/// more, each line counted as often as it occurs. A line moved is no change.
pub fn changed_bytes(old: &str, new: &str) -> u64 {
    let mut count: HashMap<&str, i64> = HashMap::new();
    for line in old.lines() {
        *count.entry(line).or_default() -= 1;
    }
    for line in new.lines() {
        *count.entry(line).or_default() += 1;
    }
    let (mut added, mut removed) = (0u64, 0u64);
    for (line, n) in count {
        let bytes = (line.len() as u64).saturating_mul(n.unsigned_abs());
        if n > 0 {
            added += bytes;
        } else {
            removed += bytes;
        }
    }
    added.max(removed)
}

#[cfg(test)]
#[path = "dream_schedule_tests.rs"]
mod tests;
