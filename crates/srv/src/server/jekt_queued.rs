// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The disk copy of a message that so far waits only in its agent's queue (`reactive::queued_copy`): a row of the hold,
//! claimed while the queue has it. Written: the row goes and its sender is told it arrived. Dropped unwritten: the claim
//! is given up and the replay delivers it. Dropped by a turn that began with it: a failed try, counted, and the agent's
//! held messages wait before the replay tries again (`reactive::start_wait`). A turn refused before doing anything: given
//! again, saying it is the same message, after the same wait and with no try counted. A process gone before acting on it:
//! given again so too, as a counted try if it ended by itself. AgentMux stopped:
//! the claim runs out and the replay delivers it. A turn a person
//! stopped: the row goes and both sides are told. Past its time while it waits: the claim is given up and the hold's own
//! sweep drops the row; a row a queue holds is not swept (`Store::jekt_held_delete_expired_owed`).
//!
//! Only a message the hold can give back as it came is kept (`may_keep`).

use std::sync::{Arc, Mutex, MutexGuard};

use super::AppState;
use crate::backend::reactive::queued_copy::{CopyTicket, QueuedEnd, Undelivered};
use crate::backend::reactive::types::InjectionRequest;
use crate::backend::storage::error::StoreError;
use crate::backend::storage::store::Store;

/// The hold reason of a row made for a queued message: ready as soon as its claim is given up, and not taken for an
/// earlier copy of what a sender sends again.
const REASON_QUEUED: &str = "queued";

struct Waiting {
    mstore: Arc<Store>,
    id: String,
    uid: String,
    ticket: CopyTicket,
    /// The message of a job's one-Message run.
    job: bool,
    /// What its run is still to be told (`record_kept`).
    unrecorded: Option<Unrecorded>,
}

#[derive(Clone, Copy)]
struct Unrecorded {
    /// The row was made by this delivery.
    fresh: bool,
    /// When the hold took the row to send it again.
    replayed_at: Option<i64>,
    kept_at_ms: i64,
}

/// How long a delivery has to tell a run of its copy before `settle` does.
const UNRECORDED_LIMIT_MS: i64 = 60_000;

fn waiting() -> MutexGuard<'static, Vec<Waiting>> {
    static WAITING: Mutex<Vec<Waiting>> = Mutex::new(Vec::new());
    WAITING.lock().unwrap_or_else(|e| e.into_inner())
}

/// Have the delivery path hand each queued message here.
pub(crate) fn install(state: &AppState) {
    let kept = state.clone();
    state.reactive_handler.set_copy_keeper(Arc::new(move |req, id, uid, ticket| keep(&kept, req, id, uid, ticket)));
    hook_runs(state);
}

/// Have the ledger take a run's message back when it stops the run.
fn hook_runs(state: &AppState) {
    if let Some(runs) = state.cron_scheduler.runs() {
        let state = state.clone();
        runs.install_call_back(Arc::new(move |id: &str| call_back(&state, id)));
    }
}

/// The run of the kept message `id` was stopped: no turn starts with the message and it is not sent again. A turn of its
/// own that has it is interrupted; one that may hold other work is left to run.
fn call_back(state: &AppState, id: &str) {
    let Some(runs) = state.cron_scheduler.runs() else { return };
    let found = waiting().iter().find(|w| Arc::ptr_eq(&w.mstore, &state.mstore) && w.id == id).map(|w| (w.uid.clone(), w.ticket.clone()));
    let Some((uid, ticket)) = found else {
        // It landed, and its copy was settled, since the run was read: stopped as any followed run is.
        if let Ok(Some(run)) = runs.store().job_run_get(id) {
            if !run.cost_partial {
                runs.interrupt_block(&run.block_id, id);
            }
        }
        return;
    };
    if ticket.call_back() {
        if let Some(block_id) = state.reactive_handler.block_for_uid(&uid) {
            runs.interrupt_block(&block_id, id);
        }
    }
}

/// What the hold keeps, it keeps in full: a message it would give back with less proof, or without what it carried, is
/// not copied.
fn may_keep(req: &InjectionRequest) -> bool {
    let proven = req.delivery_tier.as_deref() == Some("host") || super::jekt_hold::verified_peer(req);
    proven
        && !super::jekt_hold::carries_service(req)
        && req.source_agent.as_deref() != Some("cron")
        && !(req.files.is_none() && req.files_delivery.is_some())
        && super::jekt_terms::refuse_hold_of_action(req).is_none()
}

