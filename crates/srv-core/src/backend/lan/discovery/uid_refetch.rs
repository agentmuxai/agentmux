// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A fresh ask of the LAN peers for the UID key beside a name key whose cached
//! answer is gone or held none (identity M4d-6, `lan_v2::claim_uid`), and for a
//! name key whose cached answer was a miss.

use super::*;

/// A cached miss younger than this was made by the lookup that just ran: asking
/// again would repeat it.
const MISS_RECHECK_AFTER: std::time::Duration = std::time::Duration::from_secs(5);

impl LanDiscoveryController {
    /// One token from the fan-out limiter ([`Self::find_agent_lan_pubkey`]).
    pub(super) fn pubkey_lookup_allowed(&self) -> bool {
        self.pubkey_lookup_limiter.lock().map(|mut limiter| limiter.check()).unwrap_or(true)
    }

    /// The UID key `agent_id`'s peer gives beside `name_key`, asked for afresh
    /// because the cached answer is gone or held none. `None` when the peers
    /// give none, give another name key, or the limiter refuses the fan-out:
    /// the caller reads that as "not shown", never as "nothing to check".
    pub async fn refetch_lan_uid_key(&self, agent_id: &str, name_key: &[u8], http: &reqwest::Client) -> Option<(String, Vec<u8>)> {
        self.refetch_lan_uid_key_from(&self.get_all_instances(), agent_id, name_key, http).await
    }

    /// [`Self::find_agent_lan_pubkey`], and when it says `NotFound`, one more ask
    /// if that answer came from the cache.
    pub async fn find_agent_lan_pubkey_asking_again(&self, agent_id: &str, http: &reqwest::Client) -> LanPubkeyLookup {
        match self.find_agent_lan_pubkey(agent_id, http).await {
            LanPubkeyLookup::NotFound => self.find_agent_lan_pubkey_again(agent_id, http).await,
            other => other,
        }
    }

    /// `agent_id`'s name key after [`Self::find_agent_lan_pubkey`] said
    /// `NotFound`, asked for once more when that answer came from the cache: a
    /// miss cached a moment ago (a peer that had not minted the key yet, or had
    /// not announced itself) must not leave a signed jekt unverified for the rest
    /// of its life. A miss the lookup itself just made is not repeated. Anything
    /// but a key reads as `NotFound` again (the limiter's refusal included): the
    /// caller leaves the jekt unverified, as it would have. A key found here goes
    /// through the pin check like any other.
    pub(crate) async fn find_agent_lan_pubkey_again(&self, agent_id: &str, http: &reqwest::Client) -> LanPubkeyLookup {
        self.find_agent_lan_pubkey_again_from(&self.peers_to_ask(), agent_id, http).await
    }

    pub(super) fn peers_to_ask(&self) -> Vec<LanInstance> {
        #[cfg(any(test, feature = "test-support"))]
        if let Some(seeded) = Some(self.peers_for_test.lock().unwrap().clone()).filter(|p| !p.is_empty()) {
            return seeded;
        }
        self.get_all_instances()
    }

    pub(super) async fn find_agent_lan_pubkey_again_from(&self, peers: &[LanInstance], agent_id: &str, http: &reqwest::Client) -> LanPubkeyLookup {
        let old_miss = self.pubkey_cache.read().ok().is_some_and(|cache| {
            cache.get(agent_id).is_some_and(|e| {
                // A miss past its TTL was not served from the cache: the lookup that
                // just ran asked the peers itself.
                let left = e.expires.saturating_duration_since(std::time::Instant::now());
                let age = std::time::Duration::from_secs(LAN_AGENT_CACHE_TTL_SECS).saturating_sub(left);
                e.public_key.is_none() && !left.is_zero() && age >= MISS_RECHECK_AFTER
            })
        });
        if !old_miss || !self.pubkey_lookup_allowed() {
            return LanPubkeyLookup::NotFound;
        }
        match self.pubkey_from_listed_or_quiet(peers, agent_id, http).await {
            found @ LanPubkeyLookup::Found(_) => found,
            _ => LanPubkeyLookup::NotFound,
        }
    }

    /// [`Self::pubkey_from_listed_or_quiet`] over the listed peers, and on a
    /// miss, once more after probing the last-known address of the host that
    /// last listed `agent_id` (`probe_last_known_for_agent`): a sender whose
    /// host stopped announcing while still running is back among the peers
    /// once its entry is refreshed, and its key is then found like any other.
    pub(super) async fn pubkey_from_listed_or_quiet_with_probe_retry(
        &self,
        agent_id: &str,
        http: &reqwest::Client,
    ) -> LanPubkeyLookup {
        let lookup = self
            .pubkey_from_listed_or_quiet(&self.get_all_instances(), agent_id, http)
            .await;
        if matches!(lookup, LanPubkeyLookup::NotFound)
            && self.probe_last_known_for_agent(agent_id).await
        {
            return self
                .pubkey_from_listed_or_quiet(&self.get_all_instances(), agent_id, http)
                .await;
        }
        lookup
    }

