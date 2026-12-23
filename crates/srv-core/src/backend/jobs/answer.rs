// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
//! A run that waits for an answer: AgentMux stopped while one of its steps was running, so the run asks what to do with
//! that step instead of repeating it (`drone::executor::scheduler::attention`). While it waits, its job's later slots
//! are skipped as an overlap, so the operator is told when it asks, and a job's run that nobody answers for a day ends as
//! timed out. The wait is kept in the row's links (`needs_answer`), so a restart doesn't start the day again.

use serde_json::json;

use super::{RunLedger, SOURCE_CRON};
use crate::backend::storage::job_runs::JobRun;

/// How long a job's run waits for an answer before it ends.
const WAIT_MS: i64 = 24 * 60 * 60_000;
/// How long it waits at least after it asked, so a run that asks again after a long stop is still seen.
const ASKED_MS: i64 = 60 * 60_000;

/// What a run that ends unanswered says.
pub(super) const UNANSWERED: &str = "stopped: nobody answered for a day what to do with the step that was running when AgentMux stopped";

/// The notification's title. Fixed text: a drone's name can be an agent's words.
#[cfg(not(any(test, feature = "test-support")))]
const TITLE: &str = "A drone run needs your answer";

/// Whether `run`, started by a job, waited for an answer too long by `now`.
pub(super) fn unanswered_too_long(run: &JobRun, now: i64) -> bool {
    let wait = &run.links["needs_answer"];
    let (Some(since), Some(asked)) = (wait["since"].as_i64(), wait["asked"].as_i64()) else { return false };
    run.job_source == SOURCE_CRON && now - since >= WAIT_MS && now - asked >= ASKED_MS
}

/// The notification's text for a run of the drone `drone_name`.
fn asks_text(drone_name: &str, by_job: bool) -> String {
    let name = drone_name.split_whitespace().collect::<Vec<_>>().join(" ");
    let name: String = name.chars().take(60).collect();
    let held = if by_job { " Its job's next runs are skipped until then." } else { "" };
    format!("\u{201c}{name}\u{201d}: a step was running when AgentMux stopped. Open the drone to run it again, skip it or cancel the run.{held}")
}

impl RunLedger {
    /// The run `run_id` of the drone `drone_name` waits for an answer from `now`: note it in its row and tell the operator.
    /// A run that asks again after a restart keeps the time it first asked.
    pub fn run_asks(&self, run_id: &str, drone_name: &str, now: i64) {
        let Ok(Some(run)) = self.store.job_run_get(run_id) else { return };
        let since = run.links["needs_answer"]["since"].as_i64().unwrap_or(now);
        let body = asks_text(drone_name, run.job_source == SOURCE_CRON);
        #[cfg(any(test, feature = "test-support"))]
        self.asked.lock().unwrap().push((run_id.to_string(), body));
        #[cfg(not(any(test, feature = "test-support")))]
        match crate::backend::notify::router::get(&self.broker) {
            Some(router) => router.drone_note(&format!("drone:{run_id}:answer"), TITLE, body),
            None => tracing::info!(run_id, "jobs: no notification router yet; the question is not shown"),
        }
        self.note_wait(run_id, json!({ "since": since, "asked": now }));
    }

    /// The run `run_id` was answered, and goes on.
    pub fn run_answered(&self, run_id: &str) {
        self.note_wait(run_id, serde_json::Value::Null);
    }

    fn note_wait(&self, run_id: &str, wait: serde_json::Value) {
        if let Err(e) = self.store.job_run_add_links(run_id, &json!({ "needs_answer": wait })) {
            tracing::warn!(run_id, error = %e, "jobs: couldn't note that a run waits for an answer");
        }
        self.run_changed(run_id);
    }

    /// Tests: the runs that asked, as `(run id, the notification's text)`.
    #[cfg(any(test, feature = "test-support"))]
    pub fn asked(&self) -> Vec<(String, String)> {
        self.asked.lock().unwrap().clone()
    }
}
