// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
//! Shared capacity for unattended agent runs (SPEC_JOBS_AND_TEMPLATES_2026_10_24.md §5.1).
//!
//! The fleet allows [`policy::GLOBAL_LIMIT`] unattended agent runs at once. A job run is one of
//! them, except a Drone run: its Agent and Spawn blocks each hold a slot while they run, so one
//! run can start several agents at once without the fleet starting more than the limit. The slots
//! are shared by every Drone run in this instance; the ledger counts the other jobs' runs and the
//! reservations together (`admission.rs`), and a reservation is released when its block ends,
//! fails or is stopped.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use tokio::sync::Notify;

use super::policy;
use crate::backend::drone_cancel::Cancel;

/// How many slots the other unattended jobs and the reservations hold, given the reservations.
/// The ledger supplies this so a reservation sees the other jobs as well as the other runs.
pub type Occupied = Arc<dyn Fn(&HashMap<String, usize>) -> usize + Send + Sync>;

struct State {
    /// Slots held by each Drone run, by its run id (the root run when one drone calls another).
    held: HashMap<String, usize>,
}

/// The shared agent capacity of this instance.
pub struct AgentCapacity {
    limit: usize,
    occupied: Occupied,
    /// Deciding a reservation and admitting a job run use this one gate, so neither can both
    /// take the last place against the other.
    gate: Mutex<()>,
    state: Mutex<State>,
    wake: Notify,
}

/// One agent slot held by a Drone run until dropped (finished, failed, or stopped).
pub struct AgentSlot {
    capacity: Arc<AgentCapacity>,
    owner: String,
}

impl Drop for AgentSlot {
    fn drop(&mut self) {
        {
            let mut state = self.capacity.state.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(n) = state.held.get_mut(&self.owner) {
                *n -= 1;
                if *n == 0 {
                    state.held.remove(&self.owner);
                }
            }
        }
        self.capacity.wake.notify_waiters();
        // A waiting job run may now be able to start.
        super::pending_wake().notify_one();
    }
}

impl AgentCapacity {
    /// Capacity for `limit` slots, with `occupied` saying how many slots the other jobs hold
    /// given the reservations held now.
    pub fn new(limit: usize, occupied: Occupied) -> Arc<Self> {
        Arc::new(Self {
            limit,
            occupied,
            gate: Mutex::new(()),
            state: Mutex::new(State { held: HashMap::new() }),
            wake: Notify::new(),
        })
    }

    /// The job ledger's admission lock: holding it while a job run is admitted or a slot is
    /// reserved keeps the two decisions from racing for the last place.
    pub(crate) fn lock_admission(&self) -> std::sync::MutexGuard<'_, ()> {
        self.gate.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Capacity for one run alone (no other job runs count), for a run with no ledger.
    pub fn isolated() -> Arc<Self> {
        Self::new(policy::GLOBAL_LIMIT, Arc::new(|_| 0))
    }

    /// The reservations held now, by run id.
    pub fn held(&self) -> HashMap<String, usize> {
        self.state.lock().unwrap_or_else(|e| e.into_inner()).held.clone()
    }

    /// Wake the runs waiting for a slot: another job run started or ended.
    pub fn wake(&self) {
        self.wake.notify_waiters();
    }

    /// Take one slot for `owner` if the fleet limit allows it now.
    pub(crate) fn try_acquire(self: &Arc<Self>, owner: &str) -> Option<AgentSlot> {
        let _gate = self.lock_admission();
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let mut after = state.held.clone();
        *after.entry(owner.to_string()).or_default() += 1;
        if (self.occupied)(&after) > self.limit {
            return None;
        }
        state.held = after;
        drop(state);
        Some(AgentSlot { capacity: self.clone(), owner: owner.to_string() })
    }

    /// Wait for one slot for `owner`, or `None` when `cancel` stops the wait first.
    pub async fn acquire(self: &Arc<Self>, owner: &str, cancel: &Cancel) -> Option<AgentSlot> {
        loop {
            if cancel.is_cancelled() {
                return None;
            }
            let notified = self.wake.notified();
            tokio::pin!(notified);
            // Register before checking again, so a release between the try and the wait is not lost.
            let _ = notified.as_mut().enable();
            if let Some(slot) = self.try_acquire(owner) {
                return Some(slot);
            }
            tokio::select! {
                biased;
                () = cancel.cancelled() => return None,
                () = notified.as_mut() => {}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn counted(limit: usize) -> (Arc<AgentCapacity>, Arc<AtomicUsize>) {
        let peak = Arc::new(AtomicUsize::new(0));
        let seen = peak.clone();
        let occupied: Occupied = Arc::new(move |held| {
            let total: usize = held.values().sum();
            if total <= limit {
                seen.fetch_max(total, Ordering::SeqCst);
            }
            total
        });
        (AgentCapacity::new(limit, occupied), peak)
    }

    #[tokio::test]
    async fn slots_are_shared_and_limited_across_runs() {
        let (capacity, peak) = counted(3);
        let cancel = Cancel::default();
        let a1 = capacity.acquire("run-a", &cancel).await.expect("slot");
        let a2 = capacity.acquire("run-a", &cancel).await.expect("slot");
        let b1 = capacity.acquire("run-b", &cancel).await.expect("slot");
        assert!(capacity.try_acquire("run-b").is_none(), "the fleet limit holds across runs");
        assert_eq!(peak.load(Ordering::SeqCst), 3);

        drop(a1);
        assert_eq!(capacity.held().get("run-a"), Some(&1));
        let b2 = capacity.acquire("run-b", &cancel).await.expect("a released slot is taken");
        assert_eq!(capacity.held().get("run-b"), Some(&2));
        drop((a2, b1, b2));
        assert!(capacity.held().is_empty(), "all released");
    }

    #[tokio::test]
    async fn a_waiting_run_is_woken_when_a_slot_is_released() {
        let (capacity, _) = counted(1);
        let cancel = Cancel::default();
        let holder = capacity.acquire("run-a", &cancel).await.expect("slot");
        let waiting = {
            let capacity = capacity.clone();
            let cancel = cancel.clone();
            tokio::spawn(async move { capacity.acquire("run-b", &cancel).await })
        };
        tokio::task::yield_now().await;
        assert!(!waiting.is_finished(), "no slot yet");
        drop(holder);
        let got = tokio::time::timeout(std::time::Duration::from_secs(2), waiting)
            .await
            .expect("woken")
            .expect("task")
            .expect("slot");
        assert_eq!(capacity.held().get("run-b"), Some(&1));
        drop(got);
    }

    #[tokio::test]
    async fn a_waiting_run_stops_when_cancelled() {
        let (capacity, _) = counted(1);
        let holder = capacity.acquire("run-a", &Cancel::default()).await.expect("slot");
        let cancel = Cancel::default();
        let waiting = {
            let capacity = capacity.clone();
            let cancel = cancel.clone();
            tokio::spawn(async move { capacity.acquire("run-b", &cancel).await })
        };
        tokio::task::yield_now().await;
        cancel.cancel("stopped");
        assert!(tokio::time::timeout(std::time::Duration::from_secs(2), waiting).await.expect("stopped").expect("task").is_none());
        drop(holder);
        assert!(capacity.held().is_empty());
    }
}