    /// [`Self::pubkey_from_peers`] over `listed`, and when none of them has the key, over the peers that went quiet lately
    /// (`recent_peers`): a peer that announces itself rarely drops out of the list while it runs, and a signed message from it
    /// must not read as from an unknown sender for that. Only the question is widened; the key still goes through the pin check.
    pub(super) async fn pubkey_from_listed_or_quiet(&self, listed: &[LanInstance], agent_id: &str, http: &reqwest::Client) -> LanPubkeyLookup {
        let first = self.pubkey_from_peers(listed, agent_id, http).await;
        if !matches!(first, LanPubkeyLookup::NotFound) {
            return first;
        }
        let quiet = super::recent_peers::to_ask(listed, agentmux_common::time::now_secs_u64());
        if quiet.is_empty() {
            return first;
        }
        tracing::info!(agent_id, quiet = quiet.len(), "no listed LAN peer has the sender's key: asking the peers that went quiet lately");
        self.pubkey_from_peers(&quiet, agent_id, http).await
    }

    pub(super) async fn refetch_lan_uid_key_from(
        &self,
        peers: &[LanInstance],
        agent_id: &str,
        name_key: &[u8],
        http: &reqwest::Client,
    ) -> Option<(String, Vec<u8>)> {
        if !self.pubkey_lookup_allowed() {
            return None;
        }
        // The fan-out caches whatever it finds, a miss included. An ask that
        // does not confirm this name key with a UID key must leave the cache as
        // it was, or a miss would stand in for the key that just verified.
        let before = self.pubkey_cache.read().ok().and_then(|cache| {
            cache.get(agent_id).cloned()
        });
        let shown = match self.pubkey_from_peers(peers, agent_id, http).await {
            LanPubkeyLookup::Found(key) if key == name_key => self.cached_lan_uid_key(agent_id),
            _ => None,
        };
        if shown.is_none() {
            if let Ok(mut cache) = self.pubkey_cache.write() {
                match before {
                    Some(entry) => cache.insert(agent_id.to_string(), entry),
                    None => cache.remove(agent_id),
                };
            }
        }
        shown
    }

    /// Every key that was looked up is asked for again, as after the time an answer is kept.
    #[cfg(any(test, feature = "test-support"))]
    pub fn forget_lan_pubkeys_for_test(&self) {
        self.pubkey_cache.write().unwrap().clear();
    }

    /// Give the cached answer for `agent_id` a certificate, as a host's lookup answer carries.
    #[cfg(any(test, feature = "test-support"))]
    pub fn seed_lan_cert_for_test(&self, agent_id: &str, cert: agentmux_common::jekt_sign::WanKeyRecord) {
        if let Some(entry) = self.pubkey_cache.write().unwrap().get_mut(agent_id) {
            entry.cert = Some(cert);
        }
    }

    /// The certificate the peer that answered [`Self::find_agent_lan_pubkey`]
    /// for `agent_id` gave beside its name key, while that answer is cached.
    pub fn cached_lan_cert(&self, agent_id: &str) -> Option<agentmux_common::jekt_sign::WanKeyRecord> {
        let cache = self.pubkey_cache.read().ok()?;
        cache.get(agent_id).filter(|e| e.expires > std::time::Instant::now())?.cert.clone()
    }

    /// The UID and UID key the peer that answered [`Self::find_agent_lan_pubkey`]
    /// for `agent_id` gave beside its name key, while that answer is cached
    /// (identity M4d-6).
    pub fn cached_lan_uid_key(&self, agent_id: &str) -> Option<(String, Vec<u8>)> {
        let cache = self.pubkey_cache.read().ok()?;
        let e = cache.get(agent_id).filter(|e| e.expires > std::time::Instant::now())?;
        e.uid_key.clone()
    }

    /// The agent's own signature, from the same answer, that the install behind the certificate hosts it.
    pub fn cached_lan_install_sig(&self, agent_id: &str) -> Option<String> {
        let cache = self.pubkey_cache.read().ok()?;
        cache.get(agent_id).filter(|e| e.expires > std::time::Instant::now())?.install_sig.clone()
    }

    /// Give the cached answer for `agent_id` the agent's statement of which install hosts it.
    #[cfg(any(test, feature = "test-support"))]
    pub fn seed_lan_install_sig_for_test(&self, agent_id: &str, sig: String) {
        if let Some(entry) = self.pubkey_cache.write().unwrap().get_mut(agent_id) {
            entry.install_sig = Some(sig);
        }
    }
}

// What the install a pin is bound to says about one name, asked of that install alone and not of every peer: the verifying lookup
// takes the first peer that answers and caches it, so when two installs of one computer both answer for a name it cannot say what the
// install the pin trusts holds. Used only to explain a refusal (SPEC_UNVOUCHED_PIN_CHANGES_REVIEWED_BY_THE_SUPER_AGENT, 3.3 B); it
// caches nothing and moves no pin.

