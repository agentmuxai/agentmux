// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The message digest in delivery (`backend::message_digest`, `SPEC_JEKT_HOLD_FOR_COLD_SESSIONS_2026_10_25.md` §10):
//! which message for a running agent waits, what its held row keeps, what its sender is told, when the waiting ones
//! go, and the send-ahead that keeps a sender's messages in order. The rows are replayed by `jekt_held`.

use serde_json::{json, Value};

use crate::backend::cold_hold;
use crate::backend::message_digest::{self, MAX_WAITING, REASON_DIGEST, WAIT_MS};
use crate::backend::reactive::handler::LookupOutcome;
use crate::backend::reactive::InjectionRequest;
use crate::backend::storage::jekt_held::HeldJekt;
use crate::backend::storage::store::Store;

use super::jekt_held::{reachable, replay_in_order, ReplayOutcome, DIGEST_ORDER};
use super::AppState;

/// What delivery knows of the agent a message is for.
#[derive(Debug, Clone, Copy)]
pub(super) struct Receiver<'a> {
    pub uid: &'a str,
    pub slug: &'a str,
    /// `cold_hold::session_activity`'s answer: whether a turn is in flight, and when it last wrote output.
    pub activity: Option<(bool, Option<i64>)>,
    /// Whether its harness takes a message into a turn already running ([`joins_running_turns`]).
    pub joins: bool,
    /// Whether it has a process ([`has_a_process`]).
    pub running: bool,
    /// How long it must be quiet to count as cold; `None` when the cold hold is off.
    pub cold_after_ms: Option<i64>,
}

/// Whether the harness of `block_id` takes a message into the turn it is running. A persistent one does; another queues
/// it as a turn of its own, in memory, so a digest would save nothing and a restart could lose it.
pub(super) fn joins_running_turns(block_id: &str) -> bool {
    use crate::backend::blockcontroller::{get_controller, persistent::PersistentSubprocessController};
    get_controller(block_id).is_some_and(|c| c.as_any().downcast_ref::<PersistentSubprocessController>().is_some())
}

/// Whether the persistent harness of `block_id` has a process, or one starting: it keeps its controller before the
/// first one (after AgentMux restarts) and after one ends (a stop, a crash), and a message to it then starts it.
pub(super) fn has_a_process(block_id: &str) -> bool {
    use crate::backend::blockcontroller::{get_controller, persistent::PersistentSubprocessController};
    get_controller(block_id).is_some_and(|c| c.as_any().downcast_ref::<PersistentSubprocessController>().is_some_and(|p| !p.needs_spawn()))
}

/// Whether the harness of `block_id` keeps a process and has none, so that a delivery would start one: a persistent, ACP or
/// MSP agent after a stop or a crash, or before its first one (`agent_route::route_agent_message_from`). `false` for a
/// harness that runs a process per turn, which has none between turns in the ordinary way, and for one a delivery never
/// starts (App Server, a terminal).
pub(super) fn awaits_a_process(block_id: &str) -> bool {
    use crate::backend::blockcontroller::{get_controller, persistent::PersistentSubprocessController, session_agent::session_agent};
    get_controller(block_id).is_some_and(|c| {
        c.as_any().downcast_ref::<PersistentSubprocessController>().is_some_and(|p| p.needs_spawn())
            || session_agent(c.as_ref()).is_some_and(|a| !a.is_running())
    })
}

/// Whether the message hands the agent a task or unblocks one: it names a task that is for the agent and not taken yet,
/// or one of its own that is stopped, or its sender filed the agent a task a moment ago. Naming a task the agent is
/// already working on does neither.
fn hands_over_or_unblocks(identity: &Store, req: &InjectionRequest, to: &Receiver, now_ms: i64) -> bool {
    let mut named = cold_hold::task_numbers(&req.message);
    named.extend(req.terms.as_deref().and_then(|t| t.task.as_deref()).map(cold_hold::task_numbers).unwrap_or_default());
    if identity.work_numbers_handed_or_stopped(&named, to.uid, to.slug).unwrap_or(true) {
        return true;
    }
    let sender = req.source_agent.as_deref().unwrap_or("");
    identity
        .work_filed_for_since(&req.audit_source_uid, sender, to.uid, to.slug, now_ms - cold_hold::FILED_WINDOW_MS)
        .unwrap_or(true)
}

