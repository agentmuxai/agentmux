// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Asking the LAN peers which of them runs an agent (`LanDiscoveryController::find_agent`).
//!
//! A peer that does not answer in time, or answers with an error, has said nothing about the agent. Reading that as "not on
//! the LAN" and remembering it for a minute sent every message for the agent through the cloud relay for that minute,
//! where it arrives as a relay message with no LAN proof, and its attachments are not opened. So a fan-out that left a peer
//! unheard by a fast failure (a refusal, a server error, a reset connection) is asked once more at once, and a miss it ends
//! with is remembered only briefly. A peer that does not answer in time is not asked again at once (that would double the
//! wait), and one that stays unheard is asked less and less often. Only a fan-out in which every peer said "no such agent"
//! is remembered for the full time.

use super::*;

/// How long a miss is remembered when a peer did not answer: the next message asks the peers again. Each miss in a row doubles
/// it, up to the full time.
pub(super) const UNHEARD_MISS_SECS: u64 = 3;

/// What one fan-out learned.
#[derive(Debug, PartialEq)]
pub(super) enum Asked {
    /// A peer runs the agent: its address and LAN key.
    Found(String, String),
    /// Every peer reached said it does not.
    NotHere,
    /// At least one peer gave no answer, or an error, and none had the agent; `timed_out` when one of them did not answer in time.
    Unheard { timed_out: bool },
}

impl LanDiscoveryController {
    /// The peer that runs `agent_id`, asked afresh (the cache was checked by the caller), and what was learned remembered.
    pub(super) async fn find_agent_on_peers(&self, agent_id: &str, http: &reqwest::Client) -> Option<(String, String)> {
        let peers = self.peers_to_ask();
        let mut asked = ask_peers(&peers, agent_id, http).await;
        if asked == (Asked::Unheard { timed_out: false }) {
            asked = ask_peers(&peers, agent_id, http).await;
        }
        let streak_before = self.agent_cache.read().ok().and_then(|c| c.get(agent_id).map(|e| e.unheard_streak)).unwrap_or(0);
        let (found, remember_secs, unheard_streak) = match asked {
            Asked::Found(url, key) => (Some((url, key)), LAN_AGENT_CACHE_TTL_SECS, 0),
            Asked::NotHere => (None, LAN_AGENT_CACHE_TTL_SECS, 0),
            Asked::Unheard { .. } => {
                tracing::debug!(agent_id, "LAN lookup: a peer gave no answer, so the agent is not taken to be elsewhere");
                let secs = (UNHEARD_MISS_SECS << streak_before.min(5)).min(LAN_AGENT_CACHE_TTL_SECS);
                (None, secs, streak_before + 1)
            }
        };
        if let Ok(mut cache) = self.agent_cache.write() {
            cache.insert(
                agent_id.to_string(),
                LanCacheEntry {
                    peer_url: found.as_ref().map(|(url, _)| url.clone()),
                    auth_key: found.as_ref().map(|(_, key)| key.clone()).unwrap_or_default(),
                    expires: std::time::Instant::now() + std::time::Duration::from_secs(remember_secs),
                    unheard_streak,
                },
            );
        }
        found
    }
}

/// `GET /agentmux/reactive/agent?id=…` against every eligible peer at once: the first 2xx wins (dropping the stream cancels
/// the rest), a 404 is a peer saying no, and anything else is a peer not heard.
async fn ask_peers(peers: &[LanInstance], agent_id: &str, http: &reqwest::Client) -> Asked {
    use futures_util::StreamExt as _;
    let mut unheard = false;
    let mut timed_out = false;
    let peers = &super::super::envelope_send::permitted(peers, super::super::gate::Surface::Lookup).await;
    let mut inflight = query_peers_concurrently(peers, agent_id, http);
    while let Some((peer_url, auth_key, result)) = inflight.next().await {
        match result {
            Ok(resp) if resp.status().is_success() => {
                tracing::debug!(agent_id, peer_url = %peer_url, "LAN agent found on peer");
                return Asked::Found(peer_url, auth_key);
            }
            Ok(resp) if resp.status() == reqwest::StatusCode::NOT_FOUND => {}
            Err(e) if e.is_timeout() => {
                unheard = true;
                timed_out = true;
            }
            _ => unheard = true,
        }
    }
    if unheard { Asked::Unheard { timed_out } } else { Asked::NotHere }
}