/// What one install answered about one name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HostAnswer {
    /// It holds the name and gave its key (raw bytes).
    Key(Vec<u8>),
    /// It answered and has no such agent, or the agent has gone by another name.
    NotHere,
    /// It could not be asked, did not answer, held the name with no key, or the fan-out limiter refused the question.
    NoAnswer,
    /// No listed peer advertises that install: it is not running on the network now, or predates advertising its id.
    NoPeer,
}

impl LanDiscoveryController {
    /// Asks the install `install_id` (and no other peer) what it says about `agent_id`. A direct, uncached question that
    /// counts against the same limiter as the lookup fan-out.
    pub async fn ask_install_about(&self, install_id: &str, agent_id: &str, http: &reqwest::Client) -> HostAnswer {
        use futures_util::StreamExt as _;
        use base64::{engine::general_purpose::STANDARD as BASE64, Engine as _};
        if install_id.is_empty() {
            return HostAnswer::NoPeer;
        }
        let listed: Vec<LanInstance> = self.peers_to_ask().into_iter().filter(|p| p.install_id == install_id).collect();
        if listed.is_empty() {
            return HostAnswer::NoPeer;
        }
        let peers = crate::backend::lan::envelope_send::permitted(&listed, crate::backend::lan::gate::Surface::Lookup).await;
        if peers.is_empty() || !self.pubkey_lookup_allowed() {
            return HostAnswer::NoAnswer;
        }
        let mut inflight = query_peers_concurrently(&peers, agent_id, http);
        while let Some((_, _, result)) = inflight.next().await {
            let Ok(resp) = result else { continue };
            if resp.status() == reqwest::StatusCode::NOT_FOUND {
                return HostAnswer::NotHere;
            }
            if !resp.status().is_success() {
                continue;
            }
            let Ok(body) = resp.json::<serde_json::Value>().await else { continue };
            if renamed_to(agent_id, &body).is_some() {
                return HostAnswer::NotHere;
            }
            let Some(key) = body.get("lan_public_key").and_then(|v| v.as_str()).and_then(|k| BASE64.decode(k).ok()) else { continue };
            return HostAnswer::Key(key);
        }
        HostAnswer::NoAnswer
    }
}

#[cfg(any(test, feature = "test-support"))]
impl LanDiscoveryController {
    /// A peer at `addr` ("host:port"), listed as discovery would list it now.
    pub fn seed_peer_at_for_test(&self, addr: &str) {
        let (host, port) = addr.rsplit_once(':').unwrap();
        let instance = LanInstance {
            instance_id: format!("peer-{port}"),
            hostname: "test".into(),
            version: "0".into(),
            channel: String::new(),
            os: String::new(),
            install: String::new(),
            build: String::new(),
            address: host.to_string(),
            port: port.parse().unwrap(),
            auth_key: "k".into(),
            agents: vec![],
            agent_status: Default::default(),
            agent_lines: Default::default(),
            agent_providers: Default::default(),
            agent_kinds: Default::default(),
            agent_accounts: Default::default(),
            agent_resets: Default::default(),
            agent_seats: Default::default(),
            first_seen: 0,
            last_seen: agentmux_common::time::now_secs_u64(),
            last_polled_ok: 0,
            install_id: String::new(),
            other_ttl_secs: 4500,
        };
        self.peers_for_test.lock().unwrap().push(instance);
    }

    /// A miss for `agent_id` that was cached `age_secs` ago.
    pub fn seed_lan_pubkey_miss_for_test(&self, agent_id: &str, age_secs: u64) {
        let life = std::time::Duration::from_secs(LAN_AGENT_CACHE_TTL_SECS);
        let left = life.saturating_sub(std::time::Duration::from_secs(age_secs));
        self.pubkey_cache.write().unwrap().insert(
            agent_id.to_string(),
            LanPubkeyCacheEntry { public_key: None, uid_key: None, cert: None, install_sig: None, expires: std::time::Instant::now() + left, wanted: Default::default() },
        );
    }

    /// [`Self::seed_lan_pubkey_for_test`], with the certificate the answer carried.
    #[cfg(any(test, feature = "test-support"))]
    pub fn seed_lan_pubkey_with_cert_for_test(&self, agent_id: &str, public_key: Vec<u8>, cert: Option<agentmux_common::jekt_sign::WanKeyRecord>) {
        self.pubkey_cache.write().unwrap().insert(
            agent_id.to_string(),
            LanPubkeyCacheEntry {
                public_key: Some(public_key),
                uid_key: None,
                cert,
                install_sig: None,
                expires: std::time::Instant::now() + std::time::Duration::from_secs(LAN_AGENT_CACHE_TTL_SECS),
                wanted: Default::default(),
            },
        );
    }
}
