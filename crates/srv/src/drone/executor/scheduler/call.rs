// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A Drone block: a step that is another drone
//! (docs/specs/SPEC_DRONE_GENERAL_AUTOMATION_2026_11_11.md §3.5).
//!
//! The callee runs inside the caller's run, on the caller's remaining budget and
//! under its cancel, so it cannot spend more than the run that called it and
//! stopping the run stops it. It is a child run with an id of its own, announced
//! by `ChildStarted` and `ChildEnded`; it keeps no checkpoints of its own, because
//! the block is a step with effects (the callee may do anything): a restart that
//! finds it running asks what to do with it, as for any such step. What the callee's
//! Response says is the block's `value`, and it is outside text (tainted): the
//! boundary does not yet promise any value is clean.
//!
//! A drone cannot call itself, directly or through the drones it calls, and calls
//! nest at most [`MAX_DEPTH`] deep.

use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use serde_json::{json, Value};
use tokio::sync::mpsc;

use super::{Limits, Scheduler};
use crate::drone::executor::blocks::call as config;
use crate::drone::executor::engine::{Cancel, RunEnd, RunEvent};
use crate::backend::storage::drone_types::BlockState;
use crate::drone::types::FlowNode;

/// The deepest a chain of calls may go, the first drone counted.
pub(crate) const MAX_DEPTH: usize = 4;

/// What the callee may be given, as JSON: the same limit as a run's own input.
const MAX_INPUT_BYTES: usize = 64 * 1024;

impl<'a> Scheduler<'a> {
    /// Call the drone `node` names and give what it came to. It is boxed, because a
    /// callee can call too: a future that runs a run that can run it cannot say it is
    /// `Send` without help.
    pub(super) fn run_call<'s>(&'s mut self, node: &'a FlowNode) -> Pin<Box<dyn Future<Output = Result<Value, String>> + Send + 's>>
    where
        'a: 's,
    {
        Box::pin(self.call(node))
    }

    async fn call(&mut self, node: &'a FlowNode) -> Result<Value, String> {
        let id = node.id.as_str();
        let spec = config::parse(node)?;
        let lookup = self.lookup.clone().ok_or_else(|| format!("{id}: there are no drones to call from here"))?;

        // The drones above this one, then this one: none may be called again.
        let mut chain = self.chain.clone();
        chain.push(self.scope.drone_id.clone());
        if chain.contains(&spec.drone) {
            return Err(format!("{id}: drone {} cannot be called from {}: it is already running above it ({})", spec.drone, self.scope.drone_id, chain.join(" > ")));
        }
        if chain.len() >= MAX_DEPTH {
            return Err(format!("{id}: drones call at most {MAX_DEPTH} deep, and this is the {} ({})", chain.len(), chain.join(" > ")));
        }
        let (graph, version) = lookup.graph(&spec.drone, spec.version)?;

        let inputs: serde_json::Map<String, Value> = spec.inputs.iter().map(|(name, template)| (name.clone(), self.scope.value_of(template))).collect();
        let inputs = Value::Object(inputs);
        let size = inputs.to_string().len();
        if size > MAX_INPUT_BYTES {
            return Err(format!("{id}: the inputs are {size} bytes; at most {MAX_INPUT_BYTES}"));
        }

        // The callee has what the caller has left of its cap. Its cancel is its own, so that it can be
        // stopped when the call is dropped (the block ran out of its own time), and it follows the caller.
        let remaining = remaining_cap(self.run_cap_usd, self.spent);
        let child_cancel = Cancel::default();
        let _stop = StopWith::new(self.cancel.clone(), child_cancel.clone());
        let limits = Limits {
            run_cap_usd: remaining,
            cancel: child_cancel,
            persist: None,
            chain,
            lookup: Some(Arc::clone(&lookup)),
            replay: None,
            capacity: Some(Arc::clone(&self.capacity)),
            capacity_owner: Some(self.capacity_owner.clone()),
        };
        let child_id = uuid::Uuid::new_v4().to_string();
        let _ = self.tx.send(RunEvent::ChildStarted {
            run_id: self.run_id.to_string(),
            block_id: id.to_string(),
            child_run_id: child_id.clone(),
            drone_id: spec.drone.clone(),
            version,
        });

        // The callee runs as a task of its own: its own events and block states are not the
        // caller's and go nowhere, and a stop (the shared cancel) reaches it wherever it is.
        // It announces its own end, so that is said even when the caller is stopped first.
        let (parent_tx, run_id, block_id) = (self.tx.clone(), self.run_id.to_string(), id.to_string());
        let (drone, callee_run) = (spec.drone.clone(), child_id.clone());
        let late = Arc::clone(&self.late_spend);
        late.start(&child_id, id);
        let task = tokio::spawn(crate::drone::executor::blocks::agent::with_this_cli(async move {
            let (tx, rx) = mpsc::unbounded_channel();
            // Only its waits are said, as the call block's own: the key of a wait on an event is what ends it.
            let said = tokio::spawn(say_waits(rx, parent_tx.clone(), run_id.clone(), block_id.clone()));
            let states = Arc::new(tokio::sync::Mutex::new(HashMap::new()));
            let (ended, spent) = super::execute_costed(&callee_run, (&graph, inputs, limits, &drone), &tx, &states).await;
            // A step of the callee's that did not say its cost: `spent` is not all of what it spent.
            let unsaid = states.lock().await.values().any(|s| s.output.as_ref().and_then(|o| o.get("cost_usd")).is_some_and(Value::is_null));
            drop(tx);
            let _ = said.await;
            let status = match &ended {
                Ok(_) => "done",
                Err(RunEnd::Failed(_)) => "failed",
                Err(RunEnd::Cancelled(_)) => "cancelled",
            };
            // What it spent is the caller, and if the caller has gone on without waiting (the call ran out
            // of its time) it is counted from here, at its next block.
            let _ = parent_tx.send(RunEvent::ChildEnded { run_id, block_id, child_run_id: callee_run.clone(), status: status.to_string(), cost_usd: spent });
            late.finish(&callee_run, spent, unsaid);
            (ended, spent, unsaid)
        }));
        let (ended, spent, unsaid) = task.await.map_err(|e| format!("{id}: the called drone stopped unexpectedly: {e}"))?;
        // Counted here, so it is not counted again from the late list.
        self.late_spend.forget(&child_id);
        self.came_to(id, &spec.drone, (child_id, version), (ended, spent, unsaid))
    }

