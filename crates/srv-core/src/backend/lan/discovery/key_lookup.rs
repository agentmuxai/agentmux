// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Which key a name's agent signs with, among the peers that answer for it. Two machines can each have an agent of one name, so the
//! first answer is not taken for the right one: the install a request proved it came from is asked first, and of several answers the
//! pinned key is preferred, then an agent that is running.

use super::agent_lookup::ALSO_FOUND_GRACE;
use super::*;

/// What a lookup is after: the install the request proved, and the key this machine has pinned for the name. Either may be unknown.
pub(super) type Wanted = (Option<String>, Option<Vec<u8>>);

impl LanDiscoveryController {
    /// [`Self::find_agent_lan_pubkey_asking_again`] for a caller that knows whose key it wants: the install its request proved it
    /// came from (`from_install`) and the key pinned for the name (`pinned`).
    pub async fn find_agent_lan_pubkey_for(&self, agent_id: &str, from_install: Option<&str>, pinned: Option<&[u8]>, http: &reqwest::Client) -> LanPubkeyLookup {
        let wanted: Wanted = (from_install.filter(|i| !i.is_empty()).map(str::to_string), pinned.map(<[u8]>::to_vec));
        if wanted != (None, None) {
            if let Some(found) = self.pubkey_for_wanted(agent_id, &wanted, http).await {
                return found;
            }
        }
        self.find_agent_lan_pubkey_asking_again(agent_id, http).await
    }

    /// What the cache or the wanted peers give for `wanted`. `None` leaves the lookup to run as it does by name alone, with the cache
    /// as it was: a miss from one install says nothing of the others.
    async fn pubkey_for_wanted(&self, agent_id: &str, wanted: &Wanted, http: &reqwest::Client) -> Option<LanPubkeyLookup> {
        let (install, pinned) = wanted;
        let before = self.pubkey_cache.read().ok().and_then(|cache| cache.get(agent_id).cloned());
        if let Some(entry) = before.as_ref().filter(|e| e.expires > std::time::Instant::now()) {
            let key = entry.public_key.as_ref()?;
            if pinned.as_ref() == Some(key) || entry.wanted == *wanted {
                return Some(LanPubkeyLookup::Found(key.clone()));
            }
        }
        if !self.pubkey_lookup_allowed() {
            return None;
        }
        let peers = self.peers_to_ask();
        let there: Vec<LanInstance> = peers.iter().filter(|p| install.as_deref() == Some(p.install_id.as_str())).cloned().collect();
        let mut found = None;
        if !there.is_empty() {
            found = shows_something(self.pubkey_from_peers_preferring(&there, agent_id, pinned.as_deref(), http).await);
        }
        if found.is_none() && pinned.is_some() {
            found = shows_something(self.pubkey_from_peers_preferring(&peers, agent_id, pinned.as_deref(), http).await);
        }
        if let Ok(mut cache) = self.pubkey_cache.write() {
            let kept = match (&found, cache.get_mut(agent_id)) {
                (Some(LanPubkeyLookup::Found(_)), Some(entry)) => {
                    entry.wanted = wanted.clone();
                    true
                }
                _ => false,
            };
            if !kept {
                match before {
                    Some(entry) => {
                        cache.insert(agent_id.to_string(), entry);
                    }
                    None => {
                        cache.remove(agent_id);
                    }
                }
            }
        }
        found
    }

    /// [`Self::find_agent_lan_pubkey`]'s fan-out over `peers`. A key is only ever cached under the name asked for.
    pub(super) async fn pubkey_from_peers(&self, peers: &[LanInstance], agent_id: &str, http: &reqwest::Client) -> LanPubkeyLookup {
        self.pubkey_from_peers_preferring(peers, agent_id, None, http).await
    }

