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
use crate::agents::failure::{classify, leads_with_route_refusal, AgentFailure, FailureClass, STARTER_QUOTA_TITLE};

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
    matches!(failure.code, FailureClass::UsageLimit | FailureClass::Auth | FailureClass::AccountRefused).then_some(failure)
}

/// Classify a JSON-RPC `error` that answered a `session/prompt`, so the pane shows the same failure row (with
/// Retry) that a failed Claude turn gets. Passed as an error result frame so unrecognized errors fall back to
/// "Agent reported an error" rather than "Agent failed" (the process did not exit).
fn prompt_error_failure(error: &Value) -> AgentFailure {
    let message = error.get("message").and_then(Value::as_str).unwrap_or("").trim();
    let data = error
        .get("data")
        .and_then(|d| {
            d.as_str()
                .or_else(|| d.get("details").and_then(Value::as_str))
                .or_else(|| d.get("message").and_then(Value::as_str))
        })
        .map(str::trim)
        .unwrap_or("");
    let said = match (message.is_empty(), data.is_empty() || message.contains(data)) {
        (false, true) => message.to_string(),
        (false, false) => format!("{message}: {data}"),
        (true, false) => data.to_string(),
        (true, true) => error.to_string(),
    };
    let frame = serde_json::json!({ "is_error": true, "result": said });
    classify(None, None, "", Some(&frame))
}

/// The most of a turn's reply kept, and the longest one that can be the gateway's refusal and nothing else.
const REPLY_KEPT: usize = 600;

/// The failure a whole turn's reply amounts to when it is the gateway turning the agent's request away (a token that is not the
/// agent's: Hermes sent a placeholder). A harness may show it as an ordinary reply, the turn ending as an answered one, and
/// the pane would read as idle and well. Only a short reply that opens with the refusal is taken for it: a long one, or one that
/// quotes the words further in, is the agent talking.
fn reply_failure(reply: &str) -> Option<AgentFailure> {
    let reply = reply.trim();
    if reply.len() > REPLY_KEPT || !leads_with_route_refusal(reply) {
        return None;
    }
    let failure = classify(None, None, reply, None);
    (failure.code == FailureClass::RouteRefused).then_some(failure)
}

impl AcpStdoutReader {
    /// The failure an Antigravity agent's whole reply amounts to when it is the harness's own warning that the plan's quota is
    /// used up ("⚠ Individual quota reached ..."): agy says it as a reply and ends the turn as answered, so the pane would read
    /// as idle and well, and clear any limit it had. Only a short reply that opens with the warning mark is taken for it.
    fn warned_limit(&self, reply: &str) -> Option<AgentFailure> {
        let reply = reply.trim();
        if !reply.starts_with('\u{26a0}') || reply.len() > REPLY_KEPT || self.pane_provider().as_deref() != Some("agy") {
            return None;
        }
        let failure = classify(None, None, reply, None);
        matches!(failure.code, FailureClass::UsageLimit | FailureClass::AccountRefused).then(|| self.named_for_account(failure))
    }

    /// A used-up quota of an Antigravity agent on a Google Workspace account is the free starter quota: it is stored under its own
    /// title, so the pane can say so and offer the business route. Any other failure, and any other account, is as it was.
    fn named_for_account(&self, mut failure: AgentFailure) -> AgentFailure {
        if failure.code != FailureClass::UsageLimit || self.pane_provider().as_deref() != Some("agy") {
            return failure;
        }
        let block = self.mstore_clone.as_ref().and_then(|s| s.get::<crate::backend::obj::Block>(&self.block_id_stdout).ok().flatten());
        let env = block.map(|b| crate::backend::blockcontroller::meta_string_map(&b.meta, crate::backend::blockcontroller::META_KEY_CMD_ENV)).unwrap_or_default();
        if crate::backend::agy_signin::signed_in_address(&env).is_some_and(|a| crate::backend::agy_signin::is_workspace_address(&a)) {
            failure.title = STARTER_QUOTA_TITLE.to_string();
        }
        failure
    }

    /// Add what the agent says to the turn's reply, while it is short.
    fn keep_reply(&self, json: &Value) {
        if json.pointer("/params/update/sessionUpdate").and_then(Value::as_str) != Some("agent_message_chunk") {
            return;
        }
        let Some(text) = json.pointer("/params/update/content/text").and_then(Value::as_str) else { return };
        let mut brakes = self.watch.lock().unwrap();
        if brakes.reply.len() <= REPLY_KEPT {
            brakes.reply.push_str(text);
        }
    }

