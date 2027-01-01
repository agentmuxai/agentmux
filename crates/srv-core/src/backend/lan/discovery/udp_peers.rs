// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Desktop-to-desktop discovery that does not depend on mDNS
//! (`SPEC_LAN_FIREWALL_SETUP_2026_10_01` §4.7 item 5,
//! `docs/specs/SPEC_LAN_UDP_PEER_DISCOVERY_2026_10_02.md`).
//!
//! mDNS can fail for reasons nothing on our side can fix: another program holds
//! UDP 5353 (Atrium, 2026-10-01: Chrome, then the DNS Client service), a guest
//! network filters multicast, an interface never gets a socket. The UDP probe
//! responder on 47891 only ever served mobile clients, so two desktops had one
//! route to each other and no second.
//!
//! Each instance binds one UDP port ([`DESKTOP_DISCOVERY_PORT`]) while LAN is on
//! and, from that same socket:
//!
//! * sends the existing probe to the limited broadcast address and to each
//!   interface's directed broadcast every [`PROBE_INTERVAL`];
//! * answers a probe from a private-range source with the identity payload the
//!   47891 responder sends (`probe_response_json`), without its `siblings`;
//! * reads identity payloads that come back and records the sender as a peer.
//!
//! Probing and answering share one socket on purpose: a peer's reply goes to the
//! probe's source port, so it lands on a port the firewall rule names rather than
//! on an ephemeral one.
//!
//! **Trust is the same as mDNS.** A reply is network-claimed and unauthenticated,
//! exactly like a TXT record; what it gains an attacker is a place in the peer
//! table, not an identity. Jekt signing and LAN key pinning are untouched. The
//! limits below (private-range source, field sizes, port floor, a peer cap) are
//! the same defence in depth the mDNS path has.
//!
//! Like the 47891 responder this socket does not set `SO_REUSEADDR`, so only the
//! first instance on a host holds it. A second instance (a `task dev` build next
//! to an installed one) quietly does without; hosts with one install are the
//! case this exists for.

use super::*;

/// UDP port for desktop-to-desktop discovery. Inside the fixed block
/// (`ports::LAN_PORT_RANGE`, below every OS's ephemeral range) so one
/// firewall rule can name it. UDP and TCP port numbers are separate, so sharing
/// a number with a TCP listener in the block is harmless.
pub(crate) const DESKTOP_DISCOVERY_PORT: u16 = 29700;

/// How often each instance probes.
pub(super) const PROBE_INTERVAL: std::time::Duration = std::time::Duration::from_secs(30);
///
/// How long a UDP-learned peer stays listed after its last reply. This is the
/// staleness floor every peer gets (`peer_staleness_window_secs` clamps a
/// smaller `other_ttl_secs` up to it), so it is the real lifetime, not a hint:
/// ten missed probes. A departed peer therefore lingers five minutes, which is
/// still far shorter than an mDNS peer's TTL.
const UDP_PEER_TTL_SECS: u32 = LAN_PEER_STALE_TIMEOUT_FLOOR_SECS as u32;

/// How often a directed probe may be sent to the same last-known address after
/// a lookup miss: a peer that is really gone must not be probed on every message.
pub(super) const PROBE_ON_MISS_RATE_LIMIT: std::time::Duration = std::time::Duration::from_secs(60);

/// How long to wait for a directed probe's reply to refresh the stale entry
/// before the lookup gives up and answers as it would have without the probe.
const PROBE_REFRESH_WAIT: std::time::Duration = std::time::Duration::from_millis(400);

/// A socket at `at`, once it can be had; `None` when `cancel` ends the wait first.
async fn bind_when_free(at: std::net::SocketAddr, retry_every: std::time::Duration, cancel: &mut oneshot::Receiver<()>) -> Option<UdpSocket> {
    let mut told = false;
    loop {
        match crate::backend::sockets::bind_udp(at) {
            Ok(socket) => return Some(socket),
            Err(e) if !told => {
                tracing::debug!(port = at.port(), "UDP peer discovery waiting for its port (likely another local instance holds it): {e}");
                told = true;
            }
            Err(_) => {}
        }
        tokio::select! {
            _ = tokio::time::sleep(retry_every) => {}
            _ = &mut *cancel => return None,
        }
    }
}

/// State for probing a stale peer's last-known address on a lookup miss, and
/// for logging a peer once when it crosses into staleness.
#[derive(Default)]
pub(super) struct ProbeState {
    /// The discovery socket, once `udp_peer_loop` has bound it: a directed
    /// probe goes out on it, so the reply lands in the same `handle_datagram`
    /// merge path as a broadcast reply.
    pub(super) socket: Mutex<Option<Arc<UdpSocket>>>,
    /// When a directed probe was last sent to each (address, port): the
    /// per-host rate limit (`directed_probe`).
    pub(super) sent_at: Mutex<HashMap<(String, u16), std::time::Instant>>,
    /// Keys of entries already logged as stale, so the crossing is logged
    /// once; an entry leaves the set when it is heard from again.
    pub(super) stale_logged: Mutex<std::collections::HashSet<String>>,
    replies: Mutex<ProbeReplies>,
    /// What the polls have said of each entry (`restarted`).
    pub(super) answers: super::restarted::Answers,
}

#[derive(Default)]
struct ProbeReplies {
    generation: u64,
    endpoints: HashMap<(String, u16), (u64, String)>,
}

impl ProbeReplies {
    fn record(&mut self, peer: &UdpPeer) {
        self.generation += 1;
        self.endpoints.insert(
            (peer.address.to_string(), peer.port),
            (self.generation, peer.hostname.clone()),
        );
        if self.endpoints.len() > MAX_UDP_PEERS {
            let oldest = self.endpoints.iter().min_by_key(|(_, (generation, _))| generation)
                .map(|(endpoint, _)| endpoint.clone());
            if let Some(oldest) = oldest {
                self.endpoints.remove(&oldest);
            }
        }
    }
}

/// Key prefix of a peer learned over UDP in `LanDiscovery::instances` (mDNS
/// peers are keyed by their service name).
const UDP_KEY_PREFIX: &str = "udp:";

/// Peers learned over UDP at once. An unauthenticated broadcast must not be able
/// to grow the table without bound; a real LAN has a handful of machines.
const MAX_UDP_PEERS: usize = 64;

const MAX_ID_LEN: usize = 128;
const MAX_HOSTNAME_LEN: usize = 253;
const MAX_VERSION_LEN: usize = 64;
const MAX_CHANNEL_LEN: usize = 64;
const MAX_AUTH_KEY_LEN: usize = 256;
/// Below this a port is privileged or a well-known service, never one of ours.
const MIN_PEER_PORT: u16 = 1024;

/// The identity a peer's reply claims, after validation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct UdpPeer {
    pub instance_id: String,
    pub hostname: String,
    pub version: String,
    /// Empty when the peer predates advertising it.
    pub channel: String,
    /// The peer's operating system, only if it is a plain lowercase token.
    /// Empty when the peer predates advertising it.
    pub os: String,
    /// How the peer is installed, as for `LanInstance::install`; empty when it predates advertising it.
    pub install: String,
    /// The kind of build the peer says it is (`release`, `local`, `dev`); empty for anything else.
    pub build: String,
    /// The peer's advertised WAN instance id, a well-formed one only; empty when it predates advertising it.
    pub install_id: String,
    pub address: IpAddr,
    pub port: u16,
    pub auth_key: String,
}

