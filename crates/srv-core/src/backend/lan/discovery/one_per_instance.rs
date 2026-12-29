// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! One entry per running instance in the peer list.
//!
//! An instance can be found more than once: mDNS may resolve the same machine under two service
//! names (an IPv4 record and an IPv6 link-local one). The two entries then share a host name, a
//! channel, a port and the peer's `lan_key`, and differ in the address (and in whether this
//! machine has managed to poll it). Listed twice, a host named in a remote operation fits "more
//! than one instance" and the Swarm shows the machine twice.
//!
//! An address and port serve one instance at a time, so two entries at the same address and port
//! are one instance too, whatever else they say: the one left behind by a peer that came back
//! under a new key or version is the old word, and the entry this machine can still reach wins.
//!
//! The entries stay in the store, so when the preferred address goes stale the other one is what
//! is left and takes over: this only chooses which one to show. Anything that reaches out to find
//! an agent asks every address (`get_all_instances`), so a lookup does not depend on the choice.

use std::net::IpAddr;

use super::{peer_staleness_window_secs, LanDiscovery, LanDiscoveryController, LanInstance};

impl LanDiscovery {
    /// Every live entry, an instance found at two addresses once for each: what to match an
    /// incoming connection's source address against, which may be either. Anything that lists or
    /// targets peers reads `get_instances` (each instance once) instead.
    pub fn get_all_instances(&self) -> Vec<LanInstance> {
        let now = agentmux_common::time::now_secs_u64();
        let entries: Vec<(String, LanInstance)> =
            self.instances.read().iter().map(|(k, v)| (k.clone(), v.clone())).collect();
        let mut fresh = Vec::new();
        let mut newly_stale: Vec<(String, String, u64, u64)> = Vec::new();
        {
            let mut logged = self.probe_state.stale_logged.lock();
            logged.retain(|key| entries.iter().any(|(k, _)| k == key));
            for (key, inst) in &entries {
                let age = now.saturating_sub(inst.last_seen);
                let window = peer_staleness_window_secs(inst.other_ttl_secs);
                if age <= window {
                    logged.remove(key);
                    fresh.push(inst.clone());
                } else if logged.insert(key.clone()) {
                    newly_stale.push((inst.hostname.clone(), inst.address.clone(), age, window));
                }
            }
        }
        for (hostname, address, age_secs, window_secs) in newly_stale {
            tracing::info!(
                hostname, address, age_secs, window_secs,
                "LAN peer went stale: no announcement within its TTL"
            );
        }
        fresh
    }
}

impl LanDiscoveryController {
    #[cfg(any(test, feature = "test-support"))]
    pub fn seed_peers_for_test(&self, peers: Vec<LanInstance>) {
        *self.peers_for_test.lock().unwrap_or_else(|e| e.into_inner()) = peers;
    }

    /// [`LanDiscovery::get_all_instances`], empty when discovery is not running.
    pub fn get_all_instances(&self) -> Vec<LanInstance> {
        #[cfg(any(test, feature = "test-support"))]
        {
            let seeded = self.peers_for_test.lock().unwrap_or_else(|e| e.into_inner()).clone();
            if !seeded.is_empty() {
                return seeded;
            }
        }
        self.slot.read().as_ref().map(|d| d.get_all_instances()).unwrap_or_default()
    }

    /// Read the current peer list, each instance once. Returns empty when the daemon is not
    /// running (discovery disabled or start failed).
    pub fn get_instances(&self) -> Vec<LanInstance> {
        #[cfg(any(test, feature = "test-support"))]
        {
            let seeded = self.peers_for_test.lock().unwrap_or_else(|e| e.into_inner()).clone();
            if !seeded.is_empty() {
                return one_per_instance(seeded);
            }
        }
        self.slot.read().as_ref().map(|d| d.get_instances()).unwrap_or_default()
    }
}