    /// The call block's result for a callee that ended. What the callee spent is counted here when no output will
    /// say it: it did not finish, or a step of it did not say its cost, which leaves the block's cost no number.
    fn came_to(&mut self, id: &'a str, drone: &str, (child_id, version): (String, i64), (ended, spent, unsaid): (Result<Value, RunEnd>, f64, bool)) -> Result<Value, String> {
        if unsaid && ended.is_err() {
            self.scope.note_failed_spend(id, None);
        }
        if unsaid || ended.is_err() {
            self.spent += spent;
            *self.spent_by.entry(id).or_default() += spent;
        }
        match ended {
            // The cost of a block that finished is counted from its output, as for any block.
            Ok(value) => Ok(json!({ "value": value, "run_id": child_id, "version": version, "cost_usd": (!unsaid).then_some(spent) })),
            Err(RunEnd::Failed(why)) => Err(format!("drone {drone} failed: {why}")),
            Err(RunEnd::Cancelled(why)) => {
                self.cancelled = self.cancel.is_cancelled();
                Err(format!("stopped: {why}"))
            }
        }
    }
}

/// What a callee's events say to its caller: when it waits (and for what, with the key that ends a wait
/// on an event) and when the wait is over, put on the calling block, so the caller's run shows it waits and
/// `resumedronewait` can be given the key. Nothing else of the callee's is passed on: its end is
/// `ChildEnded`, and a `RunDone` of its own would end the caller's stream. A callee stopped in the middle
/// of a wait never says it ended, so that is said when its events stop.
async fn say_waits(mut from: mpsc::UnboundedReceiver<RunEvent>, to: mpsc::UnboundedSender<RunEvent>, run_id: String, block_id: String) {
    let mut open = 0usize;
    while let Some(ev) = from.recv().await {
        match ev {
            RunEvent::Waiting { resume_at, on, key, .. } => {
                open += 1;
                let _ = to.send(RunEvent::Waiting { run_id: run_id.clone(), block_id: block_id.clone(), resume_at, on, key });
            }
            RunEvent::WaitEnded { late, .. } => {
                open = open.saturating_sub(1);
                let _ = to.send(RunEvent::WaitEnded { run_id: run_id.clone(), block_id: block_id.clone(), late });
            }
            _ => {}
        }
    }
    for _ in 0..open {
        let _ = to.send(RunEvent::WaitEnded { run_id: run_id.clone(), block_id: block_id.clone(), late: false });
    }
}

/// Callees whose call was given up on: they were stopped, but are still ending, and what
/// they spent in the meantime is the caller's.
#[derive(Default)]
pub(super) struct LateSpend {
    inner: std::sync::Mutex<LateInner>,
    ended: tokio::sync::Notify,
}

