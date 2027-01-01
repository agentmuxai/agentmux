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
//!
//! One machine can run two copies of AgentMux (an installed one and a portable one), and both may answer for the same agent
//! name: one of them may refuse the sender (it has not paired with it) while the other takes the message. So a fan-out keeps
//! every peer that said yes within a moment of the first, in the order they answered, and the sender tries each in turn
//! (`LanDiscoveryController::find_agent_all`) rather than giving up on the whole LAN at the first refusal.

use super::*;

/// How long a miss is remembered when a peer did not answer: the next message asks the peers again. Each miss in a row doubles
/// it, up to the full time.
pub(super) const UNHEARD_MISS_SECS: u64 = 3;

/// What one fan-out learned.
#[derive(Debug, PartialEq)]
pub(super) enum Asked {
    /// Every peer that runs the agent, in the order they answered: each one's address and LAN key.
    Found(Vec<(String, String)>),
    /// Every peer reached said it does not.
    NotHere,
    /// At least one peer gave no answer, or an error, and none had the agent; `timed_out` when one of them did not answer in time.
    Unheard { timed_out: bool },
}

impl LanDiscoveryController {
    /// Every peer that runs `agent_id` (address and LAN key), the first to answer first: from the cache while it holds, else asked.
    /// More than one when a machine runs two copies of AgentMux that both know the agent: the caller tries each, since one may
    /// refuse a sender the other takes.
    pub async fn find_agent_all(&self, agent_id: &str, http: &reqwest::Client) -> Vec<(String, String)> {
        // Fast path: valid cache hit (positive or negative)
        if let Ok(cache) = self.agent_cache.read() {
            if let Some(e) = cache.get(agent_id) {
                if e.expires > std::time::Instant::now() {
                    return e.peer_url.iter().map(|url| (url.clone(), e.auth_key.clone())).chain(e.also.iter().cloned()).collect();
                }
            }
        }
        self.find_agent_on_peers(agent_id, http).await
    }

    /// The address and LAN key of every peer that announces itself as install `install_id` (one install can be announced at more than one
    /// address), none when no peer does or the install is empty. A peer with no address or key is left out. An announced id is an
    /// identifier, never proof: this only says where to send what a request that already proved the install is owed.
    pub fn peers_of_install(&self, install_id: &str) -> Vec<(String, String)> {
        if install_id.is_empty() {
            return Vec::new();
        }
        self.peers_to_ask().into_iter().filter(|p| p.install_id == install_id && !p.address.is_empty() && !p.auth_key.is_empty()).map(|p| (peer_base_url(&p.address, p.port), p.auth_key)).collect()
    }

    /// Whether the peers on `hostname` give no response at all about `agent_id` now: it can't be reached, whatever its last poll
    /// said. `false` when one of them answers, yes, no or an error, and when there is none of that name to ask.
    pub async fn host_gives_no_answer(&self, hostname: &str, agent_id: &str, http: &reqwest::Client) -> bool {
        use futures_util::StreamExt as _;
        let on_host: Vec<LanInstance> = self.peers_to_ask().into_iter().filter(|p| p.hostname.eq_ignore_ascii_case(hostname)).collect();
        let on_host = super::super::envelope_send::permitted(&on_host, super::super::gate::Surface::Lookup).await;
        let mut inflight = query_peers_concurrently(&on_host, agent_id, http);
        let mut asked = false;
        while let Some((_, _, result)) = inflight.next().await {
            if result.is_ok() {
                return false;
            }
            asked = true;
        }
        asked
    }

