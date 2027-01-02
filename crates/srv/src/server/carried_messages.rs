// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What others sent an agent that still waited in the pane it left with Move here (`blockcontroller::waiting_others`) is given
//! to it in the pane it is in now: in order, each once, with the marker it came with. What the agent can't take now stays, and
//! is tried again as a message held for an agent that isn't running is.

use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::sync::{Arc, LazyLock, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use super::agent_handlers::{run_agent_turn_joining, AgentTurnDeps, TurnRegistration};
use super::app_api::agent_attach::{DESIRED_STOPPED, META_DESIRED};
use super::lan_gate::jekt::may_message;
use super::{jekt_held, AppState};
use crate::backend::blockcontroller::waiting_others::{self, WaitingOther};
use crate::backend::message_origin::OriginRelation;
use crate::backend::obj::{meta_get_string, Block};
use crate::backend::reactive::{held_notes, is_transient_delivery_error};
use crate::backend::storage::StoreError;
use crate::backend::supervisor::send_gate::NO_LONGER_WANTED;
use crate::backend::worker_failure_note::as_held_try;
use crate::backend::reactive::queued_copy::Undelivered;
use crate::backend::worker_notes::HeldEnd;
use agentmux_common::time::now_ms;

/// How often what waits is looked at. One the agent refused waits longer than that (`waiting_others::failed`).
const LOOK_EVERY: Duration = Duration::from_secs(30);
/// The longest a move waits for a message that is being given at that moment.
const HOLD_BACK_WITHIN: Duration = Duration::from_secs(5);

/// The agents being given their messages now: one pass each at a time, so none goes twice or ahead of another.
static GIVING: LazyLock<Mutex<HashSet<String>>> = LazyLock::new(Default::default);
/// The agents on their way to another pane, by how many moves: nothing is given to them meanwhile.
static MOVING: LazyLock<Mutex<HashMap<String, usize>>> = LazyLock::new(Default::default);

fn lock<T>(of: &Mutex<T>) -> MutexGuard<'_, T> {
    of.lock().unwrap_or_else(|e| e.into_inner())
}

struct Giving(String);

impl Giving {
    fn to(uid: &str) -> Option<Self> {
        lock(&GIVING).insert(uid.to_string()).then(|| Self(uid.to_string()))
    }
}

impl Drop for Giving {
    fn drop(&mut self) {
        lock(&GIVING).remove(&self.0);
    }
}

/// While it is there, nothing that is carried for the agent is given to it. What waits is looked at again within [`LOOK_EVERY`].
pub(crate) struct HeldBack(String);

impl Drop for HeldBack {
    fn drop(&mut self) {
        let mut moving = lock(&MOVING);
        if let Some(moves) = moving.get_mut(&self.0) {
            *moves -= 1;
            if *moves == 0 {
                moving.remove(&self.0);
            }
        }
    }
}

