// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! One turn start at a time for each agent pane, in the order they came.
//!
//! A start reads the stores, the vault and sometimes a keychain before any process runs, so two starts for one pane can
//! pass each other on the way. Here each takes a place first. A start that may wait ([`enter`]) waits for its turn. One
//! made while the reactive handler's lock is held (`token_warmup::without_waiting`) never waits: it is refused, and its
//! message is held and sent again, behind what is already there.
//!
//! - A start that fails fails what was waiting behind it, without a try of its own, and keeps deliveries held until a
//!   retry is due.
//! - A stop somebody chose, or a closing pane, ends every start that has a place, and held messages don't start the agent
//!   again by themselves. AgentMux's own stops are not marked here: a message may start the agent again.

use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use tokio::sync::OwnedMutexGuard;

/// How the refusal of a start that would have to wait for another one begins.
const BUSY: &str = "the agent is starting";
/// How the refusal of a start behind a failed one begins.
const AFTER_A_FAILED_START: &str = "a start before this one failed";
/// How the refusal of a start the agent was stopped during begins.
const STOPPED: &str = "the agent was stopped while this was starting";

const FIRST_RETRY: Duration = Duration::from_secs(30);
const LONGEST_RETRY: Duration = Duration::from_secs(300);

/// Whether `error` is this queue's refusal: nothing is wrong with the message, which waits and is sent again.
pub fn is_refusal(error: &str) -> bool {
    [BUSY, AFTER_A_FAILED_START, STOPPED].iter().any(|start| error.starts_with(start))
}

#[derive(Default)]
struct Pane {
    /// Held by the start under way. A tokio mutex serves its waiters in the order they asked.
    gate: Arc<tokio::sync::Mutex<()>>,
    /// Starts that have a place: the one under way and those waiting.
    places: usize,
    stops: u64,
    halted: bool,
    failures: u64,
    last_failure: String,
    retry_at: Option<Instant>,
    retry_after: Duration,
    /// Something was refused and is held, so the replay is woken when the pane is free.
    refused: bool,
}

impl Pane {
    fn backing_off(&self) -> bool {
        self.retry_at.is_some_and(|at| at > Instant::now())
    }
}

static PANES: LazyLock<Mutex<HashMap<String, Pane>>> = LazyLock::new(Default::default);

fn panes() -> MutexGuard<'static, HashMap<String, Pane>> {
    PANES.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A start's place in its pane's queue. Dropping it lets the next one go.
pub struct Turn {
    block_id: String,
    stops_seen: u64,
    failures_seen: u64,
    guard: Option<OwnedMutexGuard<()>>,
}

/// Takes a place for a start of the agent in `block_id` and returns when it may go.
pub async fn enter(block_id: &str) -> Result<Turn, String> {
    if !crate::identity::token_warmup::may_wait() {
        return take_now(block_id);
    }
    let (mut turn, gate) = place(block_id);
    turn.guard = Some(gate.lock_owned().await);
    let panes = panes();
    let pane = panes.get(block_id);
    if pane.is_some_and(|p| p.stops != turn.stops_seen) {
        drop(panes);
        return Err(format!("{STOPPED}, try again shortly"));
    }
    if let Some(pane) = pane.filter(|p| p.failures != turn.failures_seen) {
        let error = format!("{AFTER_A_FAILED_START}, try again shortly: {}", pane.last_failure);
        drop(panes);
        return Err(error);
    }
    drop(panes);
    Ok(turn)
}

/// A place only if the start can go now: nothing has one, and no retry is being waited for.
fn take_now(block_id: &str) -> Result<Turn, String> {
    {
        let mut panes = panes();
        let pane = panes.entry(block_id.to_string()).or_default();
        let refusal = if pane.places > 0 {
            Some(BUSY)
        } else {
            pane.backing_off().then_some(AFTER_A_FAILED_START)
        };
        if let Some(refusal) = refusal {
            pane.refused = true;
            return Err(format!("{refusal}, try again shortly"));
        }
    }
    let (mut turn, gate) = place(block_id);
    // Taken between the look and here: refused like any other busy pane, and the place is given back on drop.
    turn.guard = Some(gate.try_lock_owned().map_err(|_| format!("{BUSY}, try again shortly"))?);
    Ok(turn)
}