/// Runs inside the delivery, so the row is there before the sender is answered.
pub(super) fn keep(state: &AppState, req: &InjectionRequest, id: &str, uid: &str, ticket: CopyTicket) {
    if ticket.end() == Some(QueuedEnd::Written) {
        return;
    }
    let now = agentmux_common::time::now_ms();
    // The run of a one-Message job: it waits with its message, and runs once the agent acts on it. A one-Message drone's
    // message is kept only for such a run, and only when the run says who it is from.
    let one_step = super::jekt_hold::is_one_step_message(state, req);
    let job = one_step && req.drone_run.as_ref().is_some_and(|run| run.job_run_id == id) && super::job_actions::sender_noted(state, id);
    let runs = state.cron_scheduler.runs().filter(|_| job);
    // A row here already is one the replay is sending, from when it took it: read before the claim is renewed.
    let replayed_at = runs.and_then(|_| state.mstore.jekt_held_unread_get(uid, id).ok().flatten()).map(|row| row.claimed_at_ms);
    // A replayed message has its row already, whatever it was held as.
    let mut fresh = false;
    let mut kept = state.mstore.jekt_held_claim_queued(id, uid, now);
    if matches!(kept, Ok(false)) {
        // One the hold could not give back as it came has no copy, and that is no fault.
        if !may_keep(req) || (one_step && runs.is_none()) || runs.is_some_and(|runs| !runs.may_keep_message(id)) {
            return;
        }
        let mut row = super::jekt_hold::held_row(req, id.to_string(), now);
        row.target_uid = uid.to_string();
        row.hold_reason = REASON_QUEUED.to_string();
        kept = state.mstore.jekt_held_insert_queued(&row, now);
        fresh = matches!(kept, Ok(true));
        // A sender on the network stops sending it again; the hold tells it how it ends.
        super::jekt_hold::tell_sender_accepted(req, matches!(kept, Ok(true)));
    }
    match kept {
        Ok(true) => {
            if let Ok(Some(row)) = state.mstore.jekt_held_unread_get(uid, id) {
                ticket.set_deadline(row.deadline_ms());
            }
            let mut waiting = waiting();
            waiting.retain(|w| !(Arc::ptr_eq(&w.mstore, &state.mstore) && w.id == id));
            let unrecorded = job.then_some(Unrecorded { fresh, replayed_at: replayed_at.filter(|at| *at > 0), kept_at_ms: now });
            waiting.push(Waiting { mstore: state.mstore.clone(), id: id.to_string(), uid: uid.to_string(), ticket, job, unrecorded });
        }
        Ok(false) => tracing::warn!(target_uid = %uid, "a queued message has no copy on disk"),
        Err(e) => tracing::warn!(target_uid = %uid, error = %e, "a queued message has no copy on disk"),
    }
}

/// Tell the run of the job's message `id` that the message is with its agent. Whoever delivered it calls this once the
/// delivery has returned: `keep` runs under the delivery's lock, where the ledger is not to be written.
pub(crate) fn record_kept(state: &AppState, id: &str) {
    let here = |w: &Waiting| Arc::ptr_eq(&w.mstore, &state.mstore) && w.id == id;
    let Some(unrecorded) = waiting().iter().find(|w| here(w)).and_then(|w| w.unrecorded) else { return };
    hook_runs(state);
    let recorded = state.cron_scheduler.runs().is_some_and(|runs| runs.message_kept(id, unrecorded.replayed_at));
    // Stopped before its run could be told: its message is taken back all the same.
    let over = |runs: &Arc<crate::backend::jobs::RunLedger>| runs.store().job_run_get(id).ok().flatten().is_some_and(|run| !run.is_open());
    let stopped = !recorded && state.cron_scheduler.runs().is_some_and(over);
    if stopped {
        call_back(state, id);
    }
    let mut waiting = waiting();
    if !recorded && !stopped && unrecorded.fresh {
        // The run can't wait for it: no copy, so it goes as any delivery does.
        waiting.retain(|w| !here(w));
        if let Err(e) = state.mstore.jekt_held_delete(id) {
            tracing::warn!(error = %e, "could not take back a message's copy");
        }
    } else if let Some(entry) = waiting.iter_mut().find(|w| here(w)) {
        entry.unrecorded = None;
    }
}

