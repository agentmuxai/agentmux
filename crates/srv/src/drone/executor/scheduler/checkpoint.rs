// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The scheduler's side of checkpoints: what it writes after a block
//! (`snapshot`, `checkpoint`) and how it takes a run up again from one
//! (`restore`)
//! (docs/specs/SPEC_DRONE_GENERAL_AUTOMATION_2026_11_11.md §3.3).
//!
//! A checkpoint is written when the scheduler is between blocks, so nothing is
//! half done: the blocks that are ready, the edges decided, the outputs read
//! so far, the variables with their taint bits, each block's history
//! (`{{block.history}}`), and what has been spent.

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::time::{Duration, Instant};

use super::{kind_of, Scheduler};
use crate::drone::checkpoint::{self, Checkpoint, CheckpointError, Frontier, GraphRef, Position};
use crate::drone::executor::effect::{effect_of, Effect};
use crate::drone::executor::engine::{mark_state, RunEvent};
use crate::drone::executor::schedule::foreach_config;
use crate::drone::recorder::RecordError;
use crate::drone::state::RunState;
use crate::drone::types::{BlockKind, BlockState, FlowNode};

impl<'a> Scheduler<'a> {
    /// Keep the run as it stands as its next checkpoint, `after` the block that
    /// just finished (none for the first, before any block). A run that cannot
    /// keep a checkpoint goes on, and the next one is a diff from the last kept;
    /// a run that has used up its steps (§3.3: at most 1,000) ends, saying so.
    pub(super) fn checkpoint(&mut self, after: Option<&str>) -> Result<(), String> {
        self.keep(after, false)
    }

    /// The checkpoint a run keeps before it stops at `id`: without it a restart could not
    /// take the wait up again, so a run that cannot keep it ends.
    pub(super) fn checkpoint_required(&mut self, id: &str) -> Result<(), String> {
        self.keep(Some(id), true)
    }

    /// What `node` does to the world. A block a replay stubs does nothing to it.
    pub(super) fn effect_of_node(&self, node: &FlowNode, kind: BlockKind) -> Effect {
        if self.stub_of(node, kind).is_some() {
            return Effect::ReadOnly;
        }
        self.real_effect_of_node(node, kind)
    }

    /// What `node` does to the world, which a for-each takes from its body.
    pub(super) fn real_effect_of_node(&self, node: &FlowNode, kind: BlockKind) -> Effect {
        let resolve = |template: &str| self.scope.resolve(template);
        let body = match kind {
            BlockKind::ForEach => foreach_config(node)
                .ok()
                .and_then(|cfg| self.node_of.get(cfg.body.as_str()).copied())
                .and_then(|b| kind_of(b).ok().filter(|k| *k != BlockKind::ForEach).map(|k| effect_of(k, b, Effect::ReadOnly, &resolve)))
                // A key can depend on the item, which is not known here, so a body that
                // relies on one cannot be told to be safe to run again.
                .map(|e| if e == Effect::Idempotent { Effect::Effectful } else { e })
                .unwrap_or(Effect::Effectful),
            _ => Effect::ReadOnly,
        };
        effect_of(kind, node, body, &resolve)
    }

    /// Before a block with effects starts, keep a checkpoint that says it is
    /// running. A restart that finds it as the newest knows the block may have
    /// done its work already. When the run cannot keep it, the block does not
    /// start: it would be a step no restart could account for.
    pub(super) fn mark_in_flight(&mut self, node: &'a FlowNode, forced: bool) -> Result<(), String> {
        if self.recorder.is_none() {
            return Ok(());
        }
        let Ok(kind) = kind_of(node) else { return Ok(()) };
        if self.effect_of_node(node, kind) != Effect::Effectful {
            return Ok(());
        }
        self.in_flight.push((node.id.as_str(), forced));
        self.keep(Some(node.id.as_str()), true)
    }

