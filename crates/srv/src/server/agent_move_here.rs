// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Move an agent here from another pane of this AgentMux.
//!
//! A second pane of an agent that is live in another pane is refused (`open_in_other_pane`). This
//! is the recovery the refused pane offers beside "Go there": stop the pane that holds the agent
//! and let the refused pane have it. The holder pane stays open, showing the same notice with the
//! roles swapped, so the move can be undone from there.
//! Spec: docs/specs/SPEC_AGENT_SAME_PROCESS_DUPLICATE_PANE_RECOVERY_2026_10_01.md §4.3.

use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::backend::blockcontroller::{self, one_live_pane, persistent, waiting_others};
use crate::backend::eventbus::EventBus;
use crate::backend::mps::Broker;
use crate::backend::obj::{self, Block};
use crate::backend::rpc_types::AgentMoveHereResult;
use crate::backend::storage::store::Store;
use crate::sagas::return_typed;

use super::carried_messages::{hold_back, HeldBack};
use super::leaving_pane::Leaving;
use super::AppState;

/// How long the holder's turn in flight may finish before its CLI process is killed.
const MOVE_GRACE: Duration = Duration::from_secs(if cfg!(test) { 3 } else { 10 });
/// How long another pane that is starting the agent may take to have its process.
const START_WAIT: Duration = Duration::from_secs(if cfg!(test) { 1 } else { 10 });
/// How long the claimant waits for the holder's lease to drop after the process is told to stop.
const MOVE_WAIT: Duration = Duration::from_secs(if cfg!(test) { 5 } else { 25 });

/// What a move reads and tells: the panes, and the windows that show them.
pub(crate) struct Panes {
    pub mstore: Arc<Store>,
    pub event_bus: Arc<EventBus>,
    pub broker: Arc<Broker>,
    /// This AgentMux's own address, filed with the pane an agent came to. `None` for a turn a delivery starts: it holds the
    /// lock of the registry of addresses, and came by the address of this pane.
    pub local_web_url: Option<String>,
}

impl Panes {
    pub(crate) fn of(state: &AppState) -> Self {
        Self { mstore: state.mstore.clone(), event_bus: state.event_bus.clone(), broker: state.broker.clone(), local_web_url: Some(state.local_web_url.clone()) }
    }

    async fn block(&self, block_id: &str) -> Result<Option<Block>, String> {
        let (mstore, id) = (self.mstore.clone(), block_id.to_string());
        tokio::task::spawn_blocking(move || mstore.get::<Block>(&id)).await.map_err(|e| e.to_string())?.map_err(|e| e.to_string())
    }
}

/// Stop the pane that holds `block_id`'s agent, wait for the agent to be free, and tell the holder
/// pane where it went. `Ok` with no `from_block` when no other pane held it.
///
/// An agent whose process stays up and which holds no lease (ACP, MSP, app-server) is started here, as it ran there. Claude's
/// starts with the message this pane refused, or its next one.
pub(crate) async fn move_here(state: &AppState, block_id: &str) -> Result<AgentMoveHereResult, String> {
    let panes = Panes::of(state);
    let moved = take(&panes, block_id, None).await?;
    if moved.start_here {
        let block = panes.block(block_id).await?.ok_or_else(|| "block not found".to_string())?;
        super::app_api::agent_attach::resync_for_start(state, &block, "")?;
        super::app_api::agent_attach::set_desired(state, block_id, super::app_api::agent_attach::DESIRED_RUNNING);
    }
    drop(moved.held_back);
    if let Some(uid) = moved.others_wait_for {
        // Not waited for: starting the agent for them can take long.
        let (state, block_id) = (state.clone(), block_id.to_string());
        tokio::spawn(async move { super::carried_messages::deliver(&state, &uid, &block_id).await });
    }
    Ok(AgentMoveHereResult { from_block: moved.from })
}

struct Moved {
    from: Option<String>,
    start_here: bool,
    /// The agent, when messages of others go with it.
    others_wait_for: Option<String>,
    held_back: HeldBack,
}