    /// The peers that run `agent_id`, asked afresh (the cache was checked by the caller), and what was learned remembered.
    pub(super) async fn find_agent_on_peers(&self, agent_id: &str, http: &reqwest::Client) -> Vec<(String, String)> {
        let peers = self.peers_to_ask();
        let mut asked = ask_peers(&peers, agent_id, http).await;
        if asked == (Asked::Unheard { timed_out: false }) {
            asked = ask_peers(&peers, agent_id, http).await;
        }
        // The host that last listed this agent may have stopped announcing
        // while still running: its entry went stale and dropped out of `peers`.
        // Probe its last-known address once; a reply refreshes the entry, and
        // the peers are asked again with it back among them.
        if !matches!(asked, Asked::Found(_)) && self.probe_last_known_for_agent(agent_id).await {
            asked = ask_peers(&self.peers_to_ask(), agent_id, http).await;
        }
        let streak_before = self.agent_cache.read().ok().and_then(|c| c.get(agent_id).map(|e| e.unheard_streak)).unwrap_or(0);
        let (found, remember_secs, unheard_streak) = match asked {
            Asked::Found(all) => (all, LAN_AGENT_CACHE_TTL_SECS, 0),
            Asked::NotHere => (Vec::new(), LAN_AGENT_CACHE_TTL_SECS, 0),
            Asked::Unheard { .. } => {
                tracing::debug!(agent_id, "LAN lookup: a peer gave no answer, so the agent is not taken to be elsewhere");
                let secs = (UNHEARD_MISS_SECS << streak_before.min(5)).min(LAN_AGENT_CACHE_TTL_SECS);
                (Vec::new(), secs, streak_before + 1)
            }
        };
        if let Ok(mut cache) = self.agent_cache.write() {
            cache.insert(
                agent_id.to_string(),
                LanCacheEntry {
                    peer_url: found.first().map(|(url, _)| url.clone()),
                    auth_key: found.first().map(|(_, key)| key.clone()).unwrap_or_default(),
                    also: found.iter().skip(1).cloned().collect(),
                    expires: std::time::Instant::now() + std::time::Duration::from_secs(remember_secs),
                    unheard_streak,
                },
            );
        }
        found
    }
}

/// How long after the first peer that has the agent the others are still waited for: a second copy on the same machine answers
/// within a few milliseconds of the first, and a peer that is slow or down must not delay the message.
pub(super) const ALSO_FOUND_GRACE: std::time::Duration = std::time::Duration::from_millis(300);

/// `GET /agentmux/reactive/agent?id=…` against every eligible peer at once: a 2xx is a peer that has the agent (the first to
/// answer and any that answer within [`ALSO_FOUND_GRACE`] of it; dropping the stream cancels the rest), a 404 is a peer saying
/// no, and anything else is a peer not heard.
async fn ask_peers(peers: &[LanInstance], agent_id: &str, http: &reqwest::Client) -> Asked {
    use futures_util::StreamExt as _;
    let mut unheard = false;
    let mut timed_out = false;
    let peers = &super::super::envelope_send::permitted(peers, super::super::gate::Surface::Lookup).await;
    let mut inflight = query_peers_concurrently(peers, agent_id, http);
    let mut found: Vec<(String, String)> = Vec::new();
    // Peers that have the agent defined but not running: tried only after the ones that run it.
    let mut stopped: Vec<(String, String)> = Vec::new();
    let mut grace_ends: Option<tokio::time::Instant> = None;
    loop {
        let next = match grace_ends {
            Some(end) => match tokio::time::timeout_at(end, inflight.next()).await {
                Ok(next) => next,
                Err(_) => break,
            },
            None => inflight.next().await,
        };
        let Some((peer_url, auth_key, result)) = next else { break };
        match result {
            Ok(resp) if resp.status().is_success() => {
                tracing::debug!(agent_id, peer_url = %peer_url, "LAN agent found on peer");
                grace_ends.get_or_insert_with(|| tokio::time::Instant::now() + ALSO_FOUND_GRACE);
                let only_defined = resp.json::<serde_json::Value>().await.ok().and_then(|body| body.get("stopped").and_then(|v| v.as_bool())) == Some(true);
                let into = if only_defined { &mut stopped } else { &mut found };
                into.push((peer_url, auth_key));
            }
            Ok(resp) if resp.status() == reqwest::StatusCode::NOT_FOUND => {}
            Err(e) if e.is_timeout() => {
                unheard = true;
                timed_out = true;
            }
            _ => unheard = true,
        }
    }
    found.append(&mut stopped);
    if !found.is_empty() {
        Asked::Found(found)
    } else if unheard {
        Asked::Unheard { timed_out }
    } else {
        Asked::NotHere
    }
}
