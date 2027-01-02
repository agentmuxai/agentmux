// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What another person sent that waits for an agent here, dropped when that person is removed.

use std::sync::Arc;

use super::{app_server_controller, msp, persistent, subprocess, waiting_others, Controller, CONTROLLER_REGISTRY};

/// Drop what another person under one of `person_ids` sent that no agent here has been given yet, from each controller
/// that keeps the sender with what waits, and from what goes with an agent to another pane. ACP does not keep such a message
/// waiting for a turn or a session. srv calls it through `server::leaving_pane::drop_queued_from`, which has more of them.
pub fn drop_queued_from(person_ids: &[String]) -> usize {
    let controllers: Vec<Arc<dyn Controller>> = CONTROLLER_REGISTRY.read().unwrap().values().cloned().collect();
    let dropped: usize = controllers
        .iter()
        .map(|c| {
            let any = c.as_any();
            if let Some(c) = any.downcast_ref::<persistent::PersistentSubprocessController>() {
                c.drop_queued_from(person_ids)
            } else if let Some(c) = any.downcast_ref::<subprocess::SubprocessController>() {
                c.drop_queued_from(person_ids)
            } else if let Some(c) = any.downcast_ref::<app_server_controller::AppServerController>() {
                c.drop_queued_from(person_ids)
            } else if let Some(c) = any.downcast_ref::<msp::MspController>() {
                c.drop_queued_from(person_ids)
            } else {
                0
            }
        })
        .sum::<usize>()
        + waiting_others::drop_from(person_ids);
    if dropped > 0 {
        tracing::info!(dropped, "messages of a removed person were not delivered");
    }
    dropped
}