/// Validate a datagram as a peer's identity reply from `src`. `None` for noise,
/// a probe, another protocol version, a source outside the private ranges, or
/// any field that is missing, empty or implausibly large.
pub(super) fn parse_peer_reply(bytes: &[u8], src: &std::net::SocketAddr) -> Option<UdpPeer> {
    let value: serde_json::Value = serde_json::from_slice(bytes).ok()?;
    if value.get("type").and_then(|t| t.as_str()) != Some(UDP_RESPONSE_TYPE)
        || !is_probe_version_match(&value)
    {
        return None;
    }
    if !is_lan_source(src) {
        return None;
    }
    let text = |key: &str, max: usize| -> Option<String> {
        let s = value.get(key)?.as_str()?;
        (s.len() <= max).then(|| s.to_string())
    };
    let instance_id = text("instance_id", MAX_ID_LEN).filter(|s| !s.is_empty())?;
    // Without a key the peer cannot be queried at all (`query_peers_concurrently`
    // skips it), so there is nothing to record.
    let auth_key = text("auth_key", MAX_AUTH_KEY_LEN).filter(|s| !s.is_empty())?;
    let hostname = text("hostname", MAX_HOSTNAME_LEN)?;
    let version = text("version", MAX_VERSION_LEN)?;
    // Optional: a peer from before it was advertised sends none, and an
    // oversize one is dropped rather than refusing the whole reply.
    let channel = text("channel", MAX_CHANNEL_LEN).unwrap_or_default();
    let os = value
        .get("os")
        .and_then(|v| v.as_str())
        .and_then(crate::backend::host_os::sanitize_os)
        .unwrap_or_default();
    let install = value
        .get("install")
        .and_then(|v| v.as_str())
        .and_then(crate::backend::host_os::sanitize_os)
        .unwrap_or_default();
    let port = u16::try_from(value.get("port")?.as_u64()?)
        .ok()
        .filter(|p| *p >= MIN_PEER_PORT)?;
    Some(UdpPeer {
        instance_id,
        hostname,
        version,
        channel,
        os,
        install,
        build: crate::backend::lan::peer_words::build_token(value.get("build").and_then(|v| v.as_str())),
        install_id: crate::backend::lan::peer_words::install_id_token(value.get("install_id").and_then(|v| v.as_str())),
        address: src.ip(),
        port,
        auth_key,
    })
}

/// What [`merge_udp_peer`] did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Merge {
    /// A new peer: the table changed, so clients should be told.
    Inserted,
    /// Already known (by mDNS or an earlier reply); only its liveness moved.
    Refreshed,
    /// Not recorded (table full).
    Dropped,
}

/// A UDP peer's key: the address its reply came from and the port it serves.
///
/// Not the instance id. That is `v<version>` (the launcher's `AGENTMUX_INSTANCE_ID`),
/// so every machine on the same release shares it, and keying on it merged two
/// such machines into one entry that flapped between them (Codex P1 on #4241).
fn udp_key(address: &str, port: u16) -> String {
    format!("{UDP_KEY_PREFIX}{address}:{port}")
}

/// The same peer as `peer` already in the table, by the one identity that is
/// unique on a LAN: the address it answers on and the port it serves.
fn find_existing<'a>(
    instances: &'a mut HashMap<String, LanInstance>,
    peer: &UdpPeer,
) -> Option<(&'a String, &'a mut LanInstance)> {
    let address = peer.address.to_string();
    instances
        .iter_mut()
        .find(|(_, i)| i.address == address && i.port == peer.port)
}

/// Record `peer` in the table without ever duplicating a peer mDNS already
/// knows: `find_agent` queries every entry, so a double would double every
/// lookup. An mDNS entry is authoritative and only has its liveness refreshed.
pub(super) fn merge_udp_peer(
    instances: &mut HashMap<String, LanInstance>,
    peer: &UdpPeer,
    now: u64,
) -> Merge {
    if let Some((key, existing)) = find_existing(instances, peer) {
        existing.last_seen = now;
        if key.starts_with(UDP_KEY_PREFIX) {
            // Ours: the reply is the freshest word on who this is. A peer that
            // restarted on a new release keeps its address and port but reports a
            // new version and instance id; the key does not depend on either.
            existing.instance_id = peer.instance_id.clone();
            existing.hostname = peer.hostname.clone();
            existing.version = peer.version.clone();
            // An older build, or an oversize field, sends none: keep the channel
            // already known rather than fall back to the port label (Codex P2 on
            // #4241), as the mDNS path does.
            if !peer.channel.is_empty() {
                existing.channel = peer.channel.clone();
            }
            if !peer.os.is_empty() {
                existing.os = peer.os.clone();
            }
            if !peer.install.is_empty() {
                existing.install = peer.install.clone();
            }
            if !peer.build.is_empty() {
                existing.build = peer.build.clone();
            }
            crate::backend::lan::peer_words::keep_known(&mut existing.install_id, peer.install_id.clone());
            existing.auth_key = peer.auth_key.clone();
        } else {
            if existing.auth_key.is_empty() {
                existing.auth_key = peer.auth_key.clone();
            }
            if existing.channel.is_empty() {
                existing.channel = peer.channel.clone();
            }
            if existing.os.is_empty() {
                existing.os = peer.os.clone();
            }
            if existing.install.is_empty() {
                existing.install = peer.install.clone();
            }
            if existing.build.is_empty() {
                existing.build = peer.build.clone();
            }
            if existing.install_id.is_empty() {
                existing.install_id = peer.install_id.clone();
            }
        }
        return Merge::Refreshed;
    }
    if instances
        .keys()
        .filter(|k| k.starts_with(UDP_KEY_PREFIX))
        .count()
        >= MAX_UDP_PEERS
    {
        return Merge::Dropped;
    }
    let address = peer.address.to_string();
    instances.insert(
        udp_key(&address, peer.port),
        LanInstance {
            instance_id: peer.instance_id.clone(),
            hostname: peer.hostname.clone(),
            version: peer.version.clone(),
            channel: peer.channel.clone(),
            os: peer.os.clone(),
            install: peer.install.clone(),
            build: peer.build.clone(),
            install_id: peer.install_id.clone(),
            address,
            port: peer.port,
            auth_key: peer.auth_key.clone(),
            agents: Vec::new(),
            agent_status: Default::default(),
            agent_lines: Default::default(),
            agent_providers: Default::default(),
            agent_kinds: Default::default(),
            agent_accounts: Default::default(),
            agent_resets: Default::default(),
            agent_seats: Default::default(),
            first_seen: now,
            last_seen: now,
            last_polled_ok: 0,
            other_ttl_secs: UDP_PEER_TTL_SECS,
        },
    );
    Merge::Inserted
}

/// Remove UDP-learned entries that an mDNS entry now covers (the same address
/// and port). Called after an mDNS resolution so the order the two routes find a
/// peer in does not decide whether it is listed twice. Instance ids are not
/// compared: they are per release, not per machine (see [`udp_key`]).
pub(super) fn drop_udp_duplicates(instances: &mut HashMap<String, LanInstance>) {
    let mdns: Vec<(String, u16)> = instances
        .iter()
        .filter(|(k, _)| !k.starts_with(UDP_KEY_PREFIX))
        .map(|(_, i)| (i.address.clone(), i.port))
        .collect();
    instances.retain(|key, i| {
        !key.starts_with(UDP_KEY_PREFIX)
            || !mdns
                .iter()
                .any(|(addr, port)| *addr == i.address && *port == i.port)
    });
}