fn place(block_id: &str) -> (Turn, Arc<tokio::sync::Mutex<()>>) {
    let mut panes = panes();
    let pane = panes.entry(block_id.to_string()).or_default();
    pane.places += 1;
    let turn = Turn { block_id: block_id.to_string(), stops_seen: pane.stops, failures_seen: pane.failures, guard: None };
    (turn, pane.gate.clone())
}

impl Turn {
    /// `Err` once the agent has been stopped since this start took its place.
    pub fn check_stopped(&self) -> Result<(), String> {
        if panes().get(&self.block_id).is_some_and(|p| p.stops != self.stops_seen) {
            return Err(format!("{STOPPED}, try again shortly"));
        }
        Ok(())
    }

    /// The start went through: deliveries flow again.
    pub fn started(&self) {
        if let Some(pane) = panes().get_mut(&self.block_id) {
            pane.halted = false;
            pane.retry_at = None;
            pane.retry_after = Duration::ZERO;
        }
    }

    /// The start failed with `error`: what waits behind it doesn't try, and deliveries are held until a retry is due.
    pub fn failed(&self, error: &str) {
        if let Some(pane) = panes().get_mut(&self.block_id) {
            pane.failures += 1;
            pane.last_failure = error.to_string();
            pane.retry_after = (pane.retry_after * 2).clamp(FIRST_RETRY, LONGEST_RETRY);
            pane.retry_at = Some(Instant::now() + pane.retry_after);
        }
    }
}

impl Drop for Turn {
    fn drop(&mut self) {
        self.guard = None;
        let wake = panes().get_mut(&self.block_id).is_some_and(|pane| {
            pane.places = pane.places.saturating_sub(1);
            pane.places == 0 && std::mem::take(&mut pane.refused)
        });
        if wake {
            crate::backend::reactive::held_jekt_wake().notify_one();
        }
    }
}

/// A person or an agent stopped the agent in `block_id`, or its pane is closing.
pub fn stop(block_id: &str) {
    let mut panes = panes();
    let pane = panes.entry(block_id.to_string()).or_default();
    pane.stops += 1;
    pane.halted = true;
    pane.retry_at = None;
    pane.retry_after = Duration::ZERO;
}

/// How often the agent in `block_id` has been stopped: for a start that is queued from a task of its own.
pub fn stops(block_id: &str) -> u64 {
    panes().get(block_id).map_or(0, |p| p.stops)
}

/// Something new was sent to a stopped agent, so what is held for it may go again, ahead of the new message.
pub fn resume(block_id: &str) {
    if let Some(pane) = panes().get_mut(block_id) {
        pane.halted = false;
    }
}

/// Whether a new message for the agent in `block_id` has to be held: a start has a place, or a retry is being waited for.
/// Asking counts as holding one, so the replay is woken when the pane is free.
pub fn holds_new(block_id: &str) -> bool {
    panes().get_mut(block_id).is_some_and(|pane| {
        let holds = pane.places > 0 || pane.backing_off();
        pane.refused |= holds;
        holds
    })
}

/// Whether a retry is being waited for after a failed start.
pub fn backing_off(block_id: &str) -> bool {
    panes().get(block_id).is_some_and(Pane::backing_off)
}

/// Whether the agent in `block_id` was stopped and nothing has started it or been sent to it since, with no process of
/// its own running: what is held for it stays held.
pub fn left_stopped(block_id: &str) -> bool {
    panes().get(block_id).is_some_and(|p| p.halted)
        && !crate::backend::blockcontroller::get_controller(block_id)
            .is_some_and(|c| c.get_runtime_status().shellprocstatus == crate::backend::blockcontroller::STATUS_RUNNING)
}

#[cfg(test)]
#[path = "start_queue_tests.rs"]
mod tests;