/// How good an address is to reach a peer on: a routable IPv4 address first, then a routable IPv6
/// one, then a link-local one (it needs the right interface to be reachable at all), then an
/// address that does not parse.
pub(super) fn address_rank(address: &str) -> u8 {
    match address.parse::<IpAddr>() {
        Ok(IpAddr::V4(a)) if a.is_link_local() => 2,
        Ok(IpAddr::V4(_)) => 0,
        Ok(IpAddr::V6(a)) if (a.segments()[0] & 0xffc0) == 0xfe80 => 2,
        Ok(IpAddr::V6(_)) => 1,
        Err(_) => 3,
    }
}

/// The address to record for a peer after a resolution that carried `new`: a resolution can carry only
/// one interface's address (the peer announces on each interface with that interface's own address), so
/// a link-local IPv6 one must not replace a routable address already known. Only that case is kept: a
/// link-local IPv6 literal carries no interface, so it cannot be reached anyway, while any other new
/// address (even a lower-ranked IPv4 one, after the peer lost its old address) is the peer's current one.
pub(super) fn keep_better_address(current: &str, new: String) -> String {
    let link_local_v6 = matches!(new.parse::<IpAddr>(), Ok(IpAddr::V6(a)) if (a.segments()[0] & 0xffc0) == 0xfe80);
    if link_local_v6 && address_rank(current) < 2 {
        current.to_string()
    } else {
        new
    }
}

/// `http://host:port` for a peer. An IPv6 literal goes in brackets: `http://fe80::1:29700` is not a URL,
/// and every request to such a peer failed with "builder error" before it left this machine.
pub fn peer_base_url(address: &str, port: u16) -> String {
    if address.contains(':') && !address.starts_with('[') {
        format!("http://[{address}]:{port}")
    } else {
        format!("http://{address}:{port}")
    }
}

/// Whether two entries are the same running instance: the same address and port (one instance
/// serves there), or the same host name, channel and port with the same `lan_key` (one machine
/// found at two addresses). An entry with no key says nothing about who it is, so it is never merged
/// by key.
fn same_instance(a: &LanInstance, b: &LanInstance) -> bool {
    same_endpoint(a, b)
        || same_install(a, b)
        || (!a.auth_key.is_empty()
            && a.auth_key == b.auth_key
            && a.port == b.port
            && a.hostname.trim().eq_ignore_ascii_case(b.hostname.trim())
            && a.channel.eq_ignore_ascii_case(&b.channel))
}

/// Whether two entries are one install's one channel on one machine, which runs once at a time: the same `install_id`
/// (the WAN identity an install keeps across upgrades), host name and channel. After an upgrade the old release's entry
/// stays in the table until its record expires, next to the new release's, under another port and key: they are one
/// instance, and the newer release is the one that is running. An entry that does not advertise an `install_id` (a peer
/// from before it was advertised) says nothing about which install it is, so it is never merged this way.
pub(super) fn same_install(a: &LanInstance, b: &LanInstance) -> bool {
    !a.install_id.is_empty()
        && a.install_id == b.install_id
        && a.hostname.trim().eq_ignore_ascii_case(b.hostname.trim())
        && a.channel.eq_ignore_ascii_case(&b.channel)
}

/// The numbers of a version text (`0.60.63`, `v0.60.63`), in order; what is not a number is not read.
fn version_numbers(version: &str) -> Vec<u64> {
    version.split(|c: char| !c.is_ascii_digit()).filter(|n| !n.is_empty()).filter_map(|n| n.parse().ok()).collect()
}

/// Which of two entries of one install is the newer release: the later version, then, for two ports of one version,
/// the one heard from later, and of two heard from as late, the one first heard from later. (Not the first of these
/// alone: a peer can go back to a port it used before, whose entry is still here with its old first hearing.)
/// `Equal` when neither is, or when both are one release at two addresses.
fn newer_release(a: &LanInstance, b: &LanInstance) -> std::cmp::Ordering {
    let by_version = version_numbers(&a.version).cmp(&version_numbers(&b.version));
    if by_version.is_ne() || a.port == b.port {
        return by_version;
    }
    (a.last_seen, a.first_seen).cmp(&(b.last_seen, b.first_seen))
}