/// Agent `uid` is about to leave its pane. A message that is being given to it there has arrived when this returns.
pub(crate) async fn hold_back(uid: &str) -> HeldBack {
    *lock(&MOVING).entry(uid.to_string()).or_default() += 1;
    let held_back = HeldBack(uid.to_string());
    // The message being given can itself be what brings the agent to its pane.
    if TRYING.try_with(|trying| trying.uid == uid).unwrap_or(false) {
        return held_back;
    }
    let until = Instant::now() + HOLD_BACK_WITHIN;
    while lock(&GIVING).contains(uid) && Instant::now() < until {
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    held_back
}

/// One try of a carried message.
struct Trying {
    uid: String,
    /// What the pane was last told of why the agent can't take it.
    said: Arc<Mutex<Option<String>>>,
}

tokio::task_local! {
    static TRYING: Trying;
}

/// Whether a pane is to say that a turn was refused for `refusal`: not when a carried message is tried again and the pane has said so.
pub(crate) fn is_news(refusal: &str) -> bool {
    TRYING.try_with(|trying| lock(&trying.said).replace(refusal.to_string()).as_deref() != Some(refusal)).unwrap_or(true)
}

/// Give agent `uid`, in pane `block_id`, what is carried for it, up to the first message it can't take. Not while it moves.
pub(crate) async fn deliver(state: &AppState, uid: &str, block_id: &str) {
    let Some(_giving) = Giving::to(uid) else { return };
    give_in_order(state, uid, block_id).await;
}

/// Look at what waits for agent `uid`, and give it what it can take. Its pane is read with the guard taken and no move under way:
/// a move that begins now waits for this look, so the pane is not one the agent has left meanwhile.
async fn look(state: &AppState, uid: &str) {
    let Some(_giving) = Giving::to(uid) else { return };
    if lock(&MOVING).contains_key(uid) {
        return;
    }
    if let Some(block_id) = ready_pane(state, uid).await {
        give_in_order(state, uid, &block_id).await;
    }
}

async fn give_in_order(state: &AppState, uid: &str, block_id: &str) {
    let deps = AgentTurnDeps::from_state(state);
    while !lock(&MOVING).contains_key(uid) {
        end_expired(state, uid).await;
        let Some(message) = waiting_others::next_for(uid) else { return };
        match may_still_come(state, uid, block_id, &message) {
            Ok(true) => {}
            Ok(false) => {
                tracing::info!(uid, block_id, "a message that went with the agent is from someone it is not shared with now; dropped");
                message.origin.copy.discarded();
                waiting_others::given(uid, &message);
                drop(crate::backend::worker_failure_note::take_failed_note(&id_of(uid, &message)));
                continue;
            }
            // It stays, for the next look.
            Err(e) => return tracing::warn!(uid, error = %e, "can't read who the agent is shared with"),
        }
        if !give(state, &deps, uid, block_id, &message).await {
            return;
        }
    }
}

/// Whether agent `uid` may be given `message` now: another person's only while they are paired and the agent is shared with them.
fn may_still_come(state: &AppState, uid: &str, block_id: &str, message: &WaitingOther) -> Result<bool, StoreError> {
    let Some(person) = message.origin.person.as_ref().filter(|p| p.relation == OriginRelation::Other) else { return Ok(true) };
    if state.mstore.agent_def_get(uid)?.is_some() {
        return may_message(state, &person.id, uid);
    }
    // An agent with no definition is shared by the name it goes by.
    for name in state.reactive_handler.names_for_block(block_id) {
        if may_message(state, &person.id, &name)? {
            return Ok(true);
        }
    }
    Ok(false)
}

fn id_of(uid: &str, message: &WaitingOther) -> String {
    message.origin.msg_id.clone().unwrap_or_else(|| format!("carried:{uid}"))
}

/// Tell the parties that `message`, carried for agent `uid`, was given up.
fn say_undelivered(state: &AppState, uid: &str, message: &WaitingOther, why: Undelivered) {
    let Some(from) = message.origin.from.as_deref() else { return };
    // A name the sender only claimed starts with `?`.
    let here = message.origin.delivery == Some(crate::backend::message_origin::OriginDelivery::Host) && !from.starts_with('?');
    super::undelivered::say(state, from, here, uid, why);
}

/// Drop what is carried for agent `uid` and has run out of time, and tell whoever heard that a try had failed.
async fn end_expired(state: &AppState, uid: &str) {
    for message in waiting_others::take_expired(uid, now_ms()) {
        let id = id_of(uid, &message);
        tracing::warn!(uid, id, "a message that went with the agent was not delivered in its time; dropped");
        say_undelivered(state, uid, &message, Undelivered::Expired);
        jekt_held::tell_end(state, &id, uid, false, HeldEnd::Expired).await;
    }
}

/// [`end_expired`], unless the agent is being given its messages now: the one under way is not over while it goes, and that pass
/// looks for itself.
async fn end_expired_unless_giving(state: &AppState, uid: &str) {
    if let Some(_giving) = Giving::to(uid) {
        end_expired(state, uid).await;
    }
}

/// Give agent `uid` one message. Whether that one is done with, and the next can be given.
async fn give(state: &AppState, deps: &AgentTurnDeps, uid: &str, block_id: &str, message: &WaitingOther) -> bool {
    held_notes::put_back(block_id, message.notes.clone());
    let id = id_of(uid, message);
    let said = Arc::new(Mutex::new(waiting_others::refusal(uid, block_id)));
    let turn = run_agent_turn_joining(deps, block_id.to_string(), message.text.clone(), None, TurnRegistration::Register, message.origin.clone(), message.files.clone(), None, message.recorded);
    let mut turn = std::pin::pin!(TRYING.scope(Trying { uid: uid.to_string(), said: said.clone() }, turn));
    // Named, as a held message's try is: once the lead has been told why one failed, the next ones say nothing.
    let sent = std::future::poll_fn(|cx| as_held_try(&id, || turn.as_mut().poll(cx))).await;
    let Err(error) = sent else {
        done_unless_it_reports(block_id, message);
        let failed_tries = waiting_others::given(uid, message).into();
        jekt_held::tell_end(state, &id, uid, false, HeldEnd::Delivered { failed_tries }).await;
        return true;
    };
    if jekt_held::waits_for_the_gate(&error) {
        jekt_held::mark_needs_login(uid);
        return false;
    }
    if is_transient_delivery_error(&error) {
        return false;
    }
    if jekt_held::no_try_changes(&error) || error == NO_LONGER_WANTED {
        tracing::warn!(uid, block_id, error, "a message that went with the agent is refused for good; dropped");
        match end_of_refusal(&error) {
            Some(_) => {
                message.origin.copy.undelivered(Undelivered::Refused);
                say_undelivered(state, uid, message, Undelivered::Refused);
            }
            None => message.origin.copy.discarded(),
        }
        waiting_others::given(uid, message);
        match end_of_refusal(&error) {
            Some(end) => jekt_held::tell_end(state, &id, uid, false, end).await,
            // Nothing to say, and no id stays behind for a message that is gone.
            None => drop(crate::backend::worker_failure_note::take_failed_note(&id)),
        }
        return true;
    }
    let refusal = lock(&said).take().map(|why| (block_id.to_string(), why));
    let given_up = waiting_others::failed(uid, message, refusal, now_ms());
    if given_up {
        tracing::warn!(uid, block_id, error, "a message that went with the agent is given up after repeated failures");
        say_undelivered(state, uid, message, Undelivered::Failed);
        let tries = waiting_others::MAX_TRIES.into();
        jekt_held::tell_end(state, &id, uid, false, HeldEnd::GivenUp { tries, last_error: error }).await;
    } else {
        tracing::info!(uid, block_id, error, "a message that went with the agent waits: it can't take it now");
    }
    given_up
}

/// A given message's copy on disk is done with when nothing will say that it wrote it: a terminal agent takes it as
/// keystrokes. Every other kind says so itself (`reactive::queued_copy`).
fn done_unless_it_reports(block_id: &str, message: &WaitingOther) {
    use crate::backend::blockcontroller::{get_controller, BLOCK_CONTROLLER_ACP, BLOCK_CONTROLLER_APP_SERVER, BLOCK_CONTROLLER_MSP, BLOCK_CONTROLLER_PERSISTENT, BLOCK_CONTROLLER_SUBPROCESS};
    const REPORT: [&str; 5] = [BLOCK_CONTROLLER_ACP, BLOCK_CONTROLLER_APP_SERVER, BLOCK_CONTROLLER_MSP, BLOCK_CONTROLLER_PERSISTENT, BLOCK_CONTROLLER_SUBPROCESS];
    if !get_controller(block_id).is_some_and(|c| REPORT.contains(&c.controller_type())) {
        message.origin.copy.written();
    }
}

/// What whoever watches the agent is told when a message is dropped unsent: a refusal only for a set-up no try changes. A
/// continuation the Supervisor no longer wants is not one: the agent can run.
fn end_of_refusal(error: &str) -> Option<HeldEnd> {
    jekt_held::no_try_changes(error).then_some(HeldEnd::Refused)
}

/// The pane agent `uid` is in, when it can be given a message there now.
async fn ready_pane(state: &AppState, uid: &str) -> Option<String> {
    let block_id = state.reactive_handler.block_for_uid(uid)?;
    jekt_held::reachable(state, uid, None).await?;
    let (mstore, id) = (state.mstore.clone(), block_id.clone());
    let block = tokio::task::spawn_blocking(move || mstore.get::<Block>(&id).ok().flatten()).await.ok().flatten()?;
    // A stopped agent is not started for these.
    (meta_get_string(&block.meta, META_DESIRED, "") != DESIRED_STOPPED).then_some(block_id)
}

/// Try again what an agent could not take, once its wait is over.
pub(crate) fn install(state: &AppState) {
    let state = state.clone();
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(LOOK_EVERY).await;
            for uid in waiting_others::agents() {
                // Also of an agent that can't be reached, or whose next try is a while off.
                end_expired_unless_giving(&state, &uid).await;
                if waiting_others::due(&uid, now_ms()) {
                    look(&state, &uid).await;
                }
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_setup_no_try_changes_is_told_as_a_refusal() {
        let cannot_run = crate::backend::model_gateway::launch::CODEX_CONTAINER_ROUTE;
        assert!(matches!(end_of_refusal(cannot_run), Some(HeldEnd::Refused)));
        assert!(end_of_refusal(NO_LONGER_WANTED).is_none(), "a dropped continuation: the agent can run");
    }

    #[tokio::test]
    async fn a_message_does_not_run_out_of_time_while_it_is_given() {
        let (state, uid) = (crate::server::tests::test_state(), format!("uid-{}", uuid::Uuid::new_v4()));
        let origin = crate::backend::message_origin::MessageOrigin::from_sender("agent1");
        let late = WaitingOther { text: "late".into(), origin, files: Vec::new(), notes: Vec::new(), recorded: false, expires_at_ms: Some(now_ms() - 1) };
        waiting_others::carry(&uid, vec![late.clone()], now_ms());
        let giving = Giving::to(&uid).unwrap();
        end_expired_unless_giving(&state, &uid).await;
        assert_eq!(waiting_others::next_for(&uid), Some(late));
        drop(giving);
        end_expired_unless_giving(&state, &uid).await;
        assert_eq!(waiting_others::next_for(&uid), None);
    }

    #[tokio::test]
    async fn a_move_waits_for_the_message_that_is_being_given() {
        let uid = format!("uid-{}", uuid::Uuid::new_v4());
        let giving = Giving::to(&uid).unwrap();
        let moving = tokio::spawn({
            let uid = uid.clone();
            async move { hold_back(&uid).await }
        });
        tokio::time::sleep(Duration::from_millis(150)).await;
        assert!(!moving.is_finished());
        drop(giving);
        let first = moving.await.unwrap();
        let second = hold_back(&uid).await;
        drop(first);
        assert!(lock(&MOVING).contains_key(&uid), "another move goes on");
        drop(second);
        assert!(!lock(&MOVING).contains_key(&uid));
    }
}
