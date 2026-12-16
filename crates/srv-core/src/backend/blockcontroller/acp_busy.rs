// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A provider that says it is busy: a 429 (Vertex's "Resource exhausted. Please try again later", an API's "too many
//! requests"). That is not an answer and not the account's quota: the same call goes through a little later. An
//! Antigravity agent says it as a reply and ends the turn as an answered one (`stopReason: "end_turn"`, the reply starting
//! with the warning mark); another harness may refuse the prompt with a JSON-RPC error. Either way the turn used to end there,
//! as if it were done, and the person had to send it again.
//!
//! srv now waits (30 s, 60 s, then 120 s) and sends the same prompt again, the pane showing the wait as it shows a CLI's own
//! retry (`agent_api_retry`). After the third wait the turn is left as the provider's refusal and the pane shows it as
//! rate-limited. A message the person sent in the meantime is theirs: the turn is not repeated over it.

use std::time::Duration;

use serde_json::Value;

use super::*;
use crate::agents::failure::{classify, FailureClass};

/// How long srv waits before it sends the turn again, for the first, second and third busy answer.
const BACKOFF_SECS: [u64; 3] = [30, 60, 120];

/// The longest reply that can be the provider's busy warning and nothing else: a long one is the agent talking.
const BUSY_REPLY_MAX: usize = 400;

/// The wait before send number `attempt` (from 0), or `None` when the ladder is spent.
pub(super) fn backoff(attempt: usize) -> Option<Duration> {
    BACKOFF_SECS.get(attempt).map(|secs| Duration::from_secs(*secs))
}

/// Whether a whole reply is the harness's own warning that the provider is busy ("⚠ Resource exhausted. Please try again
/// later"): short, and opening with the warning mark, as the quota warning does (`acp_quota`).
pub(super) fn busy_reply(reply: &str) -> bool {
    let reply = reply.trim();
    reply.starts_with('\u{26a0}') && reply.len() <= BUSY_REPLY_MAX && classify(None, None, reply, None).code == FailureClass::RateLimited
}

/// Whether a turn's JSON-RPC `error` is the provider being busy: a 429, or words that say so.
pub(super) fn busy_error(error: &Value) -> bool {
    let status = ["/data/http_status", "/data/status"].iter().find_map(|p| error.pointer(p).and_then(Value::as_u64));
    status == Some(429) || classify(None, None, &error.to_string(), None).code == FailureClass::RateLimited
}

/// What became of a busy answer.
enum Busy {
    /// The same prompt is sent again after the wait.
    Retrying,
    /// All three waits were spent: the pane shows the refusal.
    Spent,
    /// The person has sent something since, or there is nothing to send again: the turn ends as it would have.
    Superseded,
}

impl AcpStdoutReader {
    /// The turn ended on a busy answer (`said`): send it again after a wait, or show it as rate-limited once the ladder is
    /// spent. `false` when the turn is the person's to continue (they sent something since), so it ends as it would have.
    pub(super) fn answer_busy(&self, said: &str) -> bool {
        match self.retry_busy_turn() {
            Busy::Retrying => true,
            Busy::Superseded => false,
            Busy::Spent => {
                let failure = classify(None, None, said.trim(), None);
                crate::backend::blockcontroller::persistent::surface_failure(
                    &self.block_id_stdout,
                    &failure,
                    self.broker_clone.as_deref(),
                    &self.mstore_clone,
                    &self.event_bus_clone,
                );
                true
            }
        }
    }

    fn retry_busy_turn(&self) -> Busy {
        let attempt = self.watch.lock().unwrap().busy_attempts;
        let Some(wait) = backoff(attempt) else {
            // The next turn gets the whole ladder again.
            self.watch.lock().unwrap().busy_attempts = 0;
            return Busy::Spent;
        };
        let prompt = {
            let inner = self.inner_clone.lock().unwrap();
            // Something queued is the person's newer message: it goes next, and this turn is not repeated over it.
            if inner.pending_prompt.is_some() || !self.outstanding_prompt_ids_clone.lock().unwrap().is_empty() {
                return Busy::Superseded;
            }
            match inner.last_prompt.clone() {
                Some(prompt) => prompt,
                None => return Busy::Superseded,
            }
        };
        self.watch.lock().unwrap().busy_attempts = attempt + 1;
        let max_retries = u32::try_from(BACKOFF_SECS.len()).unwrap_or(u32::MAX);
        let attempt_no = u32::try_from(attempt + 1).unwrap_or(u32::MAX);
        let wait_ms = u64::try_from(wait.as_millis()).unwrap_or(u64::MAX);
        crate::backend::agent_api_retry::show_srv_retry(self.broker_clone.as_deref(), &self.block_id_stdout, attempt_no, max_retries, wait_ms);
        tracing::info!(block_id = %self.block_id_stdout, attempt = attempt_no, wait_secs = wait.as_secs(), "[acp] the provider is busy; the turn is sent again after a wait");
        let block_id = self.block_id_stdout.clone();
        let broker = self.broker_clone.clone();
        let inner = self.inner_clone.clone();
        let rpc_id = self.rpc_id_clone.clone();
        let outstanding = self.outstanding_prompt_ids_clone.clone();
        let health = self.health_clone.clone();
        tokio::spawn(async move {
            tokio::time::sleep(wait).await;
            crate::backend::agent_api_retry::clear_srv_retry(broker.as_deref(), &block_id);
            let mut inner = inner.lock().unwrap();
            // Still the turn that was busy: no prompt in flight, nothing queued, and the last thing sent is the one waiting
            // (a newer message the person sent in the wait changed it), on a process that is still there.
            if inner.stdin_tx.is_none() || inner.pending_prompt.is_some() || inner.last_prompt.as_deref() != Some(prompt.as_str()) {
                return;
            }
            if !outstanding.lock().unwrap().is_empty() {
                return;
            }
            let Some(sid) = inner.session_id.clone() else { return };
            inner.pending_prompt = Some(prompt);
            flush_held_prompt(&block_id, &rpc_id, &outstanding, &health, broker.as_ref(), &mut inner, &sid);
        });
        Busy::Retrying
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn waits_thirty_sixty_then_a_hundred_and_twenty_seconds() {
        assert_eq!(backoff(0), Some(Duration::from_secs(30)));
        assert_eq!(backoff(1), Some(Duration::from_secs(60)));
        assert_eq!(backoff(2), Some(Duration::from_secs(120)));
        assert_eq!(backoff(3), None);
    }

    #[test]
    fn vertexs_429_reply_is_busy() {
        assert!(busy_reply("\u{26a0} Resource exhausted. Please try again later"));
        assert!(busy_reply("  \u{26a0} Resource exhausted. Please try again later\n"));
    }

    #[test]
    fn an_ordinary_or_long_reply_is_not_busy() {
        // Not the warning mark: the agent talking about a 429.
        assert!(!busy_reply("The provider answered Resource exhausted, so I will wait."));
        assert!(!busy_reply("\u{26a0} The file is read-only."));
        let long = format!("\u{26a0} Resource exhausted. {}", "x".repeat(BUSY_REPLY_MAX));
        assert!(!busy_reply(&long));
    }

    #[test]
    fn a_429_error_is_busy_and_another_error_is_not() {
        assert!(busy_error(&json!({ "code": -32603, "message": "request failed", "data": { "http_status": 429 } })));
        assert!(busy_error(&json!({ "code": -32603, "message": "Resource exhausted. Please try again later" })));
        assert!(!busy_error(&json!({ "code": -32603, "message": "invalid params" })));
    }
}
