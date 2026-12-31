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
    /// No answer, or the relay cannot serve now: kept, and the others wait with it.
    Later,
    /// The relay did not accept the credential: kept, and the others are still sent.
    NotAllowed,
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
            match status.as_u16() {
                401 | 403 => Sent::NotAllowed,
                408 | 429 => Sent::Later,
                _ if status.is_server_error() => Sent::Later,
                _ => Sent::Refused,
            }
        }
        Err(e) => {
            tracing::warn!(injection_id = %injection_id, agent_id = %agent_id, error = %e, "cloud_subscriber: release request failed");
            Sent::Later
        }
    }
}

/// Give a claimed injection back to pending, so it's delivered on a later pull. One the relay did not answer is kept.
pub(super) async fn release(base: &str, http: &reqwest::Client, agent_token: &str, agent_id: &str, injection_id: &str, delivered_at: &str, shared_store: &Store) {
    match send(base, http, agent_token, agent_id, injection_id, delivered_at).await {
        Sent::Taken => {}
        Sent::Later | Sent::NotAllowed => {
            if let Err(e) = shared_store.relay_release_keep(agent_id, injection_id, delivered_at, agentmux_common::time::now_ms()) {
                tracing::warn!(injection_id = %injection_id, agent_id = %agent_id, error = %e, "cloud_subscriber: release not kept — injection stranded as delivered, message lost");
            }
        }
        Sent::Refused => {
            tracing::warn!(injection_id = %injection_id, agent_id = %agent_id, "cloud_subscriber: release refused — injection stranded as delivered, message lost");
        }
    }
}

/// Send again the releases kept for `agent_id`. Stops when the relay does not answer or cannot serve now: the rest wait for a
/// later pull. One it does not allow stays kept and holds up no other.
pub(super) async fn send_kept(base: &str, http: &reqwest::Client, agent_token: &str, agent_id: &str, shared_store: &Store) {
    let kept = shared_store.relay_releases_for(agent_id).unwrap_or_default();
    for one in kept {
        let expired = agentmux_common::time::now_ms().saturating_sub(one.kept_at_ms) > KEPT_FOR_MS;
        if !expired {
            match send(base, http, agent_token, agent_id, &one.injection_id, &one.delivered_at).await {
                Sent::Later => return,
                Sent::NotAllowed => continue,
                Sent::Taken | Sent::Refused => {}
            }
        }
        if let Err(e) = shared_store.relay_release_drop(&one.injection_id) {
            tracing::warn!(injection_id = %one.injection_id, error = %e, "cloud_subscriber: a kept release could not be forgotten");
            return;
        }
    }
}
