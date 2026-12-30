// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What the agent's pane says about a message that waits for its lead (`SPEC_SENSITIVE_CONFIRM_TO_LEADER_2026_12_20.md` section 3.4): while the
//! lead has it in hand, or has answered it, the pane says "waiting for your leader" and the person's card is not drawn for it; the card
//! comes only with a Raise (the lead's, or the timer's).
//!
//! srv announces, per pane, which messages the card leaves alone, which were passed to the person (their card is drawn for those, and
//! only those, even when they came before this window opened), and how many still wait. A window that has not heard of a message asks
//! and draws no card until srv names it.

use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use serde::Serialize;

use super::mps::Broker;
use super::reactive::types::FailedChecks;
use super::storage::jekt_waiting::WaitState;
use super::storage::store::Store;

/// The wire name of the event that carries a pane's view.
pub const EVENT_JEKT_WAITING: &str = "jekt:waiting";

/// How many events are kept for a window that opens while a message waits for its lead.
const REPLAY_EVENTS: usize = 64;

/// How long a message passed to the person keeps its card for a window that opened after it arrived.
pub const RAISED_FOR_SECS: i64 = 24 * 3600;

/// How long a message srv is delivering is counted among those the lead has, before its record is made. A delivery is over in seconds;
/// this only keeps a message that was never settled from hiding its card for good.
const EXPECTED_FOR_SECS: i64 = 60;

/// What one pane says about the messages in the hands of its agent's lead.
#[derive(Clone, Debug, Serialize, serde::Deserialize, PartialEq, Eq, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct JektWaitView {
    pub block_id: String,
    // The messages the person's card leaves alone: waiting for the lead, or answered by it. Newest first.
    pub led: Vec<String>,
    // How many of them still wait for the lead.
    pub waiting: u32,
    // The lead of the newest one that waits, by name; empty when none waits.
    pub lead: String,
    // The messages passed to the person in the last day (the lead's Raise, or the timer's): their card is drawn for these, whenever they arrived.
    pub raised: Vec<String>,
    // The messages among those passed to the person for which a second, different message came under the same id: where the first stood
    // when it came, so the person's card can say so.
    pub collided: Vec<JektWaitCollision>,
    // The messages among those passed to the person of which a check failed, or of which it is not known. One that is in `raised` and not
    // here failed none.
    pub failed: Vec<JektWaitFailed>,
}

/// The checks of a message passed to the person that failed. Two messages under one id count together.
#[derive(Clone, Debug, Serialize, serde::Deserialize, PartialEq, Eq, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct JektWaitFailed {
    pub msg_id: String,
    // `host`, `review`, `lan`, `channel`, `wan` (`FailedChecks::words`). Empty: AgentMux did not keep whether one failed.
    pub checks: Vec<String>,
}

/// A message passed to the person because two different ones came under its id.
#[derive(Clone, Debug, Serialize, serde::Deserialize, PartialEq, Eq, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct JektWaitCollision {
    pub msg_id: String,
    // Where the first message stood when the second came: `waiting` (its lead had not answered), `confirmed`, `dismissed` or `raised`.
    pub first: String,
    // When the second one came, in seconds.
    #[ts(type = "number")]
    pub at: i64,
}

/// The view of the pane `block_id` as the record stands. Fails open: a record that cannot be read leaves nothing to the lead.
pub fn view(store: &Store, block_id: &str) -> JektWaitView {
    view_at(store, block_id, agentmux_common::time::now_secs() as i64)
}

