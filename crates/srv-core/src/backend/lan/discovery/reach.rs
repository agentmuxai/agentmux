// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Which of this machine's interfaces are announced to other machines, and which of a peer's
//! addresses a call to it uses.
//!
//! A peer announces on each of its interfaces with that interface's own address, and some of those
//! can't be reached from anywhere else: a container bridge, a virtual network, an interface that is
//! down. So this machine leaves its bridges out, and a call to a peer is not tied to the one address
//! the peer happens to be listed at.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::net::{IpAddr, SocketAddr};
use std::sync::{LazyLock, Mutex};
use std::time::Duration;

use mdns_sd::{IfKind, ServiceDaemon, ServiceInfo};

use super::one_per_instance::address_rank;
use super::LanInstance;

/// The addresses announced under each install id. Not under the instance id: that is the release, `v<version>`,
/// which every computer on it shares.
static ANNOUNCED: LazyLock<Mutex<HashMap<String, BTreeSet<IpAddr>>>> = LazyLock::new(Default::default);
/// How many addresses are kept for one peer.
const KEPT_PER_PEER: usize = 8;

/// The addresses a peer announced that this computer had too at the time (`self_check::note_shared`), by the name its
/// service is registered under.
static SHARED: LazyLock<Mutex<HashMap<String, BTreeSet<IpAddr>>>> = LazyLock::new(Default::default);

/// Whether `name` is a container or virtual bridge: no other machine reaches this one on it. A bridge the person
/// made themselves (`br0`) is not one of these.
fn virtual_bridge(name: &str) -> bool {
    let docker_network = name.strip_prefix("br-").is_some_and(|id| id.len() == 12 && id.bytes().all(|b| b.is_ascii_hexdigit()));
    docker_network || ["docker", "veth", "virbr"].iter().any(|p| name.starts_with(p))
}

/// Which of `names` are switched off for announcing when the daemon starts. Switched off is by name and for as long as
/// the daemon runs (it applies the choice again at every interface check, and nothing turns it back on), so only what
/// never becomes reachable: an interface that is merely down now, like a cable not yet in, is left on.
fn switched_off(names: impl IntoIterator<Item = String>) -> Vec<String> {
    names.into_iter().filter(|n| virtual_bridge(n)).collect()
}

/// Whether an announcement on `name` can be expected now.
fn expected(name: &str, down: bool) -> bool {
    !down && !virtual_bridge(name)
}

/// Whether the system says `name` is down. Read on Linux only, where an interface keeps its addresses while down.
fn is_down(name: &str) -> bool {
    cfg!(target_os = "linux") && std::fs::read_to_string(format!("/sys/class/net/{name}/operstate")).is_ok_and(|s| s.trim() == "down")
}

/// Whether the health check expects an announcement on this machine's interface `name`. Asked at every check, so an
/// interface that comes up is expected from then on.
pub(super) fn expected_to_announce(name: &str) -> bool {
    expected(name, is_down(name))
}

/// The mDNS daemon, announcing nothing on a container or virtual bridge. Set before anything is registered.
pub(super) fn daemon() -> Result<ServiceDaemon, String> {
    crate::backend::lan::reachable::opening("mDNS");
    let daemon = ServiceDaemon::new().map_err(|e| format!("mDNS daemon failed: {e}"))?;
    let names: BTreeSet<String> = if_addrs::get_if_addrs().unwrap_or_default().into_iter().map(|i| i.name).collect();
    for name in switched_off(names) {
        if let Err(e) = daemon.disable_interface(IfKind::Name(name.clone())) {
            tracing::warn!(interface = %name, "mDNS: could not leave the interface out: {e}");
        }
    }
    Ok(daemon)
}

/// The address a peer is listed at after an announcement: one this computer doesn't have too where there is one,
/// an IPv4 one before an IPv6 one. All it carried are kept under the peer's install id, for a later call to fall
/// back on.
pub(super) fn listed_address(info: &ServiceInfo) -> String {
    let addresses = info.get_addresses();
    let (.., install_id) = crate::backend::lan::peer_words::advertised(info);
    note_announced(&install_id, addresses.iter().copied());
    let ours = crate::backend::lan::listeners::cached_local_addresses();
    let mut all = SHARED.lock().unwrap_or_else(|e| e.into_inner());
    let shared = all.entry(info.get_fullname().to_string()).or_default();
    super::self_check::note_shared(shared, addresses.iter(), &ours);
    super::self_check::address_to_record(addresses.iter(), &ours, shared)
}

/// The address to hold for the peer registered as `fullname`, listed at `current`, after an announcement that gave `new`.
pub(super) fn next_address(fullname: &str, current: &str, new: String) -> String {
    let shared = SHARED.lock().unwrap_or_else(|e| e.into_inner()).get(fullname).cloned().unwrap_or_default();
    super::self_check::next_address(current, new, &crate::backend::lan::listeners::cached_local_addresses(), &shared)
}

