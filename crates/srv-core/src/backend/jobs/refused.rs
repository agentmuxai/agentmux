// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A run whose turn the harness refused (sign-in, account, usage limit). Refused before the model did anything, a run
//! noted at its fire as one message ([`SEND_AGAIN`]) waits, `pending`, and is fired again through the schedule's own
//! path: nothing of the message is saved. Otherwise it ends "not finished" with why. One run of a job waits at most, the
//! newest; a Run now is never replaced by another.
//!
//! A try that ends held (`held.rs`) is the hold's from then: a held run is never fired from here, and it lands only once
//! the agent has acted on the message, so a turn refused before that leaves the message with the hold alone.
//!
//! What the first try wrote, and what becomes of it when the run waits again:
//!
//! | Written | When the run waits |
//! |---|---|
//! | `state`, `reason`, `summary`, `ended_at_ms` | `pending`, `refused`, empty, none |
//! | `started_at_ms` | set anew by the next try; the first is kept in `links.waited_since_ms`, which a day counts from |
//! | `block_id`, `target_agent_uid`, `account_id`, `provider` | kept until the next try writes its own |
//! | `turn_id`, `cost_partial` | kept until the next try's turn is bound |
//! | cost, tokens, steps, `infra`, `outcome` | not written yet: they come with a finish, or a report, which is work |
//! | `links.send_again`, `links.waited_since_ms` | kept |
//! | `links.transcript`, `links.trigger`, `links.drone_run_id` and the other Drone links | kept until the next try writes its own |
//! | `links.followed_by_channel`, `followed_by_pid`, `followed_at_ms`, `stop_requested`, `stop_error` | cleared, so the next try is followed anew |
//! | `links.sent_from_hold` | cleared, so the next try's Drone run counts |
//! | `links.called_off` | a run with it never waits: a pause called it off |
//! | job `fire_count`, `last_fired` | kept: the fire was counted once, and the next try is not counted |
//! | job `enabled` | kept. Off after the last fire, or past the age limit, does not stop the run; a person's pause ends it |

use agentmux_common::time::now_ms;

use super::policy::NOT_FINISHED;
use super::RunLedger;
use crate::backend::storage::job_runs::{reason, JobRun};
use crate::backend::storage::StoreError;

/// Set in a run's links at its fire when it may be sent again.
pub const SEND_AGAIN: &str = "send_again";
/// Set in a waiting run's links: why it was refused, and the time before which it is not sent.
pub const REFUSED_WAIT: &str = "refused_wait";
/// How long a refused run waits before each try.
const WAIT_MS: i64 = 5 * 60 * 1000;

/// Whether `run` has waited after a refused turn: it was counted as a fire when it first went.
pub fn was_refused(run: &JobRun) -> bool {
    run.links.get(REFUSED_WAIT).is_some()
}

/// What a run that waited says when it ends unsent.
pub fn not_finished(run: &JobRun) -> String {
    format!("{NOT_FINISHED}{}", run.links[REFUSED_WAIT]["why"].as_str().unwrap_or("refused"))
}

impl RunLedger {
    /// The followed turn was refused for `why`. `true`: the run waits to be fired again and is not to be finished.
    /// Otherwise it is noted as refused, to be closed.
    pub fn turn_refused(&self, run_id: &str, why: &str, may_wait: bool) -> bool {
        if may_wait && self.wait_after_refusal(run_id, why) {
            return true;
        }
        if let Err(e) = self.store.job_run_note_refused(run_id, why, &format!("{NOT_FINISHED}{why}")) {
            tracing::warn!(run_id, error = %e, "jobs: couldn't record a refused turn");
        }
        false
    }

    fn wait_after_refusal(&self, run_id: &str, why: &str) -> bool {
        let Ok(Some(run)) = self.store.job_run_get(run_id) else { return false };
        // Only a run noted at its fire as one message: what else a drone did would be done twice. An event's data may be
        // gone by the next try, and a run with no slot that is not a Run now has nothing to say when it is over.
        let without_slot = run.scheduled_for_ms.is_none() && run.trigger != super::TRIGGER_MANUAL;
        if run.links.get(SEND_AGAIN).is_none() || run.trigger == super::TRIGGER_EVENT || without_slot {
            return false;
        }
        let wait = serde_json::json!({ "why": why, "not_before_ms": now_ms() + WAIT_MS });
        if !matches!(self.store.job_run_wait_after_refusal(run_id, &wait), Ok(true)) {
            return false;
        }
        for other in self.waiting_here() {
            let replaced = other.job_id == run.job_id && other.id != run.id && other.reason == reason::REFUSED;
            if replaced && other.trigger != super::TRIGGER_MANUAL {
                self.end_refused(&other.id, &not_finished(&other));
            }
        }
        self.changed(&run.job_id);
        true
    }

    /// A pause ends the job's waiting runs at once, whichever instance recorded them: the last run of a schedule waits
    /// although the schedule is off, so being off can't be what tells. A Run now is sent whatever the schedule says.
    pub(super) fn end_refused_on_pause(&self, job_id: &str) {
        match self.store.job_runs_end_refused_on_pause(job_id, "not sent again: the schedule is paused", now_ms()) {
            Ok(ended) => ended.iter().for_each(|id| self.run_changed(id)),
            Err(e) => tracing::warn!(job_id, error = %e, "jobs: couldn't end a paused job's refused run"),
        }
    }

    /// The next try of a run that waited is a full wait away.
    pub(super) fn put_off(&self, run: &JobRun, now: i64) -> Result<(), StoreError> {
        let wait = serde_json::json!({ "why": run.links[REFUSED_WAIT]["why"], "not_before_ms": now + WAIT_MS });
        self.store.job_run_add_links(&run.id, &serde_json::json!({ REFUSED_WAIT: wait }))
    }

    /// A run waiting after a refusal will not be sent: it ends as missed, saying `summary`.
    pub fn end_refused(&self, run_id: &str, summary: &str) {
        if let Err(e) = self.store.job_run_end_refused(run_id, summary, now_ms()) {
            tracing::warn!(run_id, error = %e, "jobs: couldn't end a refused run");
        }
        self.run_changed(run_id);
    }
}