fn same_endpoint(a: &LanInstance, b: &LanInstance) -> bool {
    !a.address.is_empty() && a.address == b.address && a.port == b.port
}

/// Whether `a` is a better entry to show than `b` for the same instance: one this machine has
/// reached (polled OK) over one it never has, then the better address, then the one polled most
/// recently, then the one heard from most recently.
fn better(a: &LanInstance, b: &LanInstance) -> bool {
    // One install's two releases (an upgrade left the old entry behind): the newer one, reached or not, since the old one
    // no longer runs. Two addresses of one release are told apart below.
    if same_install(a, b) && !same_endpoint(a, b) {
        match newer_release(a, b) {
            std::cmp::Ordering::Greater => return true,
            std::cmp::Ordering::Less => return false,
            std::cmp::Ordering::Equal => {}
        }
    }
    let key = |p: &LanInstance| (p.last_polled_ok == 0, address_rank(&p.address), std::cmp::Reverse(p.last_polled_ok), std::cmp::Reverse(p.last_seen));
    key(a) < key(b)
}

/// The facts about a machine that an entry with blank TXT data lacks: its host name, channel and operating
/// system. They belong to the machine at an address, not to a release, so an entry that replaces another at
/// the same address and port keeps what the old one knew. The version, build and key are the release's and
/// the install's, and are never copied: a newer entry's blank is the peer's word, not a gap.
fn keep_known_machine(winner: &mut LanInstance, from: &LanInstance) {
    if winner.hostname.trim().is_empty() {
        winner.hostname = from.hostname.clone();
    }
    if winner.channel.is_empty() {
        winner.channel = from.channel.clone();
    }
    if winner.os.is_empty() {
        winner.os = from.os.clone();
    }
}

/// Removes from the table every entry that another entry at the same address and port has replaced: one this
/// machine last reached before the other was reached, so a stale entry is not kept alive by the probe answers
/// its successor's address gets. An entry never reached is never removed (a peer that has just come back is
/// new until its first poll), and neither is one reached as lately as the newest. Whether anything was removed.
pub(super) fn drop_superseded(instances: &mut std::collections::HashMap<String, LanInstance>) -> bool {
    let mut newest: std::collections::HashMap<(String, u16), u64> = std::collections::HashMap::new();
    for inst in instances.values().filter(|i| !i.address.is_empty()) {
        let at = newest.entry((inst.address.clone(), inst.port)).or_default();
        *at = (*at).max(inst.last_polled_ok);
    }
    // What a replaced entry knew about the machine: a replacement that came with blank TXT data keeps the host name,
    // so a host named in a remote operation still resolves. The most recently heard from entry with a name is the one read.
    let mut known: std::collections::HashMap<(String, u16), LanInstance> = std::collections::HashMap::new();
    for inst in instances.values().filter(|i| !i.address.is_empty() && !i.hostname.trim().is_empty()) {
        let slot = known.entry((inst.address.clone(), inst.port)).or_insert_with(|| inst.clone());
        if inst.last_seen > slot.last_seen {
            *slot = inst.clone();
        }
    }
    let before = instances.len();
    instances.retain(|_, i| i.last_polled_ok == 0 || i.address.is_empty() || i.last_polled_ok >= newest[&(i.address.clone(), i.port)]);
    for inst in instances.values_mut().filter(|i| !i.address.is_empty()) {
        if let Some(old) = known.get(&(inst.address.clone(), inst.port)) {
            keep_known_machine(inst, old);
        }
    }
    instances.len() != before
}