    /// [`mark_in_flight`](Self::mark_in_flight) for a batch of blocks that start together: the
    /// ones with effects are listed as running in one checkpoint, kept before any starts, and
    /// the others are listed as ready until they finish.
    pub(super) fn mark_batch_in_flight(&mut self, batch: &[(&'a str, bool)]) -> Result<(), String> {
        let mut effectful = false;
        for &(id, forced) in batch {
            let node = self.node_of[id];
            let effect = kind_of(node).map(|kind| self.effect_of_node(node, kind));
            if self.recorder.is_some() && effect == Ok(Effect::Effectful) {
                self.in_flight.push((id, forced));
                effectful = true;
            } else {
                self.running_ro.push((id, forced));
            }
        }
        if effectful {
            return self.keep(batch.first().map(|(id, _)| *id), true);
        }
        Ok(())
    }

    /// [`checkpoint`](Self::checkpoint), and with `required` a checkpoint that
    /// could not be kept ends the run.
    fn keep(&mut self, after: Option<&str>, required: bool) -> Result<(), String> {
        let Some(step) = self.recorder.as_ref().map(|(r, _)| r.next_step()) else { return Ok(()) };
        let c = self.snapshot(step);
        let Some((recorder, _)) = self.recorder.as_mut() else { return Ok(()) };
        match recorder.write(c) {
            Ok(()) => {
                let _ = self.tx.send(RunEvent::StepCheckpointed { run_id: self.run_id.to_string(), step, block_id: after.map(str::to_string) });
                Ok(())
            }
            Err(RecordError::Checkpoint(CheckpointError::TooManySteps { max, .. })) => {
                let why = format!("stopped: a run keeps at most {max} steps and this one used them all");
                self.cap_reached(after.unwrap_or_default(), &why);
                Err(why)
            }
            Err(e) if required => {
                Err(format!("stopped: the run could not keep its place before {}, so it did not start it ({e})", after.unwrap_or_default()))
            }
            Err(e) => {
                tracing::warn!(run_id = %self.run_id, error = %e, "drone: a checkpoint was not kept");
                Ok(())
            }
        }
    }

    /// The run as it stands, as checkpoint `step`.
    fn snapshot(&self, step: u32) -> Checkpoint {
        let ms = |since: &Instant| u64::try_from(since.elapsed().as_millis()).unwrap_or(u64::MAX);
        let mut finished: Vec<String> = self.finished.iter().map(|id| id.to_string()).collect();
        finished.sort_unstable();
        Checkpoint {
            schema_version: checkpoint::SCHEMA_VERSION,
            run_id: self.run_id.to_string(),
            step,
            state: self.scope.state.snapshot(),
            frontier: Frontier {
                ready: self.running_ro.iter().chain(self.ready.iter()).map(|(id, _)| id.to_string()).collect(),
                forced: self
                    .running_ro
                    .iter()
                    .chain(self.ready.iter())
                    .filter(|(_, forced)| *forced)
                    .map(|(id, _)| id.to_string())
                    .chain(self.in_flight.iter().filter(|(_, forced)| *forced).map(|(id, _)| id.to_string()))
                    .chain(self.waiting.filter(|(_, forced)| *forced).map(|(id, _)| id.to_string()))
                    .collect(),
                running: self.in_flight.iter().map(|(id, _)| id.to_string()).collect(),
                waiting: self.waiting.iter().map(|(id, _)| id.to_string()).collect(),
            },
            loop_counters: self.rounds.iter().map(|(id, n)| (id.to_string(), *n)).collect(),
            cost_usd: self.spent,
            elapsed_ms: self.elapsed_before_ms + ms(&self.started),
            deadlines: self.deadlines.clone(),
            resume_on: self.resume_on.clone(),
            wait_timeouts: self.wait_timeouts.clone(),
            graph: self.recorder.as_ref().map(|(_, g)| g.clone()).unwrap_or(GraphRef { version: 0, hash: String::new() }),
            drone_id: self.scope.drone_id.clone(),
            trigger: self.scope.trigger.clone(),
            run_cap_usd: self.run_cap_usd,
            outputs: self.scope.outputs.iter().map(|(id, v)| (id.clone(), v.clone())).collect(),
            bits: self.scope.bits.iter().map(|(id, b)| (id.clone(), *b)).collect(),
            history: self.history.iter().map(|(id, past)| (id.to_string(), past.iter().cloned().collect())).collect(),
            position: Position {
                decided: self.decided.iter().map(|(id, carries)| (id.to_string(), *carries)).collect(),
                finished,
                failed: Some({
                    let mut failed: Vec<String> = self.failed.iter().map(|id| id.to_string()).collect();
                    failed.sort_unstable();
                    failed
                }),
                held: self.held.iter().map(|e| e.id.clone()).collect(),
                spent_by: self.spent_by.iter().map(|(id, usd)| (id.to_string(), *usd)).collect(),
                unpriced: {
                    let mut unpriced: Vec<String> = self.unpriced.iter().map(|id| id.to_string()).collect();
                    unpriced.sort_unstable();
                    unpriced
                },
                loop_elapsed_ms: self.loop_started.iter().map(|(id, since)| (id.clone(), ms(since))).collect(),
                response: self.response.clone(),
            },
            fork: self.replay.as_ref().map(|r| r.fork.clone()),
        }
    }

    /// Set this scheduler (new, for the graph the checkpoint was written on) to
    /// where `c` left the run. A checkpoint that names a block or an edge the graph
    /// does not have was written on another graph, and is refused.
    pub(super) fn restore(&mut self, c: &Checkpoint) -> Result<(), String> {
        self.restore_state(c)?;
        if let Some((recorder, _)) = self.recorder.as_mut() {
            recorder.resume_from(c.clone());
        }
        Ok(())
    }

    /// [`restore`](Self::restore) but for the run's own place only: its checkpoints go on as they are,
    /// which a run that starts from `c` (a replay) does not have yet.
    pub(super) fn restore_state(&mut self, c: &Checkpoint) -> Result<(), String> {
        let edges: HashMap<&'a str, &'a crate::drone::types::FlowEdge> = self.outgoing.values().flatten().map(|e| (e.id.as_str(), *e)).collect();
        let node = |id: &str| -> Result<&'a str, String> {
            self.node_of.get_key_value(id).map(|(k, _)| *k).ok_or_else(|| format!("the saved run does not fit its graph: it has no block {id}"))
        };
        let edge = |id: &str| -> Result<&'a crate::drone::types::FlowEdge, String> {
            edges.get(id).copied().ok_or_else(|| format!("the saved run does not fit its graph: it has no edge {id}"))
        };

        let mut ready = VecDeque::new();
        let mut queued = HashSet::new();
        for id in &c.frontier.ready {
            let id = node(id)?;
            ready.push_back((id, c.frontier.forced.iter().any(|f| f == id)));
            queued.insert(id);
        }
        let mut decided = HashMap::new();
        for (id, carries) in &c.position.decided {
            decided.insert(edge(id)?.id.as_str(), *carries);
        }
        let finished = c.position.finished.iter().map(|id| node(id)).collect::<Result<HashSet<_>, _>>()?;
        let failed = match &c.position.failed {
            Some(ids) => ids.iter().map(|id| node(id)).collect::<Result<HashSet<_>, _>>()?,
            None => self.legacy_failed(c, &finished, &decided),
        };
        let held = c.position.held.iter().map(|id| edge(id)).collect::<Result<Vec<_>, _>>()?;
        let mut rounds = HashMap::new();
        for (id, n) in &c.loop_counters {
            rounds.insert(node(id)?, *n);
        }
        let mut spent_by = HashMap::new();
        for (id, usd) in &c.position.spent_by {
            spent_by.insert(node(id)?, *usd);
        }
        let unpriced = c.position.unpriced.iter().map(|id| node(id)).collect::<Result<HashSet<_>, _>>()?;
        let mut history = HashMap::new();
        for (id, past) in &c.history {
            history.insert(node(id)?, past.iter().cloned().collect::<VecDeque<_>>());
        }
        let now = Instant::now();
        let loop_started = c
            .position
            .loop_elapsed_ms
            .iter()
            .map(|(id, ms)| (id.clone(), now.checked_sub(Duration::from_millis(*ms)).unwrap_or(now)))
            .collect();

        let mut in_flight = Vec::new();
        for id in &c.frontier.running {
            in_flight.push((node(id)?, c.frontier.forced.iter().any(|f| f == id)));
        }
        // A block that was waiting is run again from its start, and takes the wait it finds.
        let mut ready = ready;
        for id in c.frontier.waiting.iter().rev() {
            let id = node(id)?;
            if queued.insert(id) {
                ready.push_front((id, c.frontier.forced.iter().any(|f| f == id)));
            }
        }
        self.deadlines = c.deadlines.clone();
        self.resume_on = c.resume_on.clone();
        self.wait_timeouts = c.wait_timeouts.clone();
        self.in_flight = in_flight;
        self.ready = ready;
        self.queued = queued;
        self.decided = decided;
        self.finished = finished;
        self.failed = failed;
        self.held = held;
        self.rounds = rounds;
        self.spent_by = spent_by;
        self.unpriced = unpriced;
        self.history = history;
        self.loop_started = loop_started;
        self.spent = c.cost_usd;
        self.response = c.position.response.clone();
        self.run_cap_usd = c.run_cap_usd;
        self.elapsed_before_ms = c.elapsed_ms;
        self.scope.outputs = c.outputs.iter().map(|(id, v)| (id.clone(), v.clone())).collect();
        self.scope.bits = c.bits.iter().map(|(id, b)| (id.clone(), *b)).collect();
        self.scope.vars = c.state.vars.iter().map(|(name, tv)| (name.clone(), tv.v.clone())).collect();
        self.scope.state = RunState::from_snapshot(c.state.clone());
        Ok(())
    }