/// [`view`] as it stood at `now`.
pub fn view_at(store: &Store, block_id: &str, now: i64) -> JektWaitView {
    let unrecorded = unrecorded_in(block_id, now);
    let rows = store.jekt_waiting_in_block(block_id).unwrap_or_default();
    let waiting: Vec<_> = rows.iter().filter(|r| r.state == WaitState::Waiting && !unrecorded.contains(&r.msg_id)).collect();
    let lead = waiting
        .first()
        .map(|r| store.agent_def_get(&r.lead).ok().flatten().map(|d| d.name).filter(|n| !n.is_empty()).unwrap_or_else(|| r.lead.clone()))
        .unwrap_or_default();
    let mut raised = Vec::new();
    let mut failed = Vec::new();
    for row in store.jekt_waiting_raised_in_block(block_id, now - RAISED_FOR_SECS).unwrap_or_default() {
        if row.failed != Some(FailedChecks::default()) {
            let checks = row.failed.map(FailedChecks::words).unwrap_or_default();
            failed.push(JektWaitFailed { msg_id: row.msg_id.clone(), checks: checks.into_iter().map(String::from).collect() });
        }
        raised.push(row.msg_id);
    }
    // No record of these says how their checks ended.
    for id in unrecorded.iter() {
        if !raised.contains(id) {
            failed.push(JektWaitFailed { msg_id: id.clone(), checks: Vec::new() });
            raised.push(id.clone());
        }
    }
    let collided = store
        .jekt_waiting_collisions_in_block(block_id, now - RAISED_FOR_SECS)
        .unwrap_or_default()
        .into_iter()
        .map(|(msg_id, first, at)| JektWaitCollision { msg_id, first, at })
        .collect();
    let mut led = expected_in(block_id, now);
    led.extend(rows.iter().map(|r| r.msg_id.clone()).filter(|id| !led.contains(id)).collect::<Vec<_>>());
    led.retain(|id| !unrecorded.contains(id));
    JektWaitView { block_id: block_id.to_string(), led, waiting: waiting.len() as u32, lead, raised, collided, failed }
}

/// The messages being delivered to the pane `block_id` that srv will record as waiting for its lead, newest first.
fn expected_in(block_id: &str, now: i64) -> Vec<String> {
    let list = EXPECTED.lock().unwrap_or_else(PoisonError::into_inner);
    list.iter().rev().filter(|(b, _, at)| b == block_id && now - at < EXPECTED_FOR_SECS).map(|(_, m, _)| m.clone()).collect()
}

/// (pane, message id, when it was expected), oldest first.
static EXPECTED: Mutex<Vec<(String, String, i64)>> = Mutex::new(Vec::new());

/// (pane, message id, when) of the messages passed to the person that the record does not name, oldest first.
static UNRECORDED: Mutex<Vec<(String, String, i64)>> = Mutex::new(Vec::new());

/// The most of them kept: the oldest goes first.
const UNRECORDED_MAX: usize = 200;

/// The message `msg_id` of the pane `block_id` is passed to the person although srv could not record it (the store would not take it, or
/// the pane names no agent to record it for). A pane draws the person's card only for a message srv names, so it is named from memory,
/// for as long as a recorded one would be, or until srv stops.
pub fn name_unrecorded(store: &Store, block_id: &str, msg_id: &str) {
    let now = agentmux_common::time::now_secs() as i64;
    {
        let mut list = UNRECORDED.lock().unwrap_or_else(PoisonError::into_inner);
        list.retain(|(b, m, at)| now - at < RAISED_FOR_SECS && !(b == block_id && m == msg_id));
        if list.len() >= UNRECORDED_MAX {
            list.remove(0);
        }
        list.push((block_id.to_string(), msg_id.to_string(), now));
    }
    announce(store, block_id);
}

/// The messages of the pane `block_id` named from memory as they stand at `now`, newest first.
fn unrecorded_in(block_id: &str, now: i64) -> Vec<String> {
    let list = UNRECORDED.lock().unwrap_or_else(PoisonError::into_inner);
    list.iter().rev().filter(|(b, _, at)| b == block_id && now - at < RAISED_FOR_SECS).map(|(_, m, _)| m.clone()).collect()
}