/// Where to send a probe: the limited broadcast address, plus each non-loopback
/// IPv4 interface's directed broadcast. The limited broadcast alone leaves by
/// one interface only on Windows, which is the wrong one on a host with a VPN or
/// a virtual adapter (niche has four).
pub(super) fn probe_targets(
    broadcasts: impl IntoIterator<Item = Ipv4Addr>,
    port: u16,
) -> Vec<std::net::SocketAddr> {
    let mut all: BTreeSet<Ipv4Addr> = broadcasts
        .into_iter()
        .filter(|b| !b.is_loopback())
        .collect();
    all.insert(Ipv4Addr::BROADCAST);
    all.into_iter()
        .map(|b| std::net::SocketAddr::from((b, port)))
        .collect()
}

/// The directed broadcast address of every usable local IPv4 interface.
pub(super) fn local_broadcasts() -> Vec<Ipv4Addr> {
    if_addrs::get_if_addrs()
        .unwrap_or_default()
        .into_iter()
        .filter(|i| !i.is_loopback())
        .filter_map(|i| match i.addr {
            if_addrs::IfAddr::V4(v4) => v4.broadcast,
            _ => None,
        })
        .collect()
}

/// The probe datagram. The same one a mobile client sends, so every responder in
/// the field already understands it.
pub(super) fn probe_datagram() -> Vec<u8> {
    serde_json::to_vec(&json!({ "type": UDP_PROBE_TYPE, "v": UDP_PROTOCOL_VERSION }))
        .unwrap_or_default()
}

/// The stale entry for `hostname` worth a directed probe: the best address of
/// the host's entries past their staleness window. Entries stay in the table
/// after they go stale (`get_all_instances` only filters at read time), so a
/// peer whose announcements stopped still has its last address here — until
/// the periodic sweep moves it to the quiet-peer cache, where
/// `probe_stale_for_host` looks next.
fn stale_target_for_host<'a>(
    instances: &'a HashMap<String, LanInstance>,
    hostname: &str,
    now: u64,
) -> Option<(&'a String, &'a LanInstance)> {
    instances
        .iter()
        .filter(|(_, i)| is_stale_probe_target(i, hostname, now))
        .min_by_key(|(_, i)| probe_target_rank(i))
}

/// Whether `entry` is a stale entry of `hostname` worth a directed probe.
fn is_stale_probe_target(entry: &LanInstance, hostname: &str, now: u64) -> bool {
    !entry.address.is_empty()
        && entry.hostname.trim().eq_ignore_ascii_case(hostname.trim())
        && now.saturating_sub(entry.last_seen) > peer_staleness_window_secs(entry.other_ttl_secs)
}

/// How good `entry`'s address is as a probe target: best address first, then
/// the most recently heard from.
fn probe_target_rank(entry: &LanInstance) -> (u8, std::cmp::Reverse<u64>) {
    (
        super::one_per_instance::address_rank(&entry.address),
        std::cmp::Reverse(entry.last_seen),
    )
}

/// The best stale entry for `hostname` among `entries` (the quiet-peer cache,
/// once the sweep has taken the entry out of the live table).
fn best_stale_entry<'a>(
    entries: impl Iterator<Item = &'a LanInstance>,
    hostname: &str,
    now: u64,
) -> Option<&'a LanInstance> {
    entries
        .filter(|i| is_stale_probe_target(i, hostname, now))
        .min_by_key(|i| probe_target_rank(i))
}

/// Whether a directed probe to `address` has been answered: a UDP reply from that address for `hostname` (any port: the
/// peer may have restarted on another one) recorded after the probe went out, `before` being the reply counter when it did.
/// Counting replies, not whole-second times, is what stops an entry that was already fresh (a sibling instance of the
/// same host heard from earlier in the same second) from satisfying the wait before any reply arrives. A reply from a
/// different host at the same address (the address was handed to another machine) never counts.
fn probe_reply_seen(
    replies: &ProbeReplies,
    hostname: &str,
    address: &str,
    before: u64,
) -> bool {
    replies.endpoints.iter().any(|((reply_address, _), (generation, reply_hostname))| {
        reply_address == address
            && *generation > before
            && reply_hostname.trim().eq_ignore_ascii_case(hostname.trim())
    })
}

impl LanDiscovery {
    /// Send one directed probe to `address`:`port` on the discovery socket,
    /// rate-limited per address. The reply comes back to the same socket and is
    /// merged by `handle_datagram` like any broadcast reply, refreshing the
    /// stale entry in place. Whether a probe was actually sent.
    pub(super) async fn directed_probe(&self, address: &str, port: u16) -> bool {
        let Some(socket) = (*self.probe_state.socket.lock()).clone() else {
            return false;
        };
        let Ok(ip) = address.parse::<IpAddr>() else { return false };
        let target = std::net::SocketAddr::new(ip, port);
        let key = (address.to_string(), port);
        {
            let now = std::time::Instant::now();
            let mut sent = self.probe_state.sent_at.lock();
            if sent.get(&key).is_some_and(|t| now.duration_since(*t) < PROBE_ON_MISS_RATE_LIMIT) {
                return false;
            }
            sent.insert(key, now);
        }
        match socket.send_to(&probe_datagram(), target).await {
            Ok(_) => true,
            Err(e) => {
                tracing::debug!(%target, error = %e, "directed LAN peer probe send failed");
                false
            }
        }
    }