    /// The blocks that failed in this pass, for a checkpoint written before the set was kept. A block that
    /// finished with a handled failure said so as its output (`failed: true` and the error), but a block that
    /// failed in one pass of a loop and was skipped in the next keeps that output too. So the output counts
    /// only for a block that ran this pass: a root, or one an edge into it was taken for, or a Join that a
    /// branch (found the same way) failed into.
    fn legacy_failed(&self, c: &Checkpoint, finished: &HashSet<&'a str>, decided: &HashMap<&'a str, bool>) -> HashSet<&'a str> {
        let says_failed = |id: &str| c.outputs.get(id).is_some_and(|o| o.get("failed").and_then(serde_json::Value::as_bool) == Some(true) && o.get("error").is_some());
        let ran = |id: &str| {
            let ins = self.incoming.get(id).map(Vec::as_slice).unwrap_or_default();
            ins.is_empty() || ins.iter().any(|e| decided.get(e.id.as_str()) == Some(&true))
        };
        let is_join = |id: &str| self.node_of.get(id).is_some_and(|n| kind_of(n).is_ok_and(|k| k == BlockKind::Join));
        let mut failed: HashSet<&'a str> = finished.iter().copied().filter(|id| says_failed(id) && ran(id)).collect();
        loop {
            let more: Vec<&'a str> = finished
                .iter()
                .copied()
                .filter(|id| !failed.contains(id) && says_failed(id) && is_join(id))
                .filter(|id| self.incoming.get(id).is_some_and(|ins| ins.iter().any(|e| failed.contains(e.source.as_str()))))
                .collect();
            if more.is_empty() {
                return failed;
            }
            failed.extend(more);
        }
    }

    /// The blocks that were running when the run stopped may have spent, and nothing said how much: their cost is
    /// not all known, whatever running them again, or a person's answer, says. For a for-each it is its body's.
    pub(super) fn mark_unheard_steps(&mut self) {
        for (id, _) in self.in_flight.clone() {
            let node = self.node_of[id];
            let ran = if kind_of(node) == Ok(BlockKind::ForEach) { self.body_of(node) } else { Some(id) };
            if let Some(id) = ran.filter(|id| matches!(kind_of(self.node_of[id]), Ok(BlockKind::Agent | BlockKind::Drone))) {
                self.unpriced.insert(id);
                self.spent_by.entry(id).or_default();
            }
        }
    }

    /// Show what the restored blocks did, as the run's own block states, so what
    /// a person sees of a resumed run is not blank where blocks already ran.
    pub(super) async fn show_restored(&self) {
        for id in &self.finished {
            let mut output = self.scope.outputs.get(*id).cloned();
            // A Drone block's callee may have spent money the output does not say: a callee that spent and
            // then failed (the error edge's output is only the error), or one that ended after the call
            // was given up on. That spend is kept as the position's `spent_by`, and the ledger sums the
            // blocks' `cost_usd`, so it goes back on the state.
            // An Agent block is the same: its failed runs' spend is not in the output its error edge got.
            let spends = self.node_of.get(*id).is_some_and(|n| kind_of(n).is_ok_and(|k| matches!(k, BlockKind::Drone | BlockKind::Agent)));
            let spent = self.spent_by.get(*id).copied().unwrap_or(0.0);
            if let (true, Some(out)) = (spends && spent > 0.0, output.as_mut()) {
                // A cost that is not known (`null`) stays that way.
                let said = out.get("cost_usd");
                if !said.is_some_and(serde_json::Value::is_null) && spent > said.and_then(serde_json::Value::as_f64).unwrap_or(0.0) {
                    if let Some(map) = out.as_object_mut() {
                        map.insert("cost_usd".to_string(), serde_json::json!(spent));
                    }
                }
            }
            let status = if output.is_some() { "done" } else { "skipped" };
            mark_state(self.states, id, BlockState { status: status.to_string(), output, error: None, started_at: None, completed_at: Some(agentmux_common::time::now_ms()) }).await;
        }
    }
}

#[cfg(test)]
#[path = "checkpoint_tests.rs"]
mod tests;
