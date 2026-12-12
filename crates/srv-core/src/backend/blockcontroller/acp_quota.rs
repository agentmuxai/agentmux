// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A harness whose provider refuses a turn for lack of balance or quota: its pane gets the same stored failure a
//! Claude Code pane does, so the agent shows as limited, not idle, and routine messages are held for it. The next
//! turn the harness answers clears it. The same goes for a harness that has no sign-in to run on (Hermes with no model
//! provider): its turn error is stored as an `Auth` failure, so the pane shows as signed out and offers the login. The
//! failure comes from a turn the person sent, so the login's own retry (`retryAfterLogin`) sends it again, and the answer
//! clears it.

use serde_json::Value;

use super::*;
use crate::agents::failure::{classify, AgentFailure, FailureClass};

/// The failure a harness's turn error (the JSON-RPC `error` object) amounts to, when it says the balance or quota
/// is used up, or that the agent is not signed in. Any other error is `None`.
fn quota_failure(error: &Value) -> Option<AgentFailure> {
    let status = ["/data/http_status", "/data/status"].iter().find_map(|p| error.pointer(p).and_then(Value::as_u64));
    let mut said = error.to_string();
    if status == Some(402) {
        // The status alone says it, whatever words came with it.
        said = format!("API error (status 402 Payment Required)\n{said}");
    }
    let failure = classify(None, None, &said, None);
    // A harness with no sign-in to run on (Hermes: "No LLM provider configured") is stored too, so its pane shows the login.
    matches!(failure.code, FailureClass::UsageLimit | FailureClass::Auth).then_some(failure)
}

impl AcpStdoutReader {
    /// Keep the pane's stored failure in step with a turn's end.
    pub(super) fn note_provider_limit(&self, json: &Value, state: &LineState) {
        let block_id = &self.block_id_stdout;
        if state.turn_ended_by_error {
            if let Some(failure) = json.get("error").and_then(quota_failure) {
                crate::backend::blockcontroller::persistent::surface_failure(
                    block_id,
                    &failure,
                    self.broker_clone.as_deref(),
                    &self.mstore_clone,
                    &self.event_bus_clone,
                );
            }
            return;
        }
        // A cancelled or failed turn says nothing about the balance.
        let stop = json.pointer("/result/stopReason").and_then(Value::as_str);
        if state.turn_over && stop.is_some_and(|s| s != "cancelled" && s != "error") {
            crate::backend::blockcontroller::core::persist_last_failure(block_id, None, &self.mstore_clone, &self.event_bus_clone);
            if let Some(mstore) = &self.mstore_clone {
                crate::backend::route_credits::turn_succeeded(mstore, self.broker_clone.as_ref(), block_id);
            }
            crate::backend::limit_evidence::clean_turn(block_id, &self.mstore_clone, &self.event_bus_clone);
        }
    }
}

#[cfg(test)]
#[path = "acp_quota_tests.rs"]
mod tests;