    /// Probe the last-known address of `hostname`'s stale entry and wait
    /// briefly for its reply to refresh the entry. Whether it was refreshed.
    ///
    /// The entry may already have been swept into the quiet-peer cache
    /// (`recent_peers::sweep` runs on the agent-names refresh), so both places
    /// are consulted. Either way the reply is merged by address and port —
    /// refreshing the entry in place, or inserting it afresh if it was swept.
    /// A peer that restarted on a different port replies from the same address
    /// advertising the new port, which inserts a fresh entry rather than
    /// refreshing the old endpoint; `probe_reply_seen` recognises that too, by
    /// the probed host's name at the probed address.
    pub(super) async fn probe_stale_for_host(&self, hostname: &str) -> bool {
        let now = agentmux_common::time::now_secs_u64();
        let target = {
            let instances = self.instances.read();
            match stale_target_for_host(&instances, hostname, now) {
                Some((_, entry)) => Some(entry.address.clone()),
                None => {
                    let quiet = super::recent_peers::kept_peers();
                    best_stale_entry(quiet.iter(), hostname, now)
                        .map(|entry| entry.address.clone())
                }
            }
        };
        let Some(address) = target else {
            return false;
        };
        let before = self.probe_state.replies.lock().generation;
        if !self.directed_probe(&address, DESKTOP_DISCOVERY_PORT).await {
            return false;
        }
        let deadline = std::time::Instant::now() + PROBE_REFRESH_WAIT;
        loop {
            {
                let replies = self.probe_state.replies.lock();
                if probe_reply_seen(&replies, hostname, &address, before) {
                    return true;
                }
            }
            if std::time::Instant::now() >= deadline {
                return false;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    }
}

impl LanDiscoveryController {
    /// On a lookup miss for `agent_id`, probe the last-known address of the
    /// host that last listed it: a peer that stopped announcing may still be
    /// running and answering directed probes, and its reply refreshes its
    /// entry through the usual UDP merge path. Whether an entry was refreshed.
    pub(super) async fn probe_last_known_for_agent(&self, agent_id: &str) -> bool {
        let Some(seen) = crate::backend::lan::seen_agents::lookup(agent_id) else {
            return false;
        };
        let Some(discovery) = self.slot.read().as_ref().cloned() else {
            return false;
        };
        discovery.probe_stale_for_host(&seen.hostname).await
    }
}

impl LanDiscovery {
    /// Bind the discovery socket and run [`Self::udp_peer_loop_on`] over it. A port
    /// that is taken is tried again until it is free: the daemon before this one may
    /// still be closing its socket, or another local instance holds it.
    pub(super) async fn udp_peer_loop(self: Arc<Self>, mut cancel: oneshot::Receiver<()>) {
        crate::backend::lan::reachable::opening("the UDP peer discovery");
        let at = std::net::SocketAddr::from((Ipv4Addr::UNSPECIFIED, DESKTOP_DISCOVERY_PORT));
        let Some(socket) = bind_when_free(at, UDP_RESPONDER_RETRY, &mut cancel).await else { return };
        if let Err(e) = socket.set_broadcast(true) {
            tracing::warn!(error = %e, "UDP peer discovery: cannot enable broadcast, not starting");
            return;
        }
        let socket = Arc::new(socket);
        *self.probe_state.socket.lock() = Some(socket.clone());
        tracing::debug!(
            port = DESKTOP_DISCOVERY_PORT,
            "UDP peer discovery listening"
        );
        let targets = || probe_targets(local_broadcasts(), DESKTOP_DISCOVERY_PORT);
        self.udp_peer_loop_on(socket, targets, PROBE_INTERVAL, cancel)
            .await;
    }

    /// The loop proper, over a socket and target list the caller supplies so a
    /// test can drive two instances on loopback without the production port.
    pub(super) async fn udp_peer_loop_on(
        self: Arc<Self>,
        socket: Arc<UdpSocket>,
        targets: impl Fn() -> Vec<std::net::SocketAddr>,
        every: std::time::Duration,
        mut cancel: oneshot::Receiver<()>,
    ) {
        let own_port = socket.local_addr().map(|a| a.port()).unwrap_or(0);
        *self.probe_state.socket.lock() = Some(socket.clone());
        let probe = probe_datagram();
        let mut ticker = tokio::time::interval(every);
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        let mut buf = [0u8; 1024];
        loop {
            tokio::select! {
                _ = &mut cancel => {
                    tracing::debug!("UDP peer discovery stopping");
                    // Release the socket held for directed probes: keeping it
                    // would hold the port after shutdown, so a rebuilt daemon's
                    // bind fails and its UDP discovery never starts.
                    *self.probe_state.socket.lock() = None;
                    return;
                }
                _ = ticker.tick() => {
                    for target in targets() {
                        // An interface that is down, or a host with no route to
                        // a broadcast address, fails here; the others still go.
                        if let Err(e) = socket.send_to(&probe, target).await {
                            tracing::debug!(%target, error = %e, "UDP peer probe send failed");
                        }
                    }
                }
                result = socket.recv_from(&mut buf) => match result {
                    Ok((len, src)) => self.handle_datagram(&socket, own_port, &buf[..len], src).await,
                    Err(e) => {
                        // A persistent error (Windows reports an ICMP
                        // port-unreachable from our own earlier send as
                        // WSAECONNRESET) must not spin this loop.
                        tracing::debug!("UDP peer discovery recv_from error: {e}");
                        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
                    }
                },
            }
        }
    }

    async fn handle_datagram(
        &self,
        socket: &UdpSocket,
        own_port: u16,
        bytes: &[u8],
        src: std::net::SocketAddr,
    ) {
        // Our own broadcast comes back to our own socket on most stacks.
        let own_addrs = crate::backend::lan::listeners::cached_local_addresses();
        if src.port() == own_port && own_addrs.contains(&src.ip()) {
            return;
        }
        // A probe of another protocol version is refused plainly, and a reply of one is logged: neither is read as version 1.
        if matches!(super::probe_version::classify(bytes), super::probe_version::Probe::Other(_)) {
            super::probe_version::declined(socket, bytes, src, &self.version).await;
            return;
        }
        if super::probe_version::newer_reply(bytes, &src) {
            return;
        }
        if is_valid_probe(bytes) {
            // Same trust boundary as the 47891 responder: the reply carries
            // `auth_key`, so only a private-range source gets one.
            if !is_lan_source(&src) {
                return;
            }
            // Identity only, without the 47891 reply's `siblings`: a desktop
            // reads replies into a 1024-byte buffer, which siblings could
            // overflow, and finds a host's other channels over mDNS anyway.
            if let Ok(payload) = serde_json::to_vec(&self.build_identity_response()) {
                if let Err(e) = socket.send_to(&payload, src).await {
                    tracing::debug!(%src, error = %e, "UDP peer reply send failed");
                }
            }
            return;
        }
        let Some(peer) = parse_peer_reply(bytes, &src) else {
            return;
        };
        // Not `peer.instance_id == self.instance_id`: that id is the release
        // (`v<version>`), so every other machine on our release would have been
        // ignored. "Us" is our own address with our own port, checked below.
        let own_addr_list = [peer.address];
        if is_self_resolution(peer.port, &own_addr_list, self.port, &own_addrs) {
            return;
        }
        let now = agentmux_common::time::now_secs_u64();
        let outcome = merge_udp_peer(&mut self.instances.write(), &peer, now);
        if outcome != Merge::Dropped {
            self.probe_state.replies.lock().record(&peer);
        }
        match outcome {
            Merge::Inserted => {
                tracing::info!(
                    peer_id = %peer.instance_id,
                    address = %peer.address,
                    port = peer.port,
                    "LAN peer discovered (UDP broadcast)"
                );
                self.probe_state.answers.wake_if_twice(&self.instances.read());
                self.broadcast_instances();
            }
            Merge::Refreshed => {}
            Merge::Dropped => {
                tracing::debug!(%src, "UDP peer table full, reply ignored");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_discovery_port_that_is_held_is_taken_once_it_is_free() {
        let holder = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
        let at = holder.local_addr().unwrap();
        let (_running, mut cancel) = oneshot::channel();
        let waiting = tokio::spawn(async move { bind_when_free(at, std::time::Duration::from_millis(20), &mut cancel).await });
        tokio::time::sleep(std::time::Duration::from_millis(60)).await;
        drop(holder);
        let socket = tokio::time::timeout(std::time::Duration::from_secs(5), waiting).await.expect("taken in time").unwrap();
        assert_eq!(socket.map(|s| s.local_addr().unwrap()), Some(at));
    }

    fn src(ip: &str) -> std::net::SocketAddr {
        format!("{ip}:{DESKTOP_DISCOVERY_PORT}").parse().unwrap()
    }

    fn reply(id: &str, port: u64) -> Vec<u8> {
        serde_json::to_vec(&json!({
            "type": UDP_RESPONSE_TYPE, "v": 1, "instance_id": id, "hostname": "atrium",
            "version": "0.59.4", "port": port, "auth_key": "k-secret",
        }))
        .unwrap()
    }

    fn peer(id: &str, addr: &str, port: u16) -> UdpPeer {
        UdpPeer {
            instance_id: id.into(),
            hostname: "h".into(),
            version: "0.59.4".into(),
            channel: "stable".into(),
            os: String::new(),
            install: String::new(),
            build: String::new(),
            install_id: String::new(),
            address: addr.parse().unwrap(),
            port,
            auth_key: "k".into(),
        }
    }

    fn mdns_entry(id: &str, addr: &str, port: u16) -> LanInstance {
        LanInstance {
            instance_id: id.into(),
            hostname: "mdns-name".into(),
            version: "0.59.4".into(),
            channel: String::new(),
            os: String::new(),
            install: String::new(),
            build: String::new(),
            address: addr.into(),
            port,
            auth_key: "mdns-key".into(),
            agents: vec!["korp".into()],
            agent_status: Default::default(),
            agent_lines: Default::default(),
            agent_providers: Default::default(),
            agent_kinds: Default::default(),
            agent_accounts: Default::default(),
            agent_resets: Default::default(),
            agent_seats: Default::default(),
            first_seen: 1,
            last_seen: 1,
            last_polled_ok: 0,
            install_id: String::new(),
            other_ttl_secs: 4500,
        }
    }

    #[test]
    fn a_well_formed_reply_from_a_lan_address_is_a_peer() {
        let p = parse_peer_reply(&reply("abc", 29700), &src("10.0.0.23")).unwrap();
        assert_eq!(p.instance_id, "abc");
        assert_eq!(p.address, "10.0.0.23".parse::<IpAddr>().unwrap());
        assert_eq!(p.port, 29700);
        assert_eq!(p.auth_key, "k-secret");
    }

    #[test]
    fn the_channel_is_read_when_present_and_optional_when_not() {
        let mut v: serde_json::Value = serde_json::from_slice(&reply("abc", 29700)).unwrap();
        assert_eq!(
            parse_peer_reply(&serde_json::to_vec(&v).unwrap(), &src("10.0.0.23"))
                .unwrap()
                .channel,
            ""
        );
        v["channel"] = json!("dev-fix-lan");
        assert_eq!(
            parse_peer_reply(&serde_json::to_vec(&v).unwrap(), &src("10.0.0.23"))
                .unwrap()
                .channel,
            "dev-fix-lan"
        );
        // Oversize: dropped, the reply still counts.
        v["channel"] = json!("c".repeat(MAX_CHANNEL_LEN + 1));
        assert_eq!(
            parse_peer_reply(&serde_json::to_vec(&v).unwrap(), &src("10.0.0.23"))
                .unwrap()
                .channel,
            ""
        );
    }

    #[test]
    fn the_install_id_is_read_when_well_formed_and_optional_when_not() {
        let mut v: serde_json::Value = serde_json::from_slice(&reply("abc", 29700)).unwrap();
        let id_of = |v: &serde_json::Value| parse_peer_reply(&serde_json::to_vec(v).unwrap(), &src("10.0.0.23")).unwrap().install_id;
        assert_eq!(id_of(&v), "", "an older peer sends none");
        v["install_id"] = json!("mw3am46w5weex4a4fqrc3avnua");
        assert_eq!(id_of(&v), "mw3am46w5weex4a4fqrc3avnua");
        v["install_id"] = json!("not an id");
        assert_eq!(id_of(&v), "", "malformed: dropped, the reply still counts");
        v["install_id"] = json!(7);
        assert_eq!(id_of(&v), "");
    }

    // The platform tag (SPEC_SWARM_REMOTE_AGENTS_PLATFORM_TAG_AND_SELECTION_2026_10_03.md §3).
    #[test]
    fn the_os_is_read_when_it_is_a_plain_token_and_dropped_otherwise() {
        let mut v: serde_json::Value = serde_json::from_slice(&reply("abc", 29700)).unwrap();
        let os_of = |v: &serde_json::Value| {
            parse_peer_reply(&serde_json::to_vec(v).unwrap(), &src("10.0.0.23"))
                .unwrap()
                .os
        };
        assert_eq!(os_of(&v), "");
        for ok in ["windows", "macos", "linux"] {
            v["os"] = json!(ok);
            assert_eq!(os_of(&v), ok);
        }
        // Anything else is dropped; the reply still counts.
        for bad in ["Windows", "<b>x</b>", "../etc", "", "a-very-long-platform-name"] {
            v["os"] = json!(bad);
            assert_eq!(os_of(&v), "", "{bad:?}");
        }
        v["os"] = json!(42);
        assert_eq!(os_of(&v), "");
    }

    #[test]
    fn a_reply_without_an_os_keeps_the_known_one() {
        let mut t = HashMap::new();
        let mut with = peer("abc", "10.0.0.23", 29700);
        with.os = "macos".into();
        merge_udp_peer(&mut t, &with, 100);
        assert_eq!(t["udp:10.0.0.23:29700"].os, "macos");
        merge_udp_peer(&mut t, &peer("abc", "10.0.0.23", 29700), 200);
        assert_eq!(t["udp:10.0.0.23:29700"].os, "macos");
    }

    #[test]
    fn an_mdns_entry_with_no_os_learns_it_from_a_udp_reply() {
        let mut t = HashMap::new();
        t.insert("mdns-full".to_string(), mdns_entry("abc", "10.0.0.23", 29700));
        let mut udp = peer("abc", "10.0.0.23", 29700);
        udp.os = "linux".into();
        merge_udp_peer(&mut t, &udp, 100);
        assert_eq!(t["mdns-full"].os, "linux");
    }

    #[test]
    fn the_address_is_the_datagrams_source_never_a_claimed_one() {
        let mut v: serde_json::Value = serde_json::from_slice(&reply("abc", 29700)).unwrap();
        v["address"] = json!("10.9.9.9");
        let p = parse_peer_reply(&serde_json::to_vec(&v).unwrap(), &src("10.0.0.23")).unwrap();
        assert_eq!(p.address.to_string(), "10.0.0.23");
    }

    #[test]
    fn replies_that_are_not_trustworthy_enough_to_record_are_refused() {
        let ok = src("10.0.0.23");
        // Not from the private ranges: a public host must not seed the table.
        assert!(parse_peer_reply(&reply("abc", 29700), &src("8.8.8.8")).is_none());
        // A probe, noise, another version.
        assert!(parse_peer_reply(&probe_datagram(), &ok).is_none());
        assert!(parse_peer_reply(b"not json", &ok).is_none());
        let mut v: serde_json::Value = serde_json::from_slice(&reply("abc", 29700)).unwrap();
        v["v"] = json!(2);
        assert!(parse_peer_reply(&serde_json::to_vec(&v).unwrap(), &ok).is_none());
        // Privileged or out-of-range ports.
        assert!(parse_peer_reply(&reply("abc", 80), &ok).is_none());
        assert!(parse_peer_reply(&reply("abc", 70000), &ok).is_none());
        // Missing or empty identity or key, and oversize fields.
        assert!(parse_peer_reply(&reply("", 29700), &ok).is_none());
        for field in ["instance_id", "auth_key", "hostname", "version", "port"] {
            let mut v: serde_json::Value = serde_json::from_slice(&reply("abc", 29700)).unwrap();
            v.as_object_mut().unwrap().remove(field);
            assert!(
                parse_peer_reply(&serde_json::to_vec(&v).unwrap(), &ok).is_none(),
                "{field}"
            );
        }
        let mut v: serde_json::Value = serde_json::from_slice(&reply("abc", 29700)).unwrap();
        v["auth_key"] = json!("k".repeat(MAX_AUTH_KEY_LEN + 1));
        assert!(parse_peer_reply(&serde_json::to_vec(&v).unwrap(), &ok).is_none());
        v["auth_key"] = json!("");
        assert!(parse_peer_reply(&serde_json::to_vec(&v).unwrap(), &ok).is_none());
    }

    #[test]
    fn a_new_peer_is_recorded_under_a_udp_key_with_a_short_ttl() {
        let mut t = HashMap::new();
        assert_eq!(
            merge_udp_peer(&mut t, &peer("abc", "10.0.0.23", 29700), 100),
            Merge::Inserted
        );
        let e = &t["udp:10.0.0.23:29700"];
        assert_eq!(
            (e.last_seen, e.first_seen, e.other_ttl_secs),
            (100, 100, UDP_PEER_TTL_SECS)
        );
        assert!(e.agents.is_empty());
    }

    #[test]
    fn a_peer_mdns_already_knows_is_not_listed_twice() {
        // By address and port, whatever the TXT record says or has not said yet.
        for known in [
            mdns_entry("abc", "10.0.0.23", 29700),
            mdns_entry("", "10.0.0.23", 29700),
        ] {
            let mut t = HashMap::new();
            t.insert("agentmux-x._agentmux._tcp.local.".to_string(), known);
            assert_eq!(
                merge_udp_peer(&mut t, &peer("abc", "10.0.0.23", 29700), 500),
                Merge::Refreshed
            );
            assert_eq!(t.len(), 1, "no second entry");
            let e = &t["agentmux-x._agentmux._tcp.local."];
            assert_eq!(e.last_seen, 500, "liveness moves");
            assert_eq!(e.hostname, "mdns-name", "mDNS data is authoritative");
            assert_eq!(e.auth_key, "mdns-key");
        }
    }

    #[test]
    fn a_reply_without_a_channel_keeps_the_known_one() {
        // Codex P2 on #4241: an older build (or an oversize field) sends none.
        let mut t = HashMap::new();
        merge_udp_peer(&mut t, &peer("abc", "10.0.0.23", 29700), 100);
        assert_eq!(t["udp:10.0.0.23:29700"].channel, "stable");
        let mut no_channel = peer("abc", "10.0.0.23", 29700);
        no_channel.channel = String::new();
        merge_udp_peer(&mut t, &no_channel, 200);
        assert_eq!(t["udp:10.0.0.23:29700"].channel, "stable");
    }

    #[test]
    fn a_later_reply_updates_a_udp_entry_in_place() {
        let mut t = HashMap::new();
        merge_udp_peer(&mut t, &peer("abc", "10.0.0.23", 29700), 100);
        let mut renamed = peer("abc", "10.0.0.23", 29700);
        renamed.hostname = "atrium-renamed".into();
        assert_eq!(merge_udp_peer(&mut t, &renamed, 200), Merge::Refreshed);
        assert_eq!(t.len(), 1);
        let e = &t["udp:10.0.0.23:29700"];
        assert_eq!((e.hostname.as_str(), e.last_seen), ("atrium-renamed", 200));
    }

    /// Codex P1 on #4241: the instance id is the release (`v<version>`), so two
    /// machines on the same release send the same one. They are two peers.
    #[test]
    fn two_machines_on_the_same_release_are_two_peers() {
        let mut t = HashMap::new();
        assert_eq!(
            merge_udp_peer(&mut t, &peer("v0.59.5", "10.0.0.23", 29700), 1),
            Merge::Inserted
        );
        assert_eq!(
            merge_udp_peer(&mut t, &peer("v0.59.5", "10.0.0.180", 29700), 1),
            Merge::Inserted
        );
        assert_eq!(t.len(), 2);
        // And an mDNS entry for one of them does not swallow the other.
        t.insert(
            "mdns-a".into(),
            mdns_entry("v0.59.5", "10.0.0.23", 29700),
        );
        drop_udp_duplicates(&mut t);
        assert!(t.contains_key("udp:10.0.0.180:29700"));
        assert!(!t.contains_key("udp:10.0.0.23:29700"));
    }

    #[test]
    fn the_udp_peer_table_is_bounded() {
        let mut t = HashMap::new();
        for n in 0..MAX_UDP_PEERS {
            assert_eq!(
                merge_udp_peer(
                    &mut t,
                    &peer(
                        &format!("id{n}"),
                        &format!("10.0.{}.{}", n / 200, n % 200 + 1),
                        29700
                    ),
                    1
                ),
                Merge::Inserted
            );
        }
        assert_eq!(
            merge_udp_peer(&mut t, &peer("one-too-many", "10.1.0.1", 29700), 1),
            Merge::Dropped
        );
        // A peer already in the table still refreshes at the cap.
        assert_eq!(
            merge_udp_peer(&mut t, &peer("id0", "10.0.0.1", 29700), 2),
            Merge::Refreshed
        );
        // mDNS entries are not counted against the UDP cap.
        t.insert("mdns".into(), mdns_entry("m", "10.2.0.1", 29700));
        assert_eq!(
            t.keys().filter(|k| k.starts_with("udp:")).count(),
            MAX_UDP_PEERS
        );
    }

    #[test]
    fn an_mdns_resolution_after_the_udp_one_replaces_it() {
        let mut t = HashMap::new();
        merge_udp_peer(&mut t, &peer("abc", "10.0.0.23", 29700), 100);
        merge_udp_peer(&mut t, &peer("other", "10.0.0.40", 29700), 100);
        t.insert(
            "agentmux-x._agentmux._tcp.local.".to_string(),
            mdns_entry("abc", "10.0.0.23", 29700),
        );
        drop_udp_duplicates(&mut t);
        assert!(!t.contains_key("udp:10.0.0.23:29700"));
        assert!(
            t.contains_key("udp:10.0.0.40:29700"),
            "an unrelated UDP peer stays"
        );
        assert!(t.contains_key("agentmux-x._agentmux._tcp.local."));
    }

    #[test]
    fn probes_go_to_the_limited_and_every_directed_broadcast_once() {
        let t = probe_targets(
            [
                "192.168.1.255".parse().unwrap(),
                "172.17.31.255".parse().unwrap(),
                "192.168.1.255".parse().unwrap(),
                "127.255.255.255".parse().unwrap(),
            ],
            DESKTOP_DISCOVERY_PORT,
        );
        let t: Vec<String> = t.iter().map(|a| a.to_string()).collect();
        assert_eq!(
            t,
            [
                "172.17.31.255:29700",
                "192.168.1.255:29700",
                "255.255.255.255:29700"
            ]
        );
        // No interface at all still probes the limited broadcast.
        assert_eq!(probe_targets([], 29700).len(), 1);
    }

    #[test]
    fn the_probe_is_one_every_responder_already_accepts() {
        assert!(is_valid_probe(&probe_datagram()));
    }

    #[test]
    fn the_desktop_port_is_in_the_fixed_block() {
        assert!(crate::backend::lan::ports::LAN_PORT_RANGE.contains(&DESKTOP_DISCOVERY_PORT));
        assert!(
            DESKTOP_DISCOVERY_PORT < 32768,
            "below every OS's ephemeral range"
        );
    }

    /// A `LanDiscovery` with no mDNS daemon and none of `start()`'s
    /// registration or tasks, as `handle_event_tests` builds one.
    fn instance(id: &str, host: &str, port: u16, key: &str) -> Arc<LanDiscovery> {
        Arc::new(LanDiscovery {
            daemon: None,
            instances: Arc::new(RwLock::new(HashMap::new())),
            instance_id: id.to_string(),
            event_bus: Arc::new(crate::backend::eventbus::EventBus::new()),
            service_fullname: String::new(),
            auth_key: key.to_string(),
            hostname: host.to_string(),
            version: "0.59.4".to_string(),
            port,
            udp_cancel: Mutex::new(None),
            udp_peer_cancel: Mutex::new(None),
            agent_names_cancel: Mutex::new(None),
            instance_record_cancel: Mutex::new(None),
            instances_dir: None,
            instance_record_live: Mutex::new(false),
            announced_v4: Arc::new(Mutex::new(BTreeSet::new())),
            monitored: true,
            started_at: std::time::Instant::now(),
            probe_state: Arc::new(ProbeState::default()),
        })
    }

    /// The whole route, with mDNS out of the picture: two instances probe each
    /// other over loopback sockets and each ends up with exactly one entry for
    /// the other, carrying what it advertised.
    #[tokio::test]
    async fn two_instances_find_each_other_by_probe_alone() {
        let a = instance("id-a", "host-a", 55001, "key-a");
        let b = instance("id-b", "host-b", 55002, "key-b");
        let sa = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let sb = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let (addr_a, addr_b) = (sa.local_addr().unwrap(), sb.local_addr().unwrap());
        let (cancel_a, rx_a) = oneshot::channel();
        let (cancel_b, rx_b) = oneshot::channel();
        let every = std::time::Duration::from_millis(50);
        // Each also probes its own address, as a real broadcast comes back to the
        // sender's own socket.
        tokio::spawn(
            a.clone()
                .udp_peer_loop_on(Arc::new(sa), move || vec![addr_b, addr_a], every, rx_a),
        );
        tokio::spawn(
            b.clone()
                .udp_peer_loop_on(Arc::new(sb), move || vec![addr_a, addr_b], every, rx_b),
        );

        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        let (seen_by_a, seen_by_b) = loop {
            let (x, y) = (a.get_instances(), b.get_instances());
            if (!x.is_empty() && !y.is_empty()) || std::time::Instant::now() > deadline {
                break (x, y);
            }
            tokio::time::sleep(std::time::Duration::from_millis(25)).await;
        };
        let _ = (cancel_a.send(()), cancel_b.send(()));

        assert_eq!(seen_by_a.len(), 1, "a sees b once: {seen_by_a:?}");
        assert_eq!(seen_by_b.len(), 1, "b sees a once: {seen_by_b:?}");
        let b_as_seen = &seen_by_a[0];
        assert_eq!(
            (
                b_as_seen.instance_id.as_str(),
                b_as_seen.hostname.as_str(),
                b_as_seen.port,
                b_as_seen.auth_key.as_str()
            ),
            ("id-b", "host-b", 55002, "key-b")
        );
        assert_eq!(
            b_as_seen.address, "127.0.0.1",
            "the address is the datagram's source"
        );
        assert_eq!(seen_by_b[0].instance_id, "id-a");
        // Neither listed itself, which its own broadcast would have caused.
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
        assert!(
            a.get_instances().iter().all(|i| i.instance_id != "id-a"),
            "a listed itself"
        );
        assert!(
            b.get_instances().iter().all(|i| i.instance_id != "id-b"),
            "b listed itself"
        );
    }

    /// "Us" is our own address serving our own port, not our instance id: that
    /// id is the release, shared by every machine on it (Codex P1 on #4241).
    #[tokio::test]
    async fn a_machine_on_our_release_is_a_peer_and_our_own_address_is_us() {
        let a = instance("v0.59.5", "host-a", 55001, "key-a");
        let socket = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let own_port = socket.local_addr().unwrap().port();
        // Same instance id as ours (the release), from another machine: a peer.
        let from: std::net::SocketAddr = "10.0.0.77:29700".parse().unwrap();
        a.handle_datagram(&socket, own_port, &reply("v0.59.5", 29799), from)
            .await;
        assert_eq!(
            a.get_instances().len(),
            1,
            "another machine on our release is not us"
        );
        // Our own address serving our own port: us, never a peer.
        if let Some(own) = crate::backend::lan::listeners::cached_local_addresses()
            .iter()
            .find(|ip| ip.is_ipv4() && !ip.is_loopback())
        {
            let from_self = std::net::SocketAddr::new(*own, 29700);
            a.handle_datagram(&socket, own_port, &reply("v0.59.5", 55001), from_self)
                .await;
            assert_eq!(a.get_instances().len(), 1, "our own address and port is us");
        }
    }

    /// A UDP peer is listed for the staleness floor after its last reply and not
    /// a second longer, whatever `other_ttl_secs` says (ReAgent P2 on #4230: the
    /// constant used to claim 120 s while the floor made it 300).
    #[tokio::test]
    async fn a_udp_peer_is_listed_for_exactly_the_staleness_floor() {
        let a = instance("id-a", "host-a", 55001, "key-a");
        let now = agentmux_common::time::now_secs_u64();
        let floor = LAN_PEER_STALE_TIMEOUT_FLOOR_SECS;
        assert_eq!(
            u64::from(UDP_PEER_TTL_SECS),
            floor,
            "the constant states the real lifetime"
        );
        for (age, listed) in [(0, true), (floor - 5, true), (floor + 5, false)] {
            merge_udp_peer(
                &mut a.instances.write(),
                &peer("abc", "10.0.0.23", 29700),
                now - age,
            );
            assert_eq!(a.get_instances().len(), usize::from(listed), "age {age}s");
            a.instances.write().clear();
        }
    }

    /// A peer that restarts keeps its address and port and gets a new instance
    /// id (ReAgent P2 on #4230): the entry follows it, re-keyed, so id-based
    /// dedup compares against the live id and not a stale one.
    #[test]
    fn a_restarted_peer_keeps_one_entry_under_its_new_id() {
        let mut t = HashMap::new();
        merge_udp_peer(&mut t, &peer("v0.59.4", "10.0.0.23", 29700), 100);
        assert_eq!(
            merge_udp_peer(&mut t, &peer("v0.59.5", "10.0.0.23", 29700), 200),
            Merge::Refreshed
        );
        assert_eq!(t.len(), 1, "{:?}", t.keys().collect::<Vec<_>>());
        let e = &t["udp:10.0.0.23:29700"];
        assert_eq!(
            (e.instance_id.as_str(), e.first_seen, e.last_seen),
            ("v0.59.5", 100, 200)
        );
    }

    #[test]
    fn a_probe_on_a_miss_targets_the_best_stale_address_of_the_host_that_last_listed_the_agent() {
        let now = agentmux_common::time::now_secs_u64();
        let mut stale_v6 = mdns_entry("b", LINK_LOCAL_V6_FOR_TEST, 29700);
        stale_v6.hostname = "HostB".into();
        stale_v6.last_seen = now - 5000;
        let mut stale_v4 = mdns_entry("b", "10.0.0.23", 29700);
        stale_v4.hostname = "hostb".into();
        stale_v4.last_seen = now - 9000;
        let mut fresh = mdns_entry("b", "10.0.0.24", 29700);
        fresh.hostname = "hostb".into();
        fresh.last_seen = now;
        let mut elsewhere = mdns_entry("c", "10.0.0.28", 29700);
        elsewhere.hostname = "otherhost".into();
        elsewhere.last_seen = now - 9000;
        let mut table = HashMap::new();
        table.insert("v6".to_string(), stale_v6);
        table.insert("v4".to_string(), stale_v4);
        table.insert("fresh".to_string(), fresh);
        table.insert("elsewhere".to_string(), elsewhere);
        let (key, entry) = stale_target_for_host(&table, "HOSTB", now).unwrap();
        assert_eq!(key, "v4", "routable IPv4 beats link-local, and a fresh entry is not probed");
        assert_eq!(entry.address, "10.0.0.23");
        assert!(stale_target_for_host(&table, "nosuchhost", now).is_none());
    }

    /// Once the periodic sweep has taken a stale entry out of the live table
    /// into the quiet-peer cache, its last address is still found there.
    #[test]
    fn a_swept_peers_last_address_is_still_a_probe_target_from_the_quiet_cache() {
        let now = agentmux_common::time::now_secs_u64();
        let mut swept = mdns_entry("b", "10.0.0.23", 29700);
        swept.hostname = "hostb".into();
        swept.last_seen = now - 9000;
        let mut fresh = mdns_entry("b", "10.0.0.24", 29700);
        fresh.hostname = "hostb".into();
        fresh.last_seen = now;
        let quiet = vec![swept, fresh];
        let found = best_stale_entry(quiet.iter(), "hostb", now).unwrap();
        assert_eq!(found.address, "10.0.0.23");
        assert!(best_stale_entry(quiet.iter(), "otherhost", now).is_none());
    }

    /// A probe reply counts when it refreshes the probed endpoint, and also
    /// when the peer restarted on a new port so the reply inserted a fresh
    /// entry for the same host at the probed address — but not when the
    /// address now answers as a different host.
    #[test]
    fn a_probe_reply_is_recognised_at_the_probed_endpoint_and_at_a_changed_port() {
        for port in [29700, 29701] {
            let mut replies = ProbeReplies::default();
            let before = replies.generation;
            let mut reply = peer("id", "10.0.0.23", port);
            reply.hostname = "HostB".into();
            replies.record(&reply);
            assert!(probe_reply_seen(&replies, "hostb", "10.0.0.23", before));
            assert!(!probe_reply_seen(&replies, "otherhost", "10.0.0.23", before));
            assert!(!probe_reply_seen(&replies, "hostb", "10.0.0.24", before));
        }
    }

    #[test]
    fn an_unchanged_sibling_is_not_a_reply_but_a_same_second_update_is() {
        let mut table = HashMap::new();
        let mut replies = ProbeReplies::default();
        let mut sibling = peer("sibling", "10.0.0.23", 29701);
        sibling.hostname = "hostb".into();
        merge_udp_peer(&mut table, &sibling, 200);
        replies.record(&sibling);
        let before = replies.generation;
        assert!(!probe_reply_seen(&replies, "hostb", "10.0.0.23", before));
        merge_udp_peer(&mut table, &sibling, 200);
        assert!(!probe_reply_seen(&replies, "hostb", "10.0.0.23", before));
        replies.record(&sibling);
        assert!(probe_reply_seen(&replies, "hostb", "10.0.0.23", before));
        assert_eq!(table.values().next().unwrap().last_seen, 200);
    }

    #[test]
    fn reply_history_is_bounded_and_keeps_the_latest_endpoint_update() {
        let mut replies = ProbeReplies::default();
        for offset in 0..=MAX_UDP_PEERS {
            replies.record(&peer("id", "10.0.0.23", 29700 + offset as u16));
        }
        assert_eq!(replies.endpoints.len(), MAX_UDP_PEERS);
        assert!(!replies.endpoints.contains_key(&("10.0.0.23".into(), 29700)));
        let before = replies.generation;
        replies.record(&peer("id", "10.0.0.23", 29701));
        assert_eq!(replies.endpoints.len(), MAX_UDP_PEERS);
        assert!(replies.endpoints[&("10.0.0.23".into(), 29701)].0 > before);
    }

    const LINK_LOCAL_V6_FOR_TEST: &str = "fe80::1";

    /// A stale entry whose peer is still running: a directed probe to its last
    /// address gets the usual identity reply, the merge path refreshes the
    /// entry, and a second probe inside the rate limit sends nothing.
    #[tokio::test]
    async fn a_directed_probe_refreshes_a_stale_entry_and_is_rate_limited() {
        let a = instance("id-a", "host-a", 55001, "key-a");
        let b = instance("id-b", "host-b", 55002, "key-b");
        let sa = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let sb = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let addr_b = sb.local_addr().unwrap();
        let (cancel_a, rx_a) = oneshot::channel();
        let (cancel_b, rx_b) = oneshot::channel();
        let never = std::time::Duration::from_secs(3600);
        tokio::spawn(a.clone().udp_peer_loop_on(Arc::new(sa), || Vec::new(), never, rx_a));
        tokio::spawn(b.clone().udp_peer_loop_on(Arc::new(sb), || Vec::new(), never, rx_b));

        let now = agentmux_common::time::now_secs_u64();
        let mut stale = mdns_entry("id-b", "127.0.0.1", 55002);
        stale.hostname = "host-b".into();
        stale.last_seen = now - 5000;
        a.instances
            .write()
            .insert("agentmux-host-b-55002._agentmux._tcp.local.".to_string(), stale);
        assert!(a.get_all_instances().is_empty(), "stale: not listed");
        // The spawned loop stores its socket when it first runs; wait for that
        // before probing, or the probe finds no socket yet.
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while a.probe_state.socket.lock().is_none() && std::time::Instant::now() < deadline {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        assert!(a.probe_state.socket.lock().is_some());

        let before = a.probe_state.replies.lock().generation;
        assert!(a.directed_probe("127.0.0.1", addr_b.port()).await, "first probe sent");
        assert!(!a.directed_probe("127.0.0.1", addr_b.port()).await, "rate-limited");

        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        loop {
            if !a.get_all_instances().is_empty() || std::time::Instant::now() > deadline {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(25)).await;
        }
        let _ = (cancel_a.send(()), cancel_b.send(()));
        let listed = a.get_all_instances();
        assert_eq!(listed.len(), 1, "the reply refreshed the stale entry: {listed:?}");
        assert_eq!(listed[0].hostname, "host-b");
        assert!(probe_reply_seen(&a.probe_state.replies.lock(), "host-b", "127.0.0.1", before));
    }

    /// When the loop ends the held socket is released, so the port is free for
    /// a rebuilt daemon to bind and a probe on the stopped instance sends nothing.
    #[tokio::test]
    async fn the_probe_socket_is_released_when_the_loop_ends() {
        let a = instance("id-a", "host-a", 55001, "key-a");
        let socket = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let (cancel, rx) = oneshot::channel();
        tokio::spawn(
            a.clone()
                .udp_peer_loop_on(Arc::new(socket), || Vec::new(), std::time::Duration::from_secs(3600), rx),
        );
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while a.probe_state.socket.lock().is_none() && std::time::Instant::now() < deadline {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        assert!(a.probe_state.socket.lock().is_some(), "the loop holds its socket for directed probes");
        let _ = cancel.send(());
        while a.probe_state.socket.lock().is_some() && std::time::Instant::now() < deadline {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        assert!(a.probe_state.socket.lock().is_none(), "released on cancel");
        assert!(!a.directed_probe("127.0.0.1", DESKTOP_DISCOVERY_PORT).await, "a stopped instance probes nothing");
    }
}
