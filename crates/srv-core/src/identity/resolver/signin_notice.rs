// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The line in an agent's pane when a launch could not read its account's saved sign-in, so that an agent
//! starting without it is not a surprise. It is the `agent:notice` line, taken down when a later launch of
//! that pane reads the sign-in.

use std::collections::HashSet;
use std::sync::{Arc, LazyLock, Mutex, MutexGuard};

use crate::backend::mps::Broker;
use crate::backend::prompt_events::NoticeView;

/// The ids of the lines put up and not yet taken down.
static UP: LazyLock<Mutex<HashSet<String>>> = LazyLock::new(Default::default);

fn up() -> MutexGuard<'static, HashSet<String>> {
    UP.lock().unwrap_or_else(|e| e.into_inner())
}

fn id_of(block_id: &str, account_id: &str) -> String {
    format!("signin-{block_id}-{account_id}")
}

fn publish(broker: Option<&Arc<Broker>>, id: String, block_id: &str, headline: String, status: &'static str) {
    let Some(broker) = broker else { return };
    let view = NoticeView {
        id,
        kind: "signin",
        block_id: block_id.to_string(),
        agent: String::new(),
        headline,
        body: String::new(),
        quote: String::new(),
        always_label: String::new(),
        deadline_ms: 0,
        opened_ms: agentmux_common::time::now_ms(),
        status,
        outcome: String::new(),
    };
    broker.publish_event::<crate::backend::mps_events::AgentNotice>(&view, vec![], 32);
}

/// The launch in `block_id` could not read the sign-in of `account_id`: `headline` says so in its pane.
pub(super) fn unreadable(broker: Option<&Arc<Broker>>, block_id: &str, account_id: &str, headline: String) {
    let id = id_of(block_id, account_id);
    up().insert(id.clone());
    publish(broker, id, block_id, headline, "line");
}

/// It could this time: takes the line down, if one is up.
pub(super) fn readable(broker: Option<&Arc<Broker>>, block_id: &str, account_id: &str) {
    let id = id_of(block_id, account_id);
    if up().remove(&id) {
        publish(broker, id, block_id, String::new(), "cleared");
    }
}

#[cfg(test)]
pub(super) fn is_up(block_id: &str, account_id: &str) -> bool {
    up().contains(&id_of(block_id, account_id))
}
