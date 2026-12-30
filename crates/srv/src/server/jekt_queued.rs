// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The disk copy of a message that so far waits only in its agent's queue (`reactive::queued_copy`): a row of the hold,
//! claimed while the queue has it. Written: the row goes and its sender is told it arrived. Dropped unwritten: the claim
//! is given up and the replay delivers it. Dropped by a turn that began with it: a failed try, counted, and the next one
//! waits for the claim to run out. AgentMux stopped: the claim runs out and the replay delivers it.
//!
//! Only a message the hold can give back as it came is kept (`may_keep`).

use std::sync::{Arc, Mutex, MutexGuard};

use super::AppState;
use crate::backend::reactive::queued_copy::{CopyTicket, QueuedEnd};
use crate::backend::reactive::types::InjectionRequest;
use crate::backend::storage::store::Store;

/// The hold reason of a row made for a queued message: ready as soon as its claim is given up, and not taken for an
/// earlier copy of what a sender sends again.
const REASON_QUEUED: &str = "queued";

struct Waiting {
    mstore: Arc<Store>,
    id: String,
    uid: String,
    ticket: CopyTicket,
}

fn waiting() -> MutexGuard<'static, Vec<Waiting>> {
    static WAITING: Mutex<Vec<Waiting>> = Mutex::new(Vec::new());
    WAITING.lock().unwrap_or_else(|e| e.into_inner())
}

/// Have the delivery path hand each queued message here.
pub(crate) fn install(state: &AppState) {
    let kept = state.clone();
    state.reactive_handler.set_copy_keeper(Arc::new(move |req, id, uid, ticket| keep(&kept, req, id, uid, ticket)));
}

/// What the hold keeps, it keeps in full: a message it would give back with less proof, or without what it carried, is
/// not copied.
fn may_keep(state: &AppState, req: &InjectionRequest) -> bool {
    let proven = req.delivery_tier.as_deref() == Some("host") || super::jekt_hold::verified_peer(req);
    proven
        && !super::jekt_hold::carries_service(req)
        && req.source_agent.as_deref() != Some("cron")
        && !super::jekt_hold::is_one_step_message(state, req)
        && !(req.files.is_none() && req.files_delivery.is_some())
        && super::jekt_terms::refuse_hold_of_action(req).is_none()
}

/// Runs inside the delivery, so the row is there before the sender is answered.
fn keep(state: &AppState, req: &InjectionRequest, id: &str, uid: &str, ticket: CopyTicket) {
    if ticket.end() == Some(QueuedEnd::Written) {
        return;
    }
    let now = agentmux_common::time::now_ms();
    // A replayed message has its row already, whatever it was held as.
    let mut kept = state.mstore.jekt_held_claim_queued(id, uid, now);
    if matches!(kept, Ok(false)) && may_keep(state, req) {
        let mut row = super::jekt_hold::held_row(req, id.to_string(), now);
        row.target_uid = uid.to_string();
        row.hold_reason = REASON_QUEUED.to_string();
        kept = state.mstore.jekt_held_insert_queued(&row, now);
        // A sender on the network stops sending it again; the hold tells it how it ends.
        super::jekt_hold::tell_sender_accepted(req, matches!(kept, Ok(true)));
    }
    match kept {
        Ok(true) => {
            let mut waiting = waiting();
            waiting.retain(|w| !(Arc::ptr_eq(&w.mstore, &state.mstore) && w.id == id));
            waiting.push(Waiting { mstore: state.mstore.clone(), id: id.to_string(), uid: uid.to_string(), ticket });
        }
        Ok(false) => tracing::warn!(target_uid = %uid, "a queued message has no copy on disk"),
        Err(e) => tracing::warn!(target_uid = %uid, error = %e, "a queued message has no copy on disk"),
    }
}

/// Whether the message `id` waits in a queue with its copy on disk: it is not delivered yet.
pub(super) fn is_waiting(mstore: &Store, id: &str) -> bool {
    waiting().iter().any(|w| std::ptr::eq(Arc::as_ptr(&w.mstore), mstore) && w.id == id)
}

/// Finish the copies of the messages that have left their queues, and keep the claim on the rest.
pub(super) async fn settle(state: &AppState) {
    let mut ended = Vec::new();
    {
        let now = agentmux_common::time::now_ms();
        let mut waiting = waiting();
        waiting.retain(|w| {
            if !Arc::ptr_eq(&w.mstore, &state.mstore) {
                return true;
            }
            match w.ticket.end() {
                Some(how) => {
                    ended.push((w.id.clone(), w.uid.clone(), how));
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
    for (id, uid, how) in ended {
        let done = match how {
            QueuedEnd::Written => match state.mstore.jekt_held_unread_get(&uid, &id) {
                Ok(Some(row)) => {
                    super::jekt_held::finish_queued(state, &row).await;
                    Ok(())
                }
                other => other.map(|_| ()),
            },
            QueuedEnd::Lost => state.mstore.jekt_held_release_claim(&id),
            // The claim is not given up: a turn that fails each time must not be started again at once.
            QueuedEnd::TryFailed => match state.mstore.jekt_held_unread_get(&uid, &id) {
                Ok(Some(row)) => {
                    let why = "the turn ended before the message reached the agent".to_string();
                    super::jekt_held::gave_up_after_a_try(state, &row, why).await;
                    Ok(())
                }
                other => other.map(|_| ()),
            },
            QueuedEnd::Discarded => state.mstore.jekt_held_delete(&id),
            // Whoever gave it up writes the notes; the receipt goes from the row, which only the copy has.
            QueuedEnd::Undelivered(why) => {
                if let Ok(Some(row)) = state.mstore.jekt_held_unread_get(&uid, &id) {
                    super::undelivered::receipt(&row, why);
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
    async fn a_turn_that_ends_without_writing_a_message_is_a_counted_try_and_not_started_again_at_once() {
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
        keep(&state, &request, "req-turn-failed", "uid-busy", ticket);
        drop(copy);
        settle(&state).await;
        let row = state.mstore.jekt_held_unread_get("uid-busy", "req-turn-failed").unwrap().expect("kept");
        assert_eq!(row.attempts, 1);
        assert!(!state.mstore.jekt_held_claim_for_replay("req-turn-failed", agentmux_common::time::now_ms()).unwrap(), "not at once");
    }
}