    /// Whether the answer that ends the turn says it failed: an error, or a refusal said as an ordinary reply (a busy
    /// provider, a used-up quota, a gateway that turns the token down). Asked before the end is published, while the reply is
    /// still kept.
    pub(super) fn answer_failed(&self, json: &Value) -> bool {
        if json.get("error").is_some() || json.pointer("/result/stopReason").and_then(Value::as_str) == Some("error") {
            return true;
        }
        let reply = self.watch.lock().unwrap().reply.clone();
        let busy = self.pane_provider().as_deref() == Some("agy") && super::busy::busy_reply(&reply);
        busy || reply_failure(&reply).is_some() || self.warned_limit(&reply).is_some()
    }

    /// Keep the pane's stored failure in step with a turn's end.
    pub(super) fn note_provider_limit(&self, json: &Value, state: &mut LineState) {
        let block_id = &self.block_id_stdout;
        if !state.replaying {
            self.keep_reply(json);
        }
        let reply = if state.turn_over || state.turn_ended_by_error { std::mem::take(&mut self.watch.lock().unwrap().reply) } else { String::new() };
        if state.turn_ended_by_error {
            // A prompt srv cancelled (user Stop or loop guard) is not a failure to report or retry.
            if state.srv_cancelled {
                return;
            }
            // Only an error that answers a prompt: a refused handshake (`initialize`, `session/new`) is no turn to send again.
            if state.prompt_resolved && state.turn_over {
                match self.answer_busy_error(json) {
                    Some(busy::Busy::Retrying) => {
                        state.busy_retrying = true;
                        return;
                    }
                    Some(busy::Busy::Spent | busy::Busy::Superseded) => return,
                    None => {}
                }
            }
            if let Some(failure) = json.get("error").and_then(quota_failure).map(|f| self.named_for_account(f)) {
                crate::backend::blockcontroller::persistent::surface_failure(
                    block_id,
                    &failure,
                    self.broker_clone.as_deref(),
                    &self.mstore_clone,
                    &self.event_bus_clone,
                );
                return;
            }
            // Any other error answering a prompt still surfaces to the live pane (same failure row with Retry as
            // Claude), without overwriting `agent:last_failure` in block meta (which tracks account/quota limits).
            // Skip when a queued next prompt is already in flight, or when the failed prompt was `/compact`
            // (retrying a failed compaction would resend the already-completed last user message).
            if state.prompt_resolved && state.turn_over && !state.next_in_flight && !state.compaction_failed {
                if let (Some(broker), Some(error)) = (self.broker_clone.as_deref(), json.get("error")) {
                    let failure = prompt_error_failure(error);
                    broker.publish_event::<crate::backend::mps_events::AgentFailed>(
                        &failure,
                        vec![format!("block:{}", block_id)],
                        1,
                    );
                }
            }
            return;
        }
        // A cancelled or failed turn says nothing about the balance.
        let stop = json.pointer("/result/stopReason").and_then(Value::as_str);
        if state.turn_over && stop.is_some_and(|s| s != "cancelled" && s != "error") {
            // The provider said it is busy (Vertex's 429): the turn is sent again after a wait, not taken for done.
            if self.pane_provider().as_deref() == Some("agy") && super::busy::busy_reply(&reply) {
                match self.answer_busy_outcome(&reply, None) {
                    busy::Busy::Retrying => {
                        state.busy_retrying = true;
                        return;
                    }
                    busy::Busy::Spent => return,
                    busy::Busy::Superseded => {}
                }
            }
            // An answered turn whose whole answer is the gateway's refusal did not work: it shows as that, not as an agent at ease.
            if let Some(failure) = reply_failure(&reply).or_else(|| self.warned_limit(&reply)) {
                crate::backend::blockcontroller::persistent::surface_failure(
                    block_id,
                    &failure,
                    self.broker_clone.as_deref(),
                    &self.mstore_clone,
                    &self.event_bus_clone,
                );
                return;
            }
            crate::backend::blockcontroller::core::persist_last_failure(block_id, None, &self.mstore_clone, &self.event_bus_clone);
            self.watch.lock().unwrap().end_busy_turn();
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