#[derive(Default)]
struct LateInner {
    /// Callees still running, by child run: the block that called each.
    running: HashMap<String, String>,
    /// Callees that ended, by child run: the block, what it spent, and whether a step of it did not say.
    spent: HashMap<String, (String, f64, bool)>,
}

impl LateSpend {
    fn inner(&self) -> std::sync::MutexGuard<'_, LateInner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn start(&self, child: &str, block: &str) {
        self.inner().running.insert(child.to_string(), block.to_string());
    }

    fn finish(&self, child: &str, spent: f64, unsaid: bool) {
        {
            let mut inner = self.inner();
            if let Some(block) = inner.running.remove(child) {
                inner.spent.insert(child.to_string(), (block, spent, unsaid));
            }
        }
        self.ended.notify_waiters();
    }

    /// The caller took what the callee spent itself.
    fn forget(&self, child: &str) {
        let mut inner = self.inner();
        inner.running.remove(child);
        inner.spent.remove(child);
    }

    /// The blocks whose callees have not ended.
    fn still_running(&self) -> Vec<String> {
        self.inner().running.values().cloned().collect()
    }

    fn idle(&self) -> bool {
        self.inner().running.is_empty()
    }

    fn take(&self) -> Vec<(String, f64, bool)> {
        self.inner().spent.drain().map(|(_, v)| v).collect()
    }
}

/// The most the caller waits for callees it stopped to end.
const SETTLE_LIMIT: std::time::Duration = std::time::Duration::from_secs(30);

impl Scheduler<'_> {
    /// At the run's end: a callee still not ended after the last wait never said what it spent.
    pub(super) fn mark_unheard_callees(&mut self) {
        for block in self.late_spend.still_running() {
            if let Some((id, _)) = self.node_of.get_key_value(block.as_str()) {
                self.unpriced.insert(id);
                self.spent_by.entry(id).or_default();
            }
        }
    }

    /// Before more work starts: wait for the callees that were stopped when their call was
    /// given up on, and count what they spent, so the cap and the next callee's allowance see it.
    /// The spend is also put on the calling block's state, which is what the ledger sums.
    pub(super) async fn settle_late_spend(&mut self) {
        let late = Arc::clone(&self.late_spend);
        if !late.idle() {
            let ended = async {
                loop {
                    let notified = late.ended.notified();
                    tokio::pin!(notified);
                    notified.as_mut().enable();
                    if late.idle() {
                        break;
                    }
                    notified.await;
                }
            };
            let _ = tokio::time::timeout(SETTLE_LIMIT, ended).await;
        }
        for (block, spent, unsaid) in late.take() {
            self.spent += spent;
            if let Some((id, _)) = self.node_of.get_key_value(block.as_str()) {
                *self.spent_by.entry(id).or_default() += spent;
                if unsaid {
                    self.unpriced.insert(id);
                }
            }
            add_cost(self.states, &block, spent).await;
        }
    }
}

/// Put `spent` on a block's state as its `cost_usd`, which is what the run's ledger row sums.
pub(super) async fn add_cost(states: &Arc<tokio::sync::Mutex<HashMap<String, BlockState>>>, block: &str, spent: f64) {
    if spent <= 0.0 {
        return;
    }
    let mut states = states.lock().await;
    let Some(state) = states.get_mut(block) else { return };
    match state.output.as_mut().and_then(Value::as_object_mut) {
        Some(out) => {
            let had = out.get("cost_usd").and_then(Value::as_f64).unwrap_or(0.0);
            out.insert("cost_usd".to_string(), json!(had + spent));
        }
        None => state.output = Some(json!({ "cost_usd": spent })),
    }
}

/// Stops the callee when the call is dropped, and when the caller is stopped.
struct StopWith {
    callee: Cancel,
    follow: tokio::task::AbortHandle,
}

impl StopWith {
    fn new(caller: Cancel, callee: Cancel) -> Self {
        let (from, to) = (caller, callee.clone());
        let follow = tokio::spawn(async move {
            from.cancelled().await;
            to.cancel(&from.reason());
        })
        .abort_handle();
        Self { callee, follow }
    }
}

impl Drop for StopWith {
    fn drop(&mut self) {
        self.follow.abort();
        self.callee.cancel("the call was stopped before it finished");
    }
}

/// What a callee may spend: what its caller has left of its cap, none when there is no cap.
fn remaining_cap(cap: Option<f64>, spent: f64) -> Option<f64> {
    cap.map(|cap| (cap - spent).max(0.0))
}

#[cfg(test)]
#[path = "call_tests.rs"]
mod tests;