/// `peers` with each running instance once, in the order its first entry was listed.
pub fn one_per_instance(peers: Vec<LanInstance>) -> Vec<LanInstance> {
    let mut out: Vec<LanInstance> = Vec::with_capacity(peers.len());
    for peer in peers {
        match out.iter().position(|kept| same_instance(kept, &peer)) {
            Some(i) if better(&peer, &out[i]) => {
                let mut winner = peer;
                if same_endpoint(&winner, &out[i]) {
                    keep_known_machine(&mut winner, &out[i]);
                }
                out[i] = winner;
            }
            Some(i) => {
                if same_endpoint(&out[i], &peer) {
                    let mut winner = out[i].clone();
                    keep_known_machine(&mut winner, &peer);
                    out[i] = winner;
                }
            }
            None => out.push(peer),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::super::LanDiscovery;
    use super::*;

    fn peer(address: &str, polled: u64, seen: u64) -> LanInstance {
        LanInstance {
            instance_id: "v0.60.9".into(),
            hostname: "chamber".into(),
            version: "0.60.9".into(),
            channel: "local-main-aaaaaa-00000000".into(),
            os: "linux".into(),
            install: String::new(),
            build: String::new(),
            address: address.into(),
            port: 29700,
            auth_key: "chamber-key".into(),
            agents: Vec::new(),
            agent_status: Default::default(),
            agent_lines: Default::default(),
            agent_providers: Default::default(),
            agent_kinds: Default::default(),
            agent_accounts: Default::default(),
            agent_resets: Default::default(),
            agent_seats: Default::default(),
            first_seen: 0,
            last_seen: seen,
            last_polled_ok: polled,
            install_id: String::new(),
            other_ttl_secs: 4500,
        }
    }

    /// A `LanDiscovery` with an idle mDNS daemon and no tasks, holding the given peers.
    fn discovery_with(peers: Vec<(&str, LanInstance)>) -> LanDiscovery {
        let discovery = LanDiscovery {
            daemon: mdns_sd::ServiceDaemon::new().expect("daemon construction (no register/browse)"),
            instances: std::sync::Arc::new(parking_lot::RwLock::new(std::collections::HashMap::new())),
            instance_id: "self-id".to_string(),
            event_bus: std::sync::Arc::new(crate::backend::eventbus::EventBus::new()),
            service_fullname: String::new(),
            auth_key: String::new(),
            hostname: String::new(),
            version: String::new(),
            port: 56024,
            udp_cancel: parking_lot::Mutex::new(None),
            udp_peer_cancel: parking_lot::Mutex::new(None),
            agent_names_cancel: parking_lot::Mutex::new(None),
            instance_record_cancel: parking_lot::Mutex::new(None),
            instances_dir: None,
            instance_record_live: parking_lot::Mutex::new(false),
            announced_v4: std::sync::Arc::new(parking_lot::Mutex::new(std::collections::BTreeSet::new())),
            monitored: true,
            started_at: std::time::Instant::now(),
            probe_state: std::sync::Arc::new(super::super::udp_peers::ProbeState::default()),
        };
        for (name, peer) in peers {
            discovery.instances.write().insert(name.to_string(), peer);
        }
        discovery
    }

    #[test]
    fn the_peer_list_has_each_machine_once_and_the_other_address_takes_over_when_the_first_goes_stale() {
        let now = agentmux_common::time::now_secs_u64();
        let discovery = discovery_with(vec![
            ("host-v6._agentmux._tcp.local.", peer(LINK_LOCAL_V6, 0, now)),
            ("host-v4._agentmux._tcp.local.", peer(V4, now, now)),
        ]);
        let listed = discovery.get_instances();
        assert_eq!(listed.len(), 1, "one machine, one entry: {listed:?}");
        assert_eq!(listed[0].address, V4);
        // Matching a connection's source address still sees both.
        let mut all: Vec<String> = discovery.get_all_instances().into_iter().map(|p| p.address).collect();
        all.sort();
        assert_eq!(all, [V4, LINK_LOCAL_V6]);

        // The routable entry goes quiet past its TTL: the link-local one is what is left.
        discovery.instances.write().get_mut("host-v4._agentmux._tcp.local.").unwrap().last_seen = 0;
        let left = discovery.get_instances();
        assert_eq!(left.len(), 1);
        assert_eq!(left[0].address, LINK_LOCAL_V6);
    }

    const V4: &str = "198.51.100.25";
    const LINK_LOCAL_V6: &str = "fe80::1";

    #[test]
    fn a_peer_is_logged_stale_once_per_crossing_and_again_after_it_is_heard_from() {
        let now = agentmux_common::time::now_secs_u64();
        let key = "host-v4._agentmux._tcp.local.";
        let discovery = discovery_with(vec![(key, peer(V4, now, now - 5000))]);
        // Past its 4500s window: not listed, and the crossing is recorded once.
        assert!(discovery.get_all_instances().is_empty());
        assert!(discovery.get_all_instances().is_empty());
        {
            let logged = discovery.probe_state.stale_logged.lock();
            assert_eq!(logged.len(), 1, "one crossing, one record: {logged:?}");
            assert!(logged.contains(key));
        }
        // Heard from again: the record clears, so the next crossing records (and logs) again.
        discovery.instances.write().get_mut(key).unwrap().last_seen = now;
        assert_eq!(discovery.get_all_instances().len(), 1);
        assert!(discovery.probe_state.stale_logged.lock().is_empty());
        discovery.instances.write().get_mut(key).unwrap().last_seen = now - 5000;
        assert!(discovery.get_all_instances().is_empty());
        assert_eq!(discovery.probe_state.stale_logged.lock().len(), 1);
    }

    #[test]
    fn one_machine_found_at_an_ipv4_and_a_link_local_address_is_listed_once_at_the_ipv4_one() {
        // As one host listed another: the same channel, port and key; the link-local entry
        // never polled, and listed first.
        let listed = one_per_instance(vec![peer(LINK_LOCAL_V6, 0, 1793535714), peer(V4, 1793535744, 1793535744)]);
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].address, V4);

        let other_order = one_per_instance(vec![peer(V4, 1793535744, 1793535744), peer(LINK_LOCAL_V6, 0, 1793535714)]);
        assert_eq!(other_order.len(), 1);
        assert_eq!(other_order[0].address, V4);
    }

    #[test]
    fn the_other_address_is_what_is_left_when_the_preferred_one_is_gone() {
        let listed = one_per_instance(vec![peer(LINK_LOCAL_V6, 0, 1793535714)]);
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].address, LINK_LOCAL_V6);
    }

    #[test]
    fn among_addresses_that_were_reached_or_that_were_not_the_routable_one_wins() {
        let both_polled = one_per_instance(vec![peer(V4, 5, 5), peer(LINK_LOCAL_V6, 99, 99)]);
        assert_eq!(both_polled[0].address, V4);
        let neither = one_per_instance(vec![peer(LINK_LOCAL_V6, 0, 99), peer(V4, 0, 5)]);
        assert_eq!(neither[0].address, V4);
        let global_v6 = one_per_instance(vec![peer(LINK_LOCAL_V6, 99, 99), peer("2001:db8::1", 5, 5)]);
        assert_eq!(global_v6[0].address, "2001:db8::1", "a routable IPv6 address beats a link-local one");
        let v4_over_v6 = one_per_instance(vec![peer("2001:db8::1", 99, 99), peer(V4, 5, 5)]);
        assert_eq!(v4_over_v6[0].address, V4, "IPv4 beats IPv6");
    }

    #[test]
    fn an_address_that_was_reached_beats_one_that_never_was() {
        // The routable IPv4 entry never answered; the link-local one did.
        let listed = one_per_instance(vec![peer(V4, 0, 99), peer(LINK_LOCAL_V6, 5, 5)]);
        assert_eq!(listed[0].address, LINK_LOCAL_V6);
    }

    #[test]
    fn with_equal_addresses_the_one_polled_or_heard_from_last_wins() {
        let listed = one_per_instance(vec![peer("198.51.100.10", 10, 10), peer("198.51.100.11", 20, 5)]);
        assert_eq!(listed[0].address, "198.51.100.11", "the more recently polled");
        let heard = one_per_instance(vec![peer("198.51.100.10", 10, 10), peer("198.51.100.11", 10, 30)]);
        assert_eq!(heard[0].address, "198.51.100.11", "the more recently heard from");
    }

    /// After an upgrade the old release's entry sits next to the new one's (another port and key) until its record
    /// expires: one install of one channel runs once, so the newer release is the instance and the old one is not shown (#49542).
    #[test]
    fn an_upgraded_install_is_one_instance_and_the_newer_release_is_the_one_shown() {
        let mut old = peer(V4, 1_793_800_000, 1_793_800_000);
        old.install_id = "inst-1".into();
        old.version = "0.60.62".into();
        old.port = 29702;
        old.auth_key = "old-key".into();
        old.first_seen = 100;
        let mut new = peer(V4, 0, 1_793_800_900);
        new.install_id = "inst-1".into();
        new.version = "0.60.63".into();
        new.port = 29700;
        new.auth_key = "new-key".into();
        new.first_seen = 900;
        for order in [vec![old.clone(), new.clone()], vec![new.clone(), old.clone()]] {
            let listed = one_per_instance(order);
            assert_eq!(listed.len(), 1, "{listed:?}");
            assert_eq!((listed[0].version.as_str(), listed[0].port), ("0.60.63", 29700), "the new release, though the old one was reached");
        }
        // The same version on two ports: the one first heard from later.
        let mut same = new.clone();
        same.port = 29701;
        same.first_seen = 50;
        assert_eq!(one_per_instance(vec![same, new.clone()])[0].port, 29700);
        // Another install, or one that advertises none, is another instance.
        let mut other = new.clone();
        other.install_id = "inst-2".into();
        other.port = 29701;
        other.auth_key = "other-key".into();
        assert_eq!(one_per_instance(vec![old.clone(), other]).len(), 2, "two installs");
        let (mut a, mut b) = (old, new);
        a.install_id.clear();
        b.install_id.clear();
        assert_eq!(one_per_instance(vec![a, b]).len(), 2, "no install id says nothing about who it is");
    }

    #[test]
    fn a_peer_back_on_a_port_it_used_before_is_listed_there() {
        let entry = |port, first_seen, last_seen| {
            let mut p = peer(V4, last_seen, last_seen);
            p.install_id = "inst-1".into();
            p.port = port;
            p.first_seen = first_seen;
            p
        };
        // It was on 29700, then on 29701 for a while, and is on 29700 again: that entry was heard from last.
        let (back, between) = (entry(29700, 100, 1_000), entry(29701, 500, 900));
        for order in [vec![back.clone(), between.clone()], vec![between, back]] {
            let listed = one_per_instance(order);
            assert_eq!(listed.len(), 1, "{listed:?}");
            assert_eq!(listed[0].port, 29700);
        }
    }

    #[test]
    fn different_channels_ports_keys_or_hosts_are_different_instances() {
        // An address and port serve one instance, so each of these is somewhere else.
        let mut other_channel = peer("198.51.100.25", 1, 1);
        other_channel.channel = "stable".into();
        other_channel.port = 29702;
        let mut other_port = peer("198.51.100.25", 1, 1);
        other_port.port = 29701;
        let mut other_key = peer("198.51.100.23", 1, 1);
        other_key.auth_key = "another-key".into();
        let mut other_host = peer("198.51.100.24", 1, 1);
        other_host.hostname = "stockroom".into();
        let listed = one_per_instance(vec![peer(V4, 1, 1), other_channel, other_port, other_key, other_host]);
        assert_eq!(listed.len(), 5);
    }

    /// A peer that came back on a new release under a new key leaves its old entry behind at the same address and
    /// port; a probe answer keeps that old entry fresh, so it would never expire on its own.
    fn left_behind_and_current() -> (LanInstance, LanInstance) {
        let mut old = peer(V4, 100, 1_000);
        old.version = "0.60.40".into();
        old.auth_key = "old-key".into();
        let mut new = peer(V4, 900, 800);
        new.version = "0.60.41".into();
        new.auth_key = "new-key".into();
        (old, new)
    }

    #[test]
    fn two_entries_at_one_address_and_port_are_one_instance_and_the_reachable_one_is_listed() {
        let (old, new) = left_behind_and_current();
        for order in [vec![old.clone(), new.clone()], vec![new.clone(), old.clone()]] {
            let listed = one_per_instance(order);
            assert_eq!(listed.len(), 1, "{listed:?}");
            assert_eq!(listed[0].version, "0.60.41");
        }
    }

    #[test]
    fn the_entry_a_newer_one_replaced_is_removed_from_the_table() {
        let (old, new) = left_behind_and_current();
        let mut other_port = peer(V4, 5, 5);
        other_port.port = 29701;
        let mut table = std::collections::HashMap::new();
        table.insert("agentmux-chamber-29700._agentmux._tcp.local.".to_string(), old);
        table.insert("udp:198.51.100.25:29700".to_string(), new);
        table.insert("agentmux-chamber-29701._agentmux._tcp.local.".to_string(), other_port);
        assert!(drop_superseded(&mut table));
        assert_eq!(table.len(), 2);
        assert_eq!(table["udp:198.51.100.25:29700"].version, "0.60.41");
        assert!(table.contains_key("agentmux-chamber-29701._agentmux._tcp.local."), "another port is another instance");
        assert!(!drop_superseded(&mut table), "nothing left to remove");
    }

    /// A peer that has just come back is a new entry that was never polled: the old entry stays until the new
    /// one has been reached, and only then goes.
    #[test]
    fn an_entry_not_yet_reached_is_not_removed_in_favour_of_the_old_one() {
        let (old, mut new) = left_behind_and_current();
        new.last_polled_ok = 0;
        let mut table = std::collections::HashMap::new();
        table.insert("old".to_string(), old);
        table.insert("new".to_string(), new);
        assert!(!drop_superseded(&mut table));
        assert_eq!(table.len(), 2);
        table.get_mut("new").unwrap().last_polled_ok = 1_000;
        assert!(drop_superseded(&mut table));
        assert_eq!(table.keys().collect::<Vec<_>>(), ["new"]);
    }

    /// The reachable entry at an address resolved with blank TXT data (no host name, channel or system), and the older entry that
    /// knew them is the one that is dropped or passed over.
    fn blank_current_and_named_old() -> (LanInstance, LanInstance) {
        let (mut old, mut blank) = left_behind_and_current();
        old.os = "linux".into();
        blank.hostname.clear();
        blank.channel.clear();
        blank.os.clear();
        blank.version.clear();
        (old, blank)
    }

    #[test]
    fn a_reachable_entry_with_blank_text_keeps_the_host_name_of_the_entry_it_replaces_in_the_listing() {
        let (old, blank) = blank_current_and_named_old();
        for order in [vec![old.clone(), blank.clone()], vec![blank.clone(), old.clone()]] {
            let listed = one_per_instance(order);
            assert_eq!(listed.len(), 1, "{listed:?}");
            assert_eq!(listed[0].last_polled_ok, 900, "the entry this machine can reach is the one shown");
            assert_eq!((listed[0].hostname.as_str(), listed[0].channel.as_str(), listed[0].os.as_str()), ("chamber", "local-main-aaaaaa-00000000", "linux"));
            assert_eq!(listed[0].version, "", "a release's version is not carried across: blank is the peer's word");
            assert_eq!(listed[0].auth_key, "new-key", "nor is its key");
        }
    }

    #[test]
    fn pruning_the_older_entry_leaves_the_survivor_with_the_name_it_knew() {
        let (old, blank) = blank_current_and_named_old();
        let mut table = std::collections::HashMap::new();
        table.insert("old".to_string(), old);
        table.insert("blank".to_string(), blank);
        assert!(drop_superseded(&mut table));
        assert_eq!(table.keys().collect::<Vec<_>>(), ["blank"]);
        assert_eq!(table["blank"].hostname, "chamber", "a host named in a remote operation still resolves");
        assert_eq!((table["blank"].channel.as_str(), table["blank"].os.as_str()), ("local-main-aaaaaa-00000000", "linux"));
        assert_eq!(table["blank"].version, "");
    }

    #[test]
    fn a_blank_entry_at_another_port_or_address_takes_nothing_from_the_named_one() {
        let (old, mut blank) = blank_current_and_named_old();
        blank.port = 29701;
        let mut table = std::collections::HashMap::new();
        table.insert("old".to_string(), old);
        table.insert("blank".to_string(), blank);
        assert!(!drop_superseded(&mut table));
        assert_eq!(table["blank"].hostname, "", "another port is another instance");
        let (old, mut blank) = blank_current_and_named_old();
        blank.address = "198.51.100.99".into();
        let listed = one_per_instance(vec![old, blank]);
        assert_eq!(listed.len(), 2, "no shared address and different keys: two instances, each as it said");
        assert!(listed.iter().any(|p| p.hostname.is_empty()));
    }

    #[test]
    fn an_entry_with_no_key_is_never_merged() {
        let mut a = peer(V4, 1, 1);
        a.auth_key.clear();
        let mut b = peer(LINK_LOCAL_V6, 1, 1);
        b.auth_key.clear();
        assert_eq!(one_per_instance(vec![a.clone(), b]).len(), 2, "two addresses, no key to say they are one");
        let mut same_place = peer(V4, 1, 1);
        same_place.auth_key.clear();
        assert_eq!(one_per_instance(vec![a, same_place]).len(), 1, "the same address and port is one instance");
    }

    #[test]
    fn host_names_match_without_regard_to_case_or_padding() {
        let mut padded = peer(LINK_LOCAL_V6, 0, 1);
        padded.hostname = " Chamber ".into();
        assert_eq!(one_per_instance(vec![peer(V4, 1, 1), padded]).len(), 1);
    }

    #[test]
    fn an_ipv6_peer_address_is_bracketed_in_its_url() {
        assert_eq!(peer_base_url(LINK_LOCAL_V6, 29700), format!("http://[{LINK_LOCAL_V6}]:29700"));
        assert_eq!(peer_base_url("[2001:db8::1]", 29700), "http://[2001:db8::1]:29700");
        assert_eq!(peer_base_url(V4, 29700), format!("http://{V4}:29700"));
        assert!(peer_base_url(LINK_LOCAL_V6, 29700).parse::<reqwest::Url>().is_ok());
    }

    #[test]
    fn a_link_local_resolution_does_not_replace_a_known_ipv4_address() {
        assert_eq!(keep_better_address(V4, LINK_LOCAL_V6.into()), V4);
        assert_eq!(keep_better_address(LINK_LOCAL_V6, V4.into()), V4);
        assert_eq!(keep_better_address("", LINK_LOCAL_V6.into()), LINK_LOCAL_V6);
        // A peer that fell back from its old address to a link-local IPv4 one is at the new address.
        assert_eq!(keep_better_address(V4, "169.254.3.4".into()), "169.254.3.4");
        // The same kind of address is replaced: a machine that moved to a new IPv4 address.
        assert_eq!(keep_better_address(V4, "198.51.100.77".into()), "198.51.100.77");
    }
}