/// `only_from`: the one pane it may be taken from. Without it, whichever pane has the agent is stopped, as Move here asks.
async fn take(panes: &Panes, block_id: &str, only_from: Option<&str>) -> Result<Moved, String> {
    let block = panes.block(block_id).await?.ok_or_else(|| "block not found".to_string())?;
    let mstore = &panes.mstore;
    let Some(uid) = one_live_pane::agent_of(mstore, block_id, &block.meta) else {
        return Err("this pane has no agent".to_string());
    };
    // Until it is in its new pane, or stays: a message given to it now would run, or start it again, in the pane it leaves.
    let held_back = hold_back(&uid).await;
    let_go_of_a_start(&uid, block_id, only_from.is_none()).await?;
    let running = one_live_pane::runs_in(mstore, &uid, block_id);
    if let Some(other) = running.as_deref().filter(|pane| only_from.is_some_and(|only| only != *pane)) {
        return Err(format!("pane {other} runs the agent"));
    }
    // Nothing runs it: the pane this one says has it, which says from now on that it is here.
    let named = || one_live_pane::named_holder(&block.meta).filter(|_| !one_live_pane::mark_is_over(mstore, &block));
    let mut start_here = false;
    // The agent as its message box knows it, which can be another id than the one its process goes by.
    let box_of = obj::meta_get_string(&block.meta, "agentId", "");
    // From here on nothing sent there starts anything: the window sends what it holds by itself once the turn is over, and other
    // agents don't know of the move.
    let leaving = running.as_deref().map(|holder| Leaving::start(&uid, holder, block_id));
    let give = |from: &str, to: &str, words| {
        let stayed = return_typed::hand_over(mstore, &panes.event_bus, &panes.broker, &box_of, from, to, words);
        return_typed::tell_still_held(&panes.broker, &box_of, from, to, stayed);
    };
    // What the person typed there and nothing has run: taken first, as a stop empties Claude's queue and the others would start
    // the next message when the turn ends.
    let mut waiting = running.as_deref().map(return_typed::take_queued).unwrap_or_default();
    // What others sent goes with the agent. If it does not leave, it gets them where it is (`server::carried_messages`).
    let carry_from = |pane: &str| {
        let others = blockcontroller::get_controller(pane).map(|c| c.take_waiting_others()).unwrap_or_default();
        waiting_others::carry(&uid, others, agentmux_common::time::now_ms());
    };
    if let Some(holder) = &running {
        carry_from(holder);
    }
    if let Some(holder) = &running {
        start_here = stop_holder(mstore, holder).await;
        let deadline = Instant::now() + MOVE_WAIT;
        while one_live_pane::runs_in(mstore, &uid, block_id).is_some() {
            if Instant::now() >= deadline {
                if let Some(leaving) = leaving {
                    leaving.hand_over(waiting, |words| give(holder, holder, words));
                }
                return Err(NOT_IN_TIME.to_string());
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }
    let from = running.or_else(named);
    if let Some(holder) = &from {
        address_here(panes, &uid, holder, block_id).await;
        super::leaving_pane::moved(&uid, holder, block_id);
    }
    // The agent is here: the refusal this pane asked the move for no longer stands, and an Open here mark has done its work.
    crate::backend::open_here_mark::settle_after_move(block_id, mstore, &Some(panes.event_bus.clone()), &panes.broker);
    if let Some(holder) = &from {
        // The pane that lost the agent says so and offers the way back.
        one_live_pane::tell(holder, &persistent::held_elsewhere_error(block_id, false), &Some(mstore.clone()), &Some(panes.event_bus.clone()), Some(&*panes.broker));
        // And what was typed there while its turn finished.
        waiting.extend(return_typed::take_queued(holder));
        carry_from(holder);
        match leaving {
            Some(leaving) => leaving.hand_over(waiting, |words| give(holder, block_id, words)),
            None => give(holder, block_id, waiting),
        }
    }
    let others_wait_for = waiting_others::agents().contains(&uid).then_some(uid);
    Ok(Moved { from, start_here, others_wait_for, held_back })
}

const NOT_IN_TIME: &str = "The other pane did not let go in time. Try again in a few seconds.";

/// Another pane is starting agent `uid`, or preparing a turn of it (a container can take minutes): it has no process to stop yet,
/// and would have one after the move. With `wait` it is given [`START_WAIT`]; the pane keeps the agent if it takes longer.
async fn let_go_of_a_start(uid: &str, block_id: &str, wait: bool) -> Result<(), String> {
    let deadline = Instant::now() + if wait { START_WAIT } else { Duration::ZERO };
    while let Some(starting) = one_live_pane::starting_in(uid, block_id) {
        if Instant::now() >= deadline {
            tracing::info!(starting, block_id, "agent_admission.move_here: the other pane is still starting the agent");
            return Err(NOT_IN_TIME.to_string());
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    Ok(())
}

/// What is sent to agent `uid` goes to pane `block_id` from now on, and not to `from`, the pane it came from. A typed turn does
/// this too, but the next message can be another agent's.
async fn address_here(panes: &Panes, uid: &str, from: &str, block_id: &str) {
    let Some(url) = panes.local_web_url.clone() else { return };
    let (mstore, uid, from, block_id) = (panes.mstore.clone(), uid.to_string(), from.to_string(), block_id.to_string());
    let filed = tokio::task::spawn_blocking(move || {
        if !file_address(&mstore, &uid, &block_id, &url) {
            return;
        }
        crate::backend::reactive::registry::remove_for_block(&crate::backend::base::get_mux_data_dir(), &from, None);
        crate::backend::reactive::registry::remove_shared_for_block_from_env(&from, None);
    });
    if let Err(e) = filed.await {
        tracing::warn!("agent_admission.move_here: the agent's address was not moved: {e}");
    }
}

/// File pane `block_id` as the address of agent `uid`: in memory, in the files other instances read, and for the cloud.
fn file_address(mstore: &Store, uid: &str, block_id: &str, url: &str) -> bool {
    let Ok(Some(block)) = mstore.get::<Block>(block_id) else { return false };
    let slug = mstore.agent_def_get(uid).ok().flatten().map(|d| d.slug).filter(|s| !s.is_empty());
    super::agent_handlers::turn_steps::register_turn_agent(&block, block_id, url, slug.as_deref(), Some(uid));
    true
}

/// A second pane of agent `uid` asked to be its address, and pane `holder` has the agent: `holder` is, also when its own window
/// has not asked yet (it is in a tab that was not shown since the start).
pub(crate) async fn address_at(state: &AppState, uid: &str, holder: &str) {
    if state.reactive_handler.block_for_uid(uid).as_deref() == Some(holder) {
        return;
    }
    let (mstore, url, uid, holder) = (state.mstore.clone(), state.local_web_url.clone(), uid.to_string(), holder.to_string());
    let _ = tokio::task::spawn_blocking(move || file_address(&mstore, &uid, &holder, &url)).await;
}

/// Tell `holder` to stop its agent: a turn in flight may finish for [`MOVE_GRACE`], then its process is killed. Whether it is a
/// process that stays up between turns and has no lease, which the pane it goes to has to start.
async fn stop_holder(mstore: &Arc<Store>, holder: &str) -> bool {
    let Some(ctrl) = blockcontroller::get_controller(holder) else { return false };
    let until = Instant::now() + MOVE_GRACE;
    if let Some(p) = ctrl.as_any().downcast_ref::<persistent::PersistentSubprocessController>() {
        let stopping = p.release_to_other_instance(until);
        // A holder with no process to signal may already be exiting: the wait after this decides.
        tracing::info!(holder, stopping, "agent_admission.move_here: asked the holder pane to let go");
        return false;
    }
    while crate::backend::agent_state::in_turn(mstore, holder) && Instant::now() < until {
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    tracing::info!(holder, "agent_admission.move_here: stopping the holder pane's process");
    ctrl.shutdown(Instant::now() + blockcontroller::SHUTDOWN_GRACE).await;
    ctrl.controller_type() != blockcontroller::BLOCK_CONTROLLER_SUBPROCESS
}

/// Before pane `block_id` is shown or runs a turn: a process of its agent that is ending in another pane ends first. When it says its agent is open in another pane, and that one was closed with
/// the agent kept (parked, in no tab), the agent comes here without being asked for, unless it is in a turn, which is not cut off.
/// When a third pane has taken it since, it stays there, and this pane says so.
pub(crate) async fn take_from_a_closed_pane(panes: &Panes, block_id: &str) {
    let Ok(Some(block)) = panes.block(block_id).await else { return };
    one_live_pane::until_ended_elsewhere(&panes.mstore, block_id, &block.meta).await;
    let Some(holder) = one_live_pane::named_holder(&block.meta) else { return };
    if let Some(other) = one_live_pane::agent_of(&panes.mstore, block_id, &block.meta).and_then(|agent| one_live_pane::runs_in(&panes.mstore, &agent, block_id)).filter(|pane| *pane != holder) {
        one_live_pane::tell(block_id, &persistent::held_elsewhere_error(&other, false), &Some(panes.mstore.clone()), &Some(panes.event_bus.clone()), Some(&*panes.broker));
        return;
    }
    let parked = panes.block(&holder).await.ok().flatten().is_some_and(|b| obj::meta_get_bool(&b.meta, crate::persist_subscriber::parked::PARKED_META_KEY, false));
    if !parked || crate::backend::agent_state::in_turn(&panes.mstore, &holder) {
        return;
    }
    if let Err(e) = take(panes, block_id, Some(&holder)).await {
        tracing::warn!(block_id, holder, "the agent of a closed pane was not brought here: {e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::server::tests::test_state;

    #[tokio::test]
    async fn a_pane_with_no_agent_is_refused() {
        let state = test_state();
        let e = move_here(&state, "mh-no-such-block").await.unwrap_err();
        assert_eq!(e, "block not found");
    }
}