/// Whether the message `id` waits in a queue with its copy on disk: it is not delivered yet.
pub(super) fn is_waiting(mstore: &Store, id: &str) -> bool {
    waiting().iter().any(|w| std::ptr::eq(Arc::as_ptr(&w.mstore), mstore) && w.id == id)
}

/// A failed try of the row `id`: its agent's held messages wait, and the last try drops it.
async fn counted_try(state: &AppState, uid: &str, id: &str, why: &str) -> Result<(), StoreError> {
    let Some(row) = state.mstore.jekt_held_unread_get(uid, id)? else { return Ok(()) };
    if super::jekt_held::gave_up_after_a_try(state, &row, why.to_string()).await {
        return Ok(());
    }
    state.mstore.jekt_held_release_claim(id)
}

/// Finish the copies of the messages that have left their queues, and keep the claim on the rest.
pub(super) async fn settle(state: &AppState) {
    // A delivery that never came back to say so: its run is told here.
    let old = agentmux_common::time::now_ms() - UNRECORDED_LIMIT_MS;
    let untold: Vec<String> = waiting()
        .iter()
        .filter(|w| Arc::ptr_eq(&w.mstore, &state.mstore) && w.unrecorded.is_some_and(|u| u.kept_at_ms <= old))
        .map(|w| w.id.clone())
        .collect();
    untold.iter().for_each(|id| record_kept(state, id));
    let mut ended = Vec::new();
    {
        let now = agentmux_common::time::now_ms();
        let mut waiting = waiting();
        waiting.retain(|w| {
            if !Arc::ptr_eq(&w.mstore, &state.mstore) {
                return true;
            }
            w.ticket.expire(now);
            // Its run hears of it first (`record_kept`).
            match w.ticket.end().filter(|_| w.unrecorded.is_none()) {
                Some(how) => {
                    ended.push((w.id.clone(), w.uid.clone(), how, w.job));
                    false
                }
                None => {
                    if let Err(e) = w.mstore.jekt_held_claim_queued(&w.id, &w.uid, now) {
                        tracing::warn!(error = %e, "could not keep the claim on a queued message's copy");
                    }
                    true
                }
            }
        });
    }
    for (id, uid, how, job) in ended {
        // A job's run is told before the row is touched. A landing tells it itself.
        match how {
            QueuedEnd::Written => {}
            QueuedEnd::Undelivered(Undelivered::Stopped) if job => {
                if let Some(runs) = state.cron_scheduler.runs() {
                    runs.message_stopped(&id);
                }
            }
            _ if job => state.cron_scheduler.message_returned(&id),
            _ => {}
        }
        let done = match how {
            QueuedEnd::Written => match state.mstore.jekt_held_unread_get(&uid, &id) {
                Ok(Some(row)) => {
                    super::jekt_held::finish_queued(state, &row).await;
                    Ok(())
                }
                other => other.map(|_| ()),
            },
            QueuedEnd::Lost => state.mstore.jekt_held_release_claim(&id),
            // The agent waits from here on, so a turn that fails each time is not started again at once.
            QueuedEnd::TryFailed => counted_try(state, &uid, &id, "the turn ended before the message reached the agent").await,
            QueuedEnd::Again { counted } => match state.mstore.jekt_held_mark_again(&id) {
                Ok(()) if counted => counted_try(state, &uid, &id, "the agent's process ended before it acted on the message").await,
                Ok(()) => state.mstore.jekt_held_release_claim(&id),
                failed => failed,
            },
            // What refused it may refuse it again at once (a limit with no known reset): the agent waits.
            QueuedEnd::Refused => {
                let block_id = state.reactive_handler.block_for_uid(&uid).unwrap_or_default();
                crate::backend::reactive::start_wait::begin(&uid, &block_id);
                state.mstore.jekt_held_mark_again(&id).and_then(|()| state.mstore.jekt_held_release_claim(&id))
            }
            QueuedEnd::Discarded => state.mstore.jekt_held_delete(&id),
            // Whoever gave it up writes the notes; the receipt goes from the row, which only the copy has.
            QueuedEnd::Undelivered(why) => {
                if let Ok(Some(row)) = state.mstore.jekt_held_unread_get(&uid, &id) {
                    super::undelivered::receipt(&row, why);
                    // A stop is said by whoever keeps the copy: the controller only ended it.
                    if why == Undelivered::Stopped {
                        super::undelivered::row_note(state, &row, why);
                    }
                }
                state.mstore.jekt_held_delete(&id)
            }
        };
        if let Err(e) = done {
            tracing::warn!(target_uid = %uid, error = %e, "could not finish a queued message's copy");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::reactive::queued_copy::QueuedCopy;

    #[tokio::test]
    async fn a_turn_that_ends_without_writing_a_message_is_a_counted_try_and_its_agent_waits() {
        let state = crate::server::tests::test_state();
        let request = InjectionRequest {
            target_agent: "busy".into(),
            message: "hello".into(),
            source_agent: Some("tester".into()),
            delivery_tier: Some("host".into()),
            request_id: Some("req-turn-failed".into()),
            audit_source_uid: "uid-tester".into(),
            ..Default::default()
        };
        let (copy, ticket) = QueuedCopy::new();
        copy.turn_began();
        keep(&state, &request, "req-turn-failed", "uid-turn-failed", ticket);
        drop(copy);
        settle(&state).await;
        let row = state.mstore.jekt_held_unread_get("uid-turn-failed", "req-turn-failed").unwrap().expect("kept");
        assert_eq!(row.attempts, 1);
        assert!(super::super::jekt_held::waits_after_a_failed_try(&state, "uid-turn-failed"), "not at once");
        assert!(state.mstore.jekt_held_claim_for_replay("req-turn-failed", agentmux_common::time::now_ms()).unwrap(), "free for when the agent runs");
    }

    #[tokio::test]
    async fn a_refused_message_keeps_its_agent_waiting_and_says_it_is_the_same_one() {
        let state = crate::server::tests::test_state();
        let request = InjectionRequest {
            target_agent: "busy".into(),
            message: "hello".into(),
            source_agent: Some("tester".into()),
            delivery_tier: Some("host".into()),
            request_id: Some("req-again".into()),
            audit_source_uid: "uid-tester".into(),
            ..Default::default()
        };
        let (copy, ticket) = QueuedCopy::new();
        copy.queued();
        keep(&state, &request, "req-again", "uid-again", ticket);
        copy.refused();
        settle(&state).await;
        let row = state.mstore.jekt_held_unread_get("uid-again", "req-again").unwrap().expect("kept");
        assert_eq!(row.attempts, 0, "a refusal is not a failed try");
        assert!(super::super::jekt_held::waits_after_a_failed_try(&state, "uid-again"), "not at once");
        let given = crate::backend::reactive::held_request::request_from_held(&row);
        assert!(given.given_again && given.message == "hello", "{}", given.message);
        assert!(state.mstore.jekt_held_claim_for_replay("req-again", agentmux_common::time::now_ms()).unwrap());
    }

    #[tokio::test]
    async fn a_message_past_its_time_in_a_queue_is_neither_run_nor_swept_until_the_queue_gives_it_up() {
        let state = crate::server::tests::test_state();
        let request = InjectionRequest {
            target_agent: "busy".into(),
            message: "hello".into(),
            source_agent: Some("tester".into()),
            delivery_tier: Some("host".into()),
            request_id: Some("req-expired".into()),
            audit_source_uid: "uid-tester".into(),
            expires_at_ms: Some(agentmux_common::time::now_ms() - 1),
            ..Default::default()
        };
        let (copy, ticket) = QueuedCopy::new();
        copy.queued();
        keep(&state, &request, "req-expired", "uid-busy", ticket);
        assert!(copy.is_over(), "no turn starts with it");
        let now = agentmux_common::time::now_ms();
        let row = || state.mstore.jekt_held_unread_get("uid-busy", "req-expired").unwrap();
        state.mstore.jekt_held_delete_expired(now).unwrap();
        assert!(row().is_some(), "a queue holds it: its sender is not told yet");
        settle(&state).await;
        state.mstore.jekt_held_delete_expired(now).unwrap();
        assert!(row().is_none(), "given up, and dropped");
    }
}
