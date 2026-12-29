// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
//! A run that waits for an answer: AgentMux stopped while one of its steps was running, so the run asks what to do with
//! that step instead of repeating it (`drone::executor::scheduler::attention`). While it waits, its job's later slots
//! are skipped as an overlap, so the operator is told when it asks (or as soon as AgentMux can show it: the runs are taken up
//! at start, before any window), and a job's run that nobody answers for a day ends as timed out. The wait is kept in the row's links (`needs_answer`), so a restart doesn't start the day again.

use std::sync::Arc;
use std::time::Duration;

use serde_json::json;

use super::{RunLedger, SOURCE_CRON};
use crate::backend::notify::router;
use crate::backend::storage::job_runs::{state, JobRun};

/// How long a job's run waits for an answer before it ends.
const WAIT_MS: i64 = 24 * 60 * 60_000;
/// How long it waits at least after it asked, so a run that asks again after a long stop is still seen.
const ASKED_MS: i64 = 60 * 60_000;

/// What a run that ends unanswered says.
pub(super) const UNANSWERED: &str = "stopped: nobody answered for a day what to do with the step that was running when AgentMux stopped";

/// How often a question that can't be shown yet is looked at again.
const LOOK_EVERY: Duration = Duration::from_secs(3);

/// The notification's title. Fixed text: a drone's name can be an agent's words.
const TITLE: &str = "A drone run needs your answer";

/// Whether `run`, started by a job, waited for an answer too long by `now`.
pub(super) fn unanswered_too_long(run: &JobRun, now: i64) -> bool {
    let wait = &run.links["needs_answer"];
    let (Some(since), Some(asked)) = (wait["since"].as_i64(), wait["asked"].as_i64()) else { return false };
    run.job_source == SOURCE_CRON && now - since >= WAIT_MS && now - asked >= ASKED_MS
}

/// Calls `show` once `seen` says it can be seen, looking every `every`; never, once `waits` says there is no question.
async fn show_once_seen(waits: impl Fn() -> bool, seen: impl Fn() -> bool, show: impl FnOnce(), every: Duration) {
    while waits() {
        if seen() {
            show();
            return;
        }
        tokio::time::sleep(every).await;
    }
}

/// The notification's text for a run of the drone `drone_name`.
fn asks_text(drone_name: &str, by_job: bool) -> String {
    let name = drone_name.split_whitespace().collect::<Vec<_>>().join(" ");
    let name: String = name.chars().take(60).collect();
    let held = if by_job { " Its job's next runs are skipped until then." } else { "" };
    format!("\u{201c}{name}\u{201d}: a step was running when AgentMux stopped. Answer it in Drone, on the Runs tab, or ask an agent to.{held}")
}

impl RunLedger {
    /// The run `run_id` of the drone `drone_name` waits for an answer from `now`: note it in its row and tell the operator.
    /// A run that asks again after a restart keeps the time it first asked.
    pub fn run_asks(&self, run_id: &str, drone_name: &str, now: i64) {
        let Ok(Some(run)) = self.store.job_run_get(run_id) else { return };
        let since = run.links["needs_answer"]["since"].as_i64().unwrap_or(now);
        let body = asks_text(drone_name, run.job_source == SOURCE_CRON);
        #[cfg(any(test, feature = "test-support"))]
        self.asked.lock().unwrap().push((run_id.to_string(), body.clone()));
        self.note_wait(run_id, json!({ "since": since, "asked": now }));
        self.show_question(run_id, body, now);
    }

    /// Show the question asked at `asked`: now when there is something to show it, else when there is, and not at all once
    /// the run is answered or has ended. Held back through a pause or quiet hours, which would drop it.
    fn show_question(&self, run_id: &str, body: String, asked: i64) {
        let Ok(runtime) = tokio::runtime::Handle::try_current() else {
            tracing::warn!(run_id, "jobs: no runtime to show a run's question on");
            return;
        };
        let (store, id) = (self.store.clone(), run_id.to_string());
        let waits = move || {
            let run = store.job_run_get(&id).ok().flatten();
            run.is_some_and(|r| r.state == state::RUNNING && r.links["needs_answer"]["asked"].as_i64() == Some(asked))
        };
        let broker = self.broker.clone();
        let seen = move || {
            broker.has_subscribers(router::EVENT_NOTIFICATION) && router::get(&broker).is_some_and(|r| !r.holds_back_attention())
        };
        let (broker, key) = (self.broker.clone(), format!("drone:{run_id}:answer"));
        let show = move || {
            if let Some(r) = router::get(&broker) {
                r.drone_note(&key, TITLE, body);
            }
        };
        runtime.spawn(show_once_seen(waits, seen, show, LOOK_EVERY));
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

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;

    #[test]
    fn a_question_says_where_the_person_answers_it() {
        for by_job in [false, true] {
            let said = asks_text("Shed", by_job);
            assert!(said.contains("Answer it in Drone, on the Runs tab, or ask an agent to."), "{said}");
        }
    }

    #[tokio::test]
    async fn a_question_is_shown_once_it_can_be_seen_and_never_once_it_is_gone() {
        let count = || Arc::new(AtomicUsize::new(0));
        let every = Duration::from_millis(1);

        let (looks, shown) = (count(), count());
        let (l, s) = (looks.clone(), shown.clone());
        let show = move || {
            s.fetch_add(1, Ordering::SeqCst);
        };
        show_once_seen(|| true, move || l.fetch_add(1, Ordering::SeqCst) >= 2, show, every).await;
        assert_eq!((looks.load(Ordering::SeqCst), shown.load(Ordering::SeqCst)), (3, 1), "on the third look");

        let (looks, shown) = (count(), count());
        let (l, s) = (looks.clone(), shown.clone());
        let show = move || {
            s.fetch_add(1, Ordering::SeqCst);
        };
        show_once_seen(move || l.fetch_add(1, Ordering::SeqCst) < 2, || false, show, every).await;
        assert_eq!(shown.load(Ordering::SeqCst), 0, "answered before anything could show it");
    }
}
