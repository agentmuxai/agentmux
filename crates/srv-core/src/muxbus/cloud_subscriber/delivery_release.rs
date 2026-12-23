// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Giving a claimed injection back to the relay. A release that gets no answer is kept and sent again at a later pull: the
//! relay counts the message as delivered until it takes one.

use super::*;

/// A release kept longer than this is let go.
const KEPT_FOR_MS: i64 = 24 * 60 * 60 * 1000;

/// What came of one release.
enum Sent {
    Taken,
    /// No answer, or one that says nothing about the message: worth sending again.
    Again,
    /// The relay will not take it.
    Refused,
}

async fn send(base: &str, http: &reqwest::Client, agent_token: &str, agent_id: &str, injection_id: &str, delivered_at: &str) -> Sent {
    let sent = http
        .post(format!("{}/reactive/release", base))
        .header("Authorization", format!("Bearer {}", agent_token))
        .header("X-Agent-ID", agent_id)
        .json(&serde_json::json!({ "injection_id": injection_id, "delivered_at": delivered_at }))
        .send()
        .await;
    match sent {
        Ok(r) if r.status().is_success() => Sent::Taken,
        Ok(r) => {
            let status = r.status();
            tracing::warn!(injection_id = %injection_id, agent_id = %agent_id, status = %status, "cloud_subscriber: release request non-2xx");
            if status.is_server_error() || matches!(status.as_u16(), 401 | 403 | 408 | 429) {
                Sent::Again
            } else {
                Sent::Refused
            }
        }
        Err(e) => {
            tracing::warn!(injection_id = %injection_id, agent_id = %agent_id, error = %e, "cloud_subscriber: release request failed");
            Sent::Again
        }
    }
}

/// Give a claimed injection back to pending, so it's delivered on a later pull. One the relay did not answer is kept.
pub(super) async fn release(base: &str, http: &reqwest::Client, agent_token: &str, agent_id: &str, injection_id: &str, delivered_at: &str, mstore: &Store) {
    match send(base, http, agent_token, agent_id, injection_id, delivered_at).await {
        Sent::Taken => {}
        Sent::Again => {
            if let Err(e) = mstore.relay_release_keep(agent_id, injection_id, delivered_at, agentmux_common::time::now_ms()) {
                tracing::warn!(injection_id = %injection_id, agent_id = %agent_id, error = %e, "cloud_subscriber: release not kept — injection stranded as delivered, message lost");
            }
        }
        Sent::Refused => {
            tracing::warn!(injection_id = %injection_id, agent_id = %agent_id, "cloud_subscriber: release refused — injection stranded as delivered, message lost");
        }
    }
}

/// Send again the releases kept for `agent_id`. Stops at the first that gets no answer: the rest wait for a later pull.
pub(super) async fn send_kept(base: &str, http: &reqwest::Client, agent_token: &str, agent_id: &str, mstore: &Store) {
    let kept = mstore.relay_releases_for(agent_id).unwrap_or_default();
    for one in kept {
        let expired = agentmux_common::time::now_ms().saturating_sub(one.kept_at_ms) > KEPT_FOR_MS;
        if !expired && matches!(send(base, http, agent_token, agent_id, &one.injection_id, &one.delivered_at).await, Sent::Again) {
            return;
        }
        if let Err(e) = mstore.relay_release_drop(&one.injection_id) {
            tracing::warn!(injection_id = %one.injection_id, error = %e, "cloud_subscriber: a kept release could not be forgotten");
            return;
        }
    }
}
