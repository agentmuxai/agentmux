// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What a replayed subagent is (`live == false`: its transcript was already on disk when the pane opened).
//!
//! Judged by evidence, not by whether the parent is busy: a parent mid-turn owns what it is running now, not
//! everything it ever ran. In order:
//! 1. the parent recorded its result, or its sidecar says `"finished": true`: `Completed`;
//! 2. it wrote nothing since the parent's running process started: `Abandoned` (that process never ran it);
//! 3. launched in the background, not ended, and the process lives: `Active`;
//! 4. otherwise `Abandoned` under a confirmed-idle parent, else `Active`. No controller at all is unknown,
//!    not idle: `scan_session_subagents` can run before it registers, and reconcile's retry stays the authority.
//!
//! One [`ReplayEvidence`] serves one backfill pass, so each parent transcript (often tens of MB) is read once,
//! and everything is read before the `sessions` lock is taken.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use super::completion;
use super::types::*;
use super::SubagentWatcher;

/// The parent as the pass found it, and what has been read for it.
pub(super) struct ReplayEvidence {
    turn_active: Option<bool>,
    /// The parent's running process, if one is known: when it started, when that is known.
    process: Option<Option<i64>>,
    /// Each parent transcript read so far.
    pub(super) parents: HashMap<PathBuf, completion::ParentResults>,
    /// Already-tracked members the pass found cut off, announced in one batch at its end.
    pub(super) abandoned_ids: Vec<String>,
}

/// What the disk says about one replayed subagent.
pub(super) struct Proof {
    pub(super) returned: bool,
    background: bool,
}

impl ReplayEvidence {
    pub(super) fn of(parent_block_id: &str) -> Self {
        let status = crate::backend::blockcontroller::get_block_controller_status(parent_block_id);
        Self {
            turn_active: status.as_ref().map(|s| s.turn_active),
            process: status
                .filter(|s| s.shellprocstatus == crate::backend::blockcontroller::STATUS_RUNNING)
                .map(|s| s.spawn_ts_ms),
            parents: HashMap::new(),
            abandoned_ids: Vec::new(),
        }
    }

    /// `restarted_at`: when this one was heard starting again. Its sidecar's mark and any earlier result are then
    /// the earlier run's.
    pub(super) fn proof_for(&mut self, jsonl_path: &Path, restarted_at: Option<u64>) -> Proof {
        let (tool_use_id, finished) = completion::id_and_finished_for(jsonl_path);
        let mut proof = Proof {
            returned: finished && restarted_at.is_none(),
            background: false,
        };
        // The sidecar has answered: the parent's transcript, often tens of MB, is not read for it.
        if proof.returned {
            return proof;
        }
        if let (Some(id), Some(parent)) =
            (tool_use_id, completion::parent_transcript_for(jsonl_path))
        {
            let results = self
                .parents
                .entry(parent.clone())
                .or_insert_with(|| completion::parent_tool_results_at(&parent));
            if restarted_at.is_some_and(|since| !results.ended_since(&id, since)) {
                // Still on its new run, which the CLI runs in the background.
                proof.background = true;
            } else {
                proof.returned |= results.returned.contains_key(&id);
                proof.background = results.background.contains(&id);
            }
        }
        proof
    }

    pub(super) fn judge(&self, proof: &Proof, last_event_at: u64) -> SubAgentStatus {
        if proof.returned {
            return SubAgentStatus::Completed;
        }
        if let Some(Some(started)) = self.process {
            if i64::try_from(last_event_at).is_ok_and(|seen| seen < started) {
                return SubAgentStatus::Abandoned;
            }
        }
        if proof.background && self.process.is_some() {
            return SubAgentStatus::Active;
        }
        match self.turn_active {
            Some(false) => SubAgentStatus::Abandoned,
            _ => SubAgentStatus::Active,
        }
    }
}

/// Put a member where the evidence says, returning the status it changed to. Only a running one is settled,
/// except that proof of a return also corrects one marked cut off.
pub(super) fn settle(state: &mut SubagentState, judged: SubAgentStatus) -> Option<SubAgentStatus> {
    let from_running =
        state.info.status == SubAgentStatus::Active && judged != SubAgentStatus::Active;
    let from_cut_off = state.info.status == SubAgentStatus::Abandoned
        && judged == SubAgentStatus::Completed
        && !state.heard.stopped;
    if !(from_running || from_cut_off) {
        return None;
    }
    state.info.status = judged.clone();
    Some(judged)
}

impl SubagentWatcher {
    /// The end of a pass: announce what it cut off, and give each of the block's workflow dispatches whose
    /// members have all ended its own end, dated by their last lines and not by the replay.
    pub(super) fn finish_replay(
        &self,
        parent_block_id: &str,
        session_id: &str,
        evidence: ReplayEvidence,
    ) {
        if !evidence.abandoned_ids.is_empty() {
            self.broadcast_subagents_abandoned(parent_block_id, &evidence.abandoned_ids);
        }
        let mut members: HashMap<String, Vec<(SubAgentStatus, u64)>> = HashMap::new();
        {
            let sessions = self.sessions.lock().unwrap();
            let Some(session) = sessions.get(session_id) else {
                return;
            };
            for state in session
                .subagents
                .values()
                .filter(|s| s.info.parent_block_id == parent_block_id)
            {
                members
                    .entry(state.info.dispatch_id.clone())
                    .or_default()
                    .push((state.info.status.clone(), state.info.last_event_at));
            }
        }
        {
            let mut dispatches = self.dispatches.lock().unwrap();
            for (dispatch_id, members) in &members {
                let Some(state) = dispatches.get_mut(dispatch_id) else {
                    continue;
                };
                if members
                    .iter()
                    .any(|(status, _)| *status == SubAgentStatus::Active)
                {
                    continue;
                }
                // `recompute_dispatch_status` waits for a quiet minute after the last news; a replay is not news.
                if let Some(at) = members.iter().map(|(_, at)| *at).max() {
                    state.info.last_event_at = at;
                    Self::refresh_dispatch_status(state);
                }
            }
        }
        let statuses: HashMap<String, Vec<SubAgentStatus>> = members
            .into_iter()
            .map(|(id, members)| (id, members.into_iter().map(|(status, _)| status).collect()))
            .collect();
        self.abandon_finished_dispatches(parent_block_id, session_id, &statuses);
    }
}