fn note_announced(install_id: &str, addresses: impl IntoIterator<Item = IpAddr>) {
    if install_id.is_empty() {
        return;
    }
    let mut all = ANNOUNCED.lock().unwrap_or_else(|e| e.into_inner());
    let known = all.entry(install_id.to_string()).or_default();
    for address in addresses {
        if known.len() >= KEPT_PER_PEER && !known.contains(&address) {
            known.pop_first();
        }
        known.insert(address);
    }
}

/// The addresses to try for a peer listed at `listed`, best first: routable IPv4, then routable IPv6, and among
/// equals the listed one. An IPv6 link-local address is left out when there is any other: an announcement does not
/// say which interface it belongs to, so it can't be dialled. An IPv4 one can be, so it stays, last.
pub(super) fn candidates(listed: &str, announced: impl IntoIterator<Item = IpAddr>) -> Vec<String> {
    let mut out: Vec<String> = vec![listed.to_string()];
    out.extend(announced.into_iter().filter(|a| !a.is_loopback()).map(|a| a.to_string()).filter(|a| a != listed));
    out.sort_by_key(|a| (address_rank(a), a != listed));
    if out.iter().any(|a| address_rank(a) < 2) {
        out.retain(|a| address_rank(a) < 2 || a.parse::<IpAddr>().is_ok_and(|ip| ip.is_ipv4()));
    }
    out
}

/// The first of `addresses` that takes a connection on `port` within `wait`, else the first.
async fn first_that_answers(addresses: Vec<String>, port: u16, wait: Duration) -> String {
    if addresses.len() > 1 {
        for address in &addresses {
            let Ok(ip) = address.parse::<IpAddr>() else { continue };
            if matches!(tokio::time::timeout(wait, tokio::net::TcpStream::connect(SocketAddr::new(ip, port))).await, Ok(Ok(_))) {
                return address.clone();
            }
        }
    }
    addresses.into_iter().next().unwrap_or_default()
}

/// Every address a message for `peer` may go to, best first: the one it is listed at and the others announced under
/// its install id. A peer that advertises no install id has only the listed one.
///
/// Another of the peer's addresses that is one of `ours` is left out: two computers often have the same bridge
/// address, and calling it would reach this computer's own server. The listed one is never left out (a peer on this
/// computer has only our addresses), but when it is one of ours the peer's others go first.
fn addresses_of(peer: &LanInstance, ours: &HashSet<IpAddr>) -> Vec<String> {
    let mut announced = ANNOUNCED.lock().unwrap_or_else(|e| e.into_inner()).get(&peer.install_id).cloned().unwrap_or_default();
    announced.retain(|a| !ours.contains(a));
    let mut out = candidates(&peer.address, announced);
    if peer.address.parse().is_ok_and(|a: IpAddr| ours.contains(&a)) {
        out.sort_by_key(|a| *a == peer.address);
    }
    out
}