    /// [`Self::pubkey_from_peers`] that takes the `pinned` key when a peer shows it, else a running agent's, waiting
    /// [`ALSO_FOUND_GRACE`] after the first key for a better one. A first answer that is already the best is taken at once.
    async fn pubkey_from_peers_preferring(&self, peers: &[LanInstance], agent_id: &str, pinned: Option<&[u8]>, http: &reqwest::Client) -> LanPubkeyLookup {
        let mut renamed = None;
        let mut answered = false;
        // Each key shown, with whether its peer only has the agent defined and does not run it.
        let mut shown: Vec<(bool, LanPubkeyCacheEntry)> = Vec::new();
        {
            use futures_util::StreamExt as _;
            let peers = &super::super::envelope_send::permitted(peers, super::super::gate::Surface::Lookup).await;
            let mut inflight = query_peers_concurrently(peers, agent_id, http);
            let mut grace_ends: Option<tokio::time::Instant> = None;
            loop {
                let next = match grace_ends {
                    Some(end) => match tokio::time::timeout_at(end, inflight.next()).await {
                        Ok(next) => next,
                        Err(_) => break,
                    },
                    None => inflight.next().await,
                };
                let Some((peer_url, _auth_key, result)) = next else { break };
                let Ok(resp) = result else { continue };
                // "No such agent" is an answer; a refusal (401, 429), a server
                // error or a body that is not JSON says nothing about the key.
                if resp.status() == reqwest::StatusCode::NOT_FOUND {
                    answered = true;
                    continue;
                }
                if !resp.status().is_success() {
                    continue;
                }
                let Ok(body) = resp.json::<serde_json::Value>().await else { continue };
                answered = true;
                // A former slug: noted, and its key ignored. Another peer
                // may still answer for the name itself.
                if let Some(current) = renamed_to(agent_id, &body) {
                    renamed = Some(current);
                    continue;
                }
                // A peer may have the agent but no LAN key minted for it yet.
                let Some(entry) = shown_key(&body) else { continue };
                tracing::debug!(agent_id, peer_url = %peer_url, "LAN agent pubkey found on peer");
                let stopped = body.get("stopped").and_then(|v| v.as_bool()) == Some(true);
                let settles = match pinned {
                    Some(pinned) => entry.public_key.as_deref() == Some(pinned),
                    None => !stopped,
                };
                shown.push((stopped, entry));
                if settles {
                    // Dropping `inflight` cancels the remaining requests.
                    break;
                }
                grace_ends.get_or_insert_with(|| tokio::time::Instant::now() + ALSO_FOUND_GRACE);
            }
        }
        if !shown.is_empty() {
            let chosen = shown
                .iter()
                .position(|(_, e)| pinned.is_some() && e.public_key.as_deref() == pinned)
                .or_else(|| shown.iter().position(|(stopped, _)| !stopped))
                .unwrap_or(0);
            let (_, entry) = shown.swap_remove(chosen);
            let key = entry.public_key.clone().unwrap_or_default();
            if let Ok(mut cache) = self.pubkey_cache.write() {
                cache.insert(agent_id.to_string(), entry);
            }
            return LanPubkeyLookup::Found(key);
        }
        // Not cached: a repeat lookup asks again (rate-limited).
        if let Some(current) = renamed {
            return LanPubkeyLookup::Renamed(current);
        }
        // Peers that could not be reached say nothing about the key: only an
        // answered miss is cached.
        if let (true, Ok(mut cache)) = (answered, self.pubkey_cache.write()) {
            cache.insert(
                agent_id.to_string(),
                LanPubkeyCacheEntry {
                    public_key: None,
                    uid_key: None,
                    cert: None,
                    install_sig: None,
                    expires: std::time::Instant::now() + std::time::Duration::from_secs(LAN_AGENT_CACHE_TTL_SECS),
                    wanted: Default::default(),
                },
            );
        }
        LanPubkeyLookup::NotFound
    }
}

fn shows_something(lookup: LanPubkeyLookup) -> Option<LanPubkeyLookup> {
    matches!(lookup, LanPubkeyLookup::Found(_) | LanPubkeyLookup::Renamed(_)).then_some(lookup)
}

/// The cache entry for a peer's answer, when it gives a key.
fn shown_key(body: &serde_json::Value) -> Option<LanPubkeyCacheEntry> {
    use base64::{engine::general_purpose::STANDARD as BASE64, Engine as _};
    let public_key = BASE64.decode(body.get("lan_public_key")?.as_str()?).ok()?;
    let uid = body.get("uid").and_then(|v| v.as_str()).filter(|u| !u.is_empty());
    let uid_key = body.get("uid_public_key").and_then(|v| v.as_str()).and_then(|k| BASE64.decode(k).ok());
    Some(LanPubkeyCacheEntry {
        public_key: Some(public_key),
        uid_key: uid.zip(uid_key).map(|(u, k)| (u.to_string(), k)),
        cert: body.get("lan_cert").and_then(|v| serde_json::from_value(v.clone()).ok()),
        install_sig: body.get("lan_install_sig").and_then(|v| v.as_str()).map(str::to_string),
        expires: std::time::Instant::now() + std::time::Duration::from_secs(LAN_AGENT_CACHE_TTL_SECS),
        wanted: Default::default(),
    })
}