/// Why `req` goes to `to` at once, or `None` when it waits in a digest. `proven_peer`: the LAN or WAN checks proved the
/// sender; `sender_marked`: the sender is itself waiting for its person to confirm a message. Reads the stores.
pub(super) fn why_not(
    mstore: &Store,
    identity: &Store,
    req: &InjectionRequest,
    to: &Receiver,
    proven_peer: bool,
    sender_marked: bool,
    now_ms: i64,
) -> Option<&'static str> {
    if !message_digest::enabled(mstore, to.uid) {
        return Some("its digest is off");
    }
    if let Some(why) = message_digest::why_at_once(req, proven_peer, now_ms) {
        return Some(why);
    }
    if sender_marked {
        return Some("its sender is waiting for its person");
    }
    if !to.joins {
        return Some("its harness cannot take a message into a running turn");
    }
    // A waiting message would start nothing; delivered now, it starts the agent.
    if !to.running {
        return Some("it has no process");
    }
    let Some((false, last_output)) = to.activity else {
        return Some("a turn is in flight, or nothing here can tell");
    };
    if to.cold_after_ms.is_some_and(|after| cold_hold::is_cold(last_output, now_ms.saturating_add(WAIT_MS), after)) {
        return Some("its session would be cold by the time the digest goes");
    }
    if hands_over_or_unblocks(identity, req, to, now_ms) {
        return Some("it hands over or unblocks a task");
    }
    None
}

/// `row`, the generic held row of `req`, as a digest keeps it: with its sender's expiry by whichever way it was said,
/// and, for a message that came in a checked envelope, the kind the envelope proved.
pub(super) fn keep_for_digest(mut row: HeldJekt, req: &InjectionRequest, now_ms: i64) -> HeldJekt {
    row.hold_reason = REASON_DIGEST.to_string();
    row.sender_expires_at_ms = message_digest::expiry_of(req, now_ms);
    if let Some(delivery) = req.v2.as_ref() {
        let mut kept: Value = serde_json::from_str(&row.wan_json).ok().filter(Value::is_object).unwrap_or_else(|| json!({}));
        kept["digest"] = json!({ "kind": delivery.kind, "expires": delivery.expires });
        row.wan_json = kept.to_string();
    }
    row
}

/// A message of `target_uid`'s digest was just stored: remember that one waits, and send them all now if it was the
/// last there was room for. Returns when the digest goes at the latest.
pub(super) fn stored(mstore: &Store, target_uid: &str, now_ms: i64) -> i64 {
    message_digest::note_waiting(true);
    let (count, oldest) = mstore.jekt_held_digest_waiting(target_uid).ok().flatten().unwrap_or((1, now_ms));
    if count >= MAX_WAITING {
        crate::backend::reactive::held_jekt_wake().notify_one();
    }
    oldest.saturating_add(WAIT_MS)
}

/// The answer to a sender whose message waits in a digest.
pub(super) fn answer(target: &str, request_id: &str, by_ms: i64) -> Value {
    json!({
        "success": false,
        "held": true,
        "held_reason": REASON_DIGEST,
        "retry_when": "digest_sent",
        "deliver_by_ms": by_ms,
        "request_id": request_id,
        "error": format!(
            "agent {target} takes messages like this in a digest — delivered with the others within 10 minutes. \
             To deliver it now, send it again with urgent: true"
        ),
    })
}

/// Whether the rows waiting in `uid`'s digest go now: they are due, a turn is in flight (they join it), the digest has
/// been switched off, or the harness can no longer take them into a turn.
pub(super) fn open(mstore: &Store, uid: &str, activity: Option<(bool, Option<i64>)>, joins: bool, now_ms: i64) -> bool {
    let Ok(Some((count, oldest))) = mstore.jekt_held_digest_waiting(uid) else {
        return false;
    };
    !joins || matches!(activity, Some((true, _))) || message_digest::due(count, oldest, now_ms) || !message_digest::enabled(mstore, uid)
}

/// Before a message that does not wait: deliver what its sender has waiting for the same agent, oldest first, so the
/// sender's messages keep their order. One that cannot be delivered now stays, and the replay takes it: nothing is
/// pushed at an agent that is signed out, out of quota or offline. An agent with no process gets them when the message
/// they go ahead of is about to start it, and not otherwise.
pub(super) async fn send_ahead(state: &AppState, req: &InjectionRequest) {
    if !message_digest::any_waiting() {
        return;
    }
    let Some(source) = req.source_agent.clone().filter(|s| !s.is_empty()) else { return };
    let Some(route) = crate::backend::reactive::sanitize::route_name(&req.target_agent) else { return };
    let LookupOutcome::One(reg) = state.reactive_handler.lookup_delivery_target(&route) else { return };
    let Some(uid) = reg.uid else { return };
    // A message that itself waits for the agent's start takes nothing ahead of it.
    if reachable(state, &uid, None).await.is_none() || super::jekt_start::registered_agent_waits(state, req, &uid) {
        return;
    }
    // Before the rows are read: the replay then has none of them half delivered, and takes none while these go.
    let _order = DIGEST_ORDER.lock().await;
    let mstore = state.mstore.clone();
    let now = agentmux_common::time::now_ms();
    let rows = tokio::task::spawn_blocking(move || mstore.jekt_held_digest_from(&uid, &source, now))
        .await
        .ok()
        .and_then(Result::ok)
        .unwrap_or_default();
    for row in rows {
        // One that expired or was already taken does not stop the rest.
        if matches!(replay_in_order(state, row).await, ReplayOutcome::Deferred | ReplayOutcome::Failed) {
            break;
        }
    }
}

#[cfg(test)]
#[path = "jekt_digest_tests.rs"]
mod tests;
