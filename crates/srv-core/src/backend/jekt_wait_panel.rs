// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What the agent's pane says about a message that waits for its lead (`SPEC_SENSITIVE_CONFIRM_TO_LEADER_2026_12_20.md` section 3.4): while the
//! lead has it in hand, or has answered it, the pane says "waiting for your leader" and the person's card is not drawn for it; the card
//! comes only with a Raise (the lead's, or the timer's).
//!
//! srv announces, per pane, which messages the card leaves alone and how many still wait. A window that has not heard of a message draws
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

/// What one pane says about the messages in the hands of its agent's lead.
#[derive(Clone, Debug, Serialize, PartialEq, Eq, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct JektWaitView {
    pub block_id: String,
    // The messages the person's card leaves alone: waiting for the lead, or answered by it. Newest first.
    pub led: Vec<String>,
    // How many of them still wait for the lead.
    pub waiting: u32,
    // The lead of the newest one that waits, by name; empty when none waits.
    pub lead: String,
}

/// The view of the pane `block_id` as the record stands. Fails open: a record that cannot be read leaves nothing to the lead.
pub fn view(store: &Store, block_id: &str) -> JektWaitView {
    let rows = store.jekt_waiting_in_block(block_id).unwrap_or_default();
    let waiting: Vec<_> = rows.iter().filter(|r| r.state == WaitState::Waiting).collect();
    let lead = waiting
        .first()
        .map(|r| store.agent_def_get(&r.lead).ok().flatten().map(|d| d.name).filter(|n| !n.is_empty()).unwrap_or_else(|| r.lead.clone()))
        .unwrap_or_default();
    JektWaitView { block_id: block_id.to_string(), led: rows.iter().map(|r| r.msg_id.clone()).collect(), waiting: waiting.len() as u32, lead }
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