/// A message srv is about to deliver to a pane, and will record as waiting for the agent's lead once it is there. While this is held the
/// pane's view counts the message among those the lead has, so a card is not drawn for it in the gap between the message becoming visible
/// and its record: the view is announced when this is made, before the delivery, and again when it is dropped. Dropped, it is
/// forgotten wherever the delivery ended (the record made, a failed delivery, a panic).
pub struct Expected {
    block_id: String,
    msg_id: String,
}

impl Expected {
    /// Count the message `msg_id` of the pane `block_id` among those its lead has, and tell the windows.
    pub fn new(store: &Store, block_id: &str, msg_id: &str) -> Expected {
        let at = agentmux_common::time::now_secs() as i64;
        EXPECTED.lock().unwrap_or_else(PoisonError::into_inner).push((block_id.to_string(), msg_id.to_string(), at));
        announce(store, block_id);
        Expected { block_id: block_id.to_string(), msg_id: msg_id.to_string() }
    }
}

impl Drop for Expected {
    fn drop(&mut self) {
        {
            let mut list = EXPECTED.lock().unwrap_or_else(PoisonError::into_inner);
            if let Some(at) = list.iter().position(|(b, m, _)| *b == self.block_id && *m == self.msg_id) {
                list.remove(at);
            }
            // Entries nobody dropped in time are not kept.
            let now = agentmux_common::time::now_secs() as i64;
            list.retain(|(_, _, at)| now - at < 10 * EXPECTED_FOR_SECS);
        }
        if let Some(store) = super::leader_waiting::store() {
            announce(&store, &self.block_id);
        }
    }
}

/// Tell the windows how every pane with something open stands: once at start, for a window that opens after srv restarted and has
/// heard nothing.
pub fn announce_open(store: &Store) {
    let since = agentmux_common::time::now_secs() as i64 - RAISED_FOR_SECS;
    for block_id in store.jekt_waiting_open_blocks(since).unwrap_or_default() {
        announce(store, &block_id);
    }
}

/// How the panes stand, for a window that opens when it has heard nothing: the pane `block_id`, or every pane with something open when it
/// is empty.
pub fn snapshot(store: &Store, block_id: &str) -> Vec<JektWaitView> {
    if !block_id.is_empty() {
        return vec![view(store, block_id)];
    }
    let since = agentmux_common::time::now_secs() as i64 - RAISED_FOR_SECS;
    let mut blocks = store.jekt_waiting_open_blocks(since).unwrap_or_default();
    for (block, _, _) in UNRECORDED.lock().unwrap_or_else(PoisonError::into_inner).iter() {
        if !blocks.contains(block) {
            blocks.push(block.clone());
        }
    }
    blocks.iter().map(|b| view(store, b)).collect()
}

/// The person put away the cards of these messages of the pane `block_id`: srv stops naming them as passed to the person, in every window,
/// and in a window that opens later. Only a message that was passed to them, in that pane.
pub fn seen(store: &Store, block_id: &str, msg_ids: &[String]) {
    let now = agentmux_common::time::now_secs() as i64;
    let forgotten = {
        let mut list = UNRECORDED.lock().unwrap_or_else(PoisonError::into_inner);
        let before = list.len();
        list.retain(|(b, m, _)| !(b == block_id && msg_ids.contains(m)));
        before != list.len()
    };
    if store.jekt_waiting_seen(block_id, msg_ids, now).unwrap_or(0) > 0 || forgotten {
        announce(store, block_id);
    }
}

static BROKER: OnceLock<Arc<Broker>> = OnceLock::new();

/// Announce views on `broker` from now on.
pub fn attach(broker: Arc<Broker>) {
    let _ = BROKER.set(broker);
}

/// Tell the windows how the pane `block_id` stands now. Nothing before [`attach`], or for a message with no pane.
pub fn announce(store: &Store, block_id: &str) {
    let Some(broker) = BROKER.get().filter(|_| !block_id.is_empty()) else { return };
    broker.publish_event::<super::mps_events::JektWaiting>(&view(store, block_id), vec![], REPLAY_EVENTS);
}

#[cfg(test)]
#[path = "jekt_wait_panel_tests.rs"]
mod tests;