/// The address to call the peer at: the listed one, or another it has announced when that one does not answer.
/// Nothing is sent to find out, so a message still goes once.
pub async fn address_to_call(peer: &LanInstance) -> String {
    let ours = if_addrs::get_if_addrs().unwrap_or_default().into_iter().map(|i| i.ip()).collect();
    let address = first_that_answers(addresses_of(peer, &ours), peer.port, Duration::from_secs(2)).await;
    if address != peer.address {
        tracing::info!(listed = %peer.address, using = %address, "lan: calling a peer at an address other than the listed one");
    }
    address
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ip(s: &str) -> IpAddr {
        s.parse().unwrap()
    }

    #[test]
    fn container_and_virtual_bridges_are_not_announced_on() {
        for name in ["docker0", "br-0f3a9c2b1d4e", "veth1a2b3c", "virbr0"] {
            assert!(virtual_bridge(name), "{name}");
            assert!(!expected(name, false), "{name}");
        }
        for name in ["eth0", "en0", "wlan0", "br0", "br-lan", "Ethernet", "tailscale0"] {
            assert!(!virtual_bridge(name), "{name}");
            assert!(expected(name, false), "{name}");
        }
    }

    /// Switched off is switched off until the next start, so an interface that is only down when AgentMux starts is
    /// not: it is just not expected to announce while it is down.
    #[test]
    fn an_interface_that_is_down_is_not_switched_off() {
        let names = ["eth0", "docker0", "wlan0"].map(String::from);
        assert_eq!(switched_off(names), ["docker0"]);
        assert!(!expected("eth0", true), "not expected while down");
        assert!(expected("eth0", false), "expected again once up");
    }

    #[test]
    fn a_link_local_address_is_tried_only_when_it_is_all_there_is() {
        let got = candidates("fe80::1", [ip("fe80::1"), ip("192.0.2.7"), ip("127.0.0.1")]);
        assert_eq!(got, ["192.0.2.7"]);
        assert_eq!(candidates("fe80::1", [ip("fe80::2")]), ["fe80::1", "fe80::2"]);
        // A peer that lost its lease is listed at an IPv4 link-local address: still called, after the old one.
        assert_eq!(candidates("169.254.7.7", [ip("192.0.2.7"), ip("169.254.7.7")]), ["192.0.2.7", "169.254.7.7"]);
        assert_eq!(candidates("198.51.100.4", [ip("192.0.2.7"), ip("2001:db8::1")]), ["198.51.100.4", "192.0.2.7", "2001:db8::1"]);
    }

    #[test]
    fn what_a_peer_announced_is_kept_and_bounded() {
        for n in 1..=20 {
            note_announced("reach-test-peer", [ip(&format!("192.0.2.{n}"))]);
        }
        note_announced("", [ip("192.0.2.1")]);
        let all = ANNOUNCED.lock().unwrap();
        assert_eq!(all["reach-test-peer"].len(), KEPT_PER_PEER);
        assert!(!all.contains_key(""));
    }

    const ONE: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaa";
    const OTHER: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbb";

    /// What a computer announces: every one on a release says the same instance id.
    fn announcement(install_id: &str, address: &str) -> ServiceInfo {
        let txt = [("instance_id", "v0.0.1"), ("install_id", install_id)];
        ServiceInfo::new("_agentmux._tcp.local.", "agentmux-peer-29700", "peer.local.", address, 29700, &txt[..]).unwrap()
    }

    fn peer(install_id: &str, listed: &str) -> LanInstance {
        serde_json::from_value(serde_json::json!({
            "instance_id": "v0.0.1", "hostname": "peer", "version": "0.0.1", "install_id": install_id,
            "address": listed, "port": 29700, "agents": [], "first_seen": 0, "last_seen": 0, "other_ttl_secs": 0,
        }))
        .unwrap()
    }

    /// A message for one computer can't go to another on the same release, even when its own address does not
    /// answer. Both also announce the same bridge address, as computers do.
    #[test]
    fn a_peer_is_called_only_at_addresses_it_announced() {
        let listed = listed_address(&announcement(ONE, "192.0.2.1"));
        listed_address(&announcement(ONE, "198.51.100.1"));
        listed_address(&announcement(OTHER, "198.51.100.1"));
        listed_address(&announcement(OTHER, "192.0.2.2"));
        assert_eq!(addresses_of(&peer(ONE, &listed), &HashSet::new()), ["192.0.2.1", "198.51.100.1"]);
        assert_eq!(addresses_of(&peer(OTHER, "192.0.2.2"), &HashSet::new()), ["192.0.2.2", "198.51.100.1"]);
    }

    /// What was announced is remembered under the name the next announcement is looked up by.
    #[test]
    fn an_address_this_computer_lost_does_not_stay_listed() {
        let (here, lost) = ("127.0.0.1", "192.0.2.41");
        let info = announcement("", here);
        assert_eq!(listed_address(&info), here);
        assert_eq!(next_address(info.get_fullname(), lost, here.into()), lost, "it could be the peer's own");
        SHARED.lock().unwrap().get_mut(info.get_fullname()).unwrap().insert(ip(lost));
        assert_eq!(next_address(info.get_fullname(), lost, here.into()), here);
    }

    #[test]
    fn a_peer_with_no_install_id_has_only_its_listed_address() {
        let listed = listed_address(&announcement("", "192.0.2.21"));
        listed_address(&announcement("", "192.0.2.22"));
        assert_eq!(addresses_of(&peer("", &listed), &HashSet::new()), ["192.0.2.21"]);
    }

    /// The peer's other address is one this computer has too, so it is not a candidate.
    #[test]
    fn an_address_of_this_computer_is_not_fallen_back_on() {
        const THIRD: &str = "cccccccccccccccccccccccccc";
        let shared = "198.51.100.9";
        let listed = listed_address(&announcement(THIRD, "192.0.2.31"));
        listed_address(&announcement(THIRD, shared));
        let ours = HashSet::from([ip(shared)]);
        assert_eq!(addresses_of(&peer(THIRD, &listed), &ours), ["192.0.2.31"]);
        // Listed at it: still tried, after the address that is the peer's alone.
        assert_eq!(addresses_of(&peer(THIRD, shared), &ours), ["192.0.2.31", shared]);
        // A peer on this computer has only our addresses, and is called at the listed one.
        let both = HashSet::from([ip(shared), ip("192.0.2.31")]);
        assert_eq!(addresses_of(&peer(THIRD, shared), &both), [shared]);
    }

    #[tokio::test]
    async fn an_address_that_does_not_answer_gives_way_to_one_that_does() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let tried = vec!["192.0.2.1".to_string(), "127.0.0.1".to_string()];
        assert_eq!(first_that_answers(tried, port, Duration::from_millis(500)).await, "127.0.0.1");
        let none = vec!["192.0.2.1".to_string(), "192.0.2.2".to_string()];
        assert_eq!(first_that_answers(none, port, Duration::from_millis(100)).await, "192.0.2.1", "the listed one, so its failure is what is said");
    }
}
