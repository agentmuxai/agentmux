// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What the agent's pane says about a message that waits for its lead (`SPEC_SENSITIVE_CONFIRM_TO_LEADER_2026_12_20.md` section 3.4): while the
//! lead has it in hand, or has answered it, the pane says "waiting for your leader" and the person's card is not drawn for it; the card
//! comes only with a Raise (the lead's, or the timer's).
//!
//! srv announces, per pane, which messages the card leaves alone, which were passed to the person (their card is drawn for those even when
//! they came before this window opened), and how many still wait. A window that has not heard of a message draws
//! the card as before, so the person is never left without it.

use std::sync::{Arc, OnceLock};

use serde::Serialize;

use super::mps::Broker;
use super::storage::jekt_waiting::WaitState;
use super::storage::store::Store;

/// The wire name of the event that carries a pane's view.
pub const EVENT_JEKT_WAITING: &str = "jekt:waiting";

/// How many events are kept for a window that opens while a message waits for its lead.
const REPLAY_EVENTS: usize = 64;

/// How long a message passed to the person keeps its card for a window that opened after it arrived.
pub const RAISED_FOR_SECS: i64 = 24 * 3600;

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
    let rows = store.jekt_waiting_in_block(block_id).unwrap_or_default();
    let waiting: Vec<_> = rows.iter().filter(|r| r.state == WaitState::Waiting).collect();
    let lead = waiting
        .first()
        .map(|r| store.agent_def_get(&r.lead).ok().flatten().map(|d| d.name).filter(|n| !n.is_empty()).unwrap_or_else(|| r.lead.clone()))
        .unwrap_or_default();
    let raised = store.jekt_waiting_raised_in_block(block_id, now - RAISED_FOR_SECS).unwrap_or_default().into_iter().map(|r| r.msg_id).collect();
    let collided = store
        .jekt_waiting_collisions_in_block(block_id, now - RAISED_FOR_SECS)
        .unwrap_or_default()
        .into_iter()
        .map(|(msg_id, first, at)| JektWaitCollision { msg_id, first, at })
        .collect();
    JektWaitView { block_id: block_id.to_string(), led: rows.iter().map(|r| r.msg_id.clone()).collect(), waiting: waiting.len() as u32, lead, raised, collided }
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
    store.jekt_waiting_open_blocks(since).unwrap_or_default().iter().map(|b| view(store, b)).collect()
}

/// The person put away the cards of these messages of the pane `block_id`: srv stops naming them as passed to the person, in every window,
/// and in a window that opens later. Only a message that was passed to them, in that pane.
pub fn seen(store: &Store, block_id: &str, msg_ids: &[String]) {
    let now = agentmux_common::time::now_secs() as i64;
    if store.jekt_waiting_seen(block_id, msg_ids, now).unwrap_or(0) > 0 {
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
