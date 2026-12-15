// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Which agents are lost enough to be proposed for retirement
//! (docs/specs/SPEC_POLLINATION_BETWEEN_AGENTS_AND_RETIRING_LOST_ONES_2026_12_14.md §9.2, build step R1).
//!
//! A pure decision over facts the caller reads (the agent's state, its seat, its tasks, how long it has been idle), so every
//! rule is tested without a machine. It reads nothing, asks no model and retires nothing: a candidate is only a proposal,
//! which starts a visible countdown that anyone can stop.

/// An agent with no seat that has been idle this long is a candidate.
pub const NO_SEAT_IDLE_DAYS: i64 = 14;
/// An agent with a seat, this long (a seat is a reason to keep it, so the wait is longer).
pub const SEAT_IDLE_DAYS: i64 = 30;
/// A spawned worker whose task is finished, once it has been stopped this long.
pub const FINISHED_WORKER_STOPPED_DAYS: i64 = 7;
/// After someone presses Keep, the agent is not proposed again for this long.
pub const KEEP_BLOCK_DAYS: i64 = 90;
/// How long a proposal shows before the retirement happens.
pub const COUNTDOWN_HOURS: i64 = 24;

const DAY_MS: i64 = 24 * 60 * 60 * 1000;

/// The idle thresholds, in days. They are settings in the build's later steps; these are the defaults.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Thresholds {
    pub no_seat_idle_days: i64,
    pub seat_idle_days: i64,
    pub finished_worker_stopped_days: i64,
}

impl Default for Thresholds {
    fn default() -> Self {
        Self { no_seat_idle_days: NO_SEAT_IDLE_DAYS, seat_idle_days: SEAT_IDLE_DAYS, finished_worker_stopped_days: FINISHED_WORKER_STOPPED_DAYS }
    }
}

/// What is true of one agent definition on this machine.
#[derive(Debug, Clone, Default)]
pub struct Facts {
    /// A pane runs it now.
    pub running: bool,
    /// It holds a task, or a task of the Kanban is open for it.
    pub holds_task: bool,
    /// Some seat names it as its lead.
    pub is_lead: bool,
    /// It has the `super` role.
    pub is_super: bool,
    /// A user-owned definition on this machine: not a template, not another person's agent.
    pub user_owned: bool,
    /// AgentMux's own rules refuse to delete it (a built-in).
    pub delete_refused: bool,
    pub has_seat: bool,
    /// It was spawned as a leader's worker.
    pub spawned_worker: bool,
    /// Its task is finished (the worker rule needs it).
    pub worker_task_finished: bool,
    /// When it last ran or was used, in ms; `None` when that is not known, which never makes a candidate.
    pub idle_since_ms: Option<i64>,
    /// When it was last stopped, in ms.
    pub stopped_since_ms: Option<i64>,
}

/// Why an agent is a candidate.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Why {
    NoSeatIdle { days: i64 },
    SeatIdle { days: i64 },
    FinishedWorker { days: i64 },
}

impl Why {
    /// The sentence the countdown shows.
    pub fn sentence(&self) -> String {
        match self {
            Why::NoSeatIdle { days } => format!("idle for {days} days, with no seat"),
            Why::SeatIdle { days } => format!("idle for {days} days"),
            Why::FinishedWorker { days } => format!("a worker whose task ended, stopped for {days} days"),
        }
    }
}

/// Whole days from `since` to `now`, or `None` when `since` is in the future (a clock that moved back is never idle).
fn days_since(since: i64, now_ms: i64) -> Option<i64> {
    let gap = now_ms.checked_sub(since)?;
    (gap >= 0).then_some(gap / DAY_MS)
}

/// Whether the agent is a candidate for retirement now, and why or why not (`Err` is a short reason, for tests and for a
/// "why was this not proposed" line).
pub fn candidate(f: &Facts, t: &Thresholds, now_ms: i64) -> Result<Why, &'static str> {
    if f.running {
        return Err("it is running");
    }
    if f.holds_task {
        return Err("it holds a task");
    }
    if f.is_lead {
        return Err("it is some seat's lead");
    }
    if f.is_super {
        return Err("it is the super agent");
    }
    if !f.user_owned {
        return Err("it is a template or another person's agent");
    }
    if f.delete_refused {
        return Err("AgentMux's own rules keep it");
    }
    if f.spawned_worker && f.worker_task_finished {
        if let Some(days) = f.stopped_since_ms.and_then(|s| days_since(s, now_ms)).filter(|d| *d >= t.finished_worker_stopped_days) {
            return Ok(Why::FinishedWorker { days });
        }
    }
    let Some(idle) = f.idle_since_ms.and_then(|s| days_since(s, now_ms)) else {
        return Err("how long it has been idle is not known");
    };
    let limit = if f.has_seat { t.seat_idle_days } else { t.no_seat_idle_days };
    if idle < limit {
        return Err("it has not been idle long enough");
    }
    Ok(if f.has_seat { Why::SeatIdle { days: idle } } else { Why::NoSeatIdle { days: idle } })
}

#[cfg(test)]
#[path = "agent_retire_rules_tests.rs"]
mod tests;
