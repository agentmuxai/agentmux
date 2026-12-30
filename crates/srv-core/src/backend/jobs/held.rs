// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A run whose message is held for its agent, which can't take it now: its controller is not there yet, it is signed
//! out or out of quota, or its model API is offline. The run stays `pending` with reason `held` under the message's id,
//! which is its own. No later slot sends a copy while it waits (`admit_cron`), and it ends with the message: `running`
//! when the message lands, `missed` when the hold drops it.
//!
//! The end is read from the store, so a run is not left waiting when AgentMux ends between a delivery and this record.

use agentmux_common::time::{now_ms, now_secs};

use super::RunLedger;
use crate::backend::storage::jekt_seen::HeldFate;
use crate::backend::storage::job_runs::{reason, state, JobRun};

/// How long before a landing is heard of its turn may have opened: delivery starts the turn.
const TURN_MAY_PRECEDE_MS: i64 = 2_000;

impl RunLedger {
    /// Run `run_id`, when it waits for its held message.
    pub fn held_run(&self, run_id: &str) -> Option<JobRun> {
        let run = self.store.job_run_get(run_id).ok().flatten()?;
        (run.state == state::PENDING && run.reason == reason::HELD && run.ended_at_ms.is_none()).then_some(run)
    }

    /// What became of the message `run` waits for. `None` while it is still held, or when that can't be read;
    /// otherwise whether it landed.
    pub fn held_ended(&self, run: &JobRun) -> Option<bool> {
        match self.mstore.as_ref()?.jekt_held_fate(&run.id, now_secs()) {
            Ok(HeldFate::Waiting) => None,
            Ok(HeldFate::Landed) => Some(true),
            Ok(HeldFate::Gone) => Some(false),
            Err(e) => {
                tracing::warn!(run_id = %run.id, error = %e, "jobs: couldn't read what became of a held message");
                None
            }
        }
    }

    /// `run`'s message reached its agent, on `block_id` (empty when that isn't known): the run is running from now.
    pub fn held_landed(&self, run: &JobRun, block_id: &str) {
        self.mark_running(&run.id, &run.target_agent_uid, block_id, now_ms() - TURN_MAY_PRECEDE_MS);
        self.changed(&run.job_id);
    }

    /// `run`'s message was dropped before it reached anyone.
    pub fn held_dropped(&self, run: &JobRun) {
        if let Err(e) = self.store.job_run_set_undelivered(&run.id, state::MISSED, reason::EXPIRED, now_ms()) {
            tracing::warn!(run_id = %run.id, error = %e, "jobs: couldn't record a held message that was dropped");
        }
        self.changed(&run.job_id);
    }
}
