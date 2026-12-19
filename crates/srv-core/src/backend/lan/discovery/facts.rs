// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What this computer is on the LAN, as plain facts for the status bar's network panel
//! (`host.facts`): whether it advertises, on which port and addresses, and whether that works.
//! Read from the running daemon, which already keeps all of it; nothing here asks the network.

use std::collections::BTreeSet;
use std::net::Ipv4Addr;

use serde::Serialize;

use super::mdns_health::{self, MdnsHealth};
use crate::backend::lan::discovery::{LanDiscovery, LanDiscoveryController};

/// This computer's LAN advertisement.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct LanFacts {
    /// The `network:lan_discovery` switch is on (the person's setting; the daemon can still be down when no LAN
    /// interface is reachable).
    pub wanted: bool,
    /// A daemon is running (on, and it started).
    pub running: bool,
    /// The port this instance advertises over mDNS; `null` while no daemon runs.
    pub port: Option<u16>,
    /// The IPv4 addresses the service was announced on, in order; empty before the first announcement.
    pub addresses: Vec<String>,
    /// `off` (not wanted), `down` (wanted, no daemon), or the daemon's verdict: `pending`, `healthy`,
    /// `degraded` (some expected interfaces missing) or `undiscoverable` (none announced).
    pub health: String,
    /// The expected IPv4 addresses that were not announced on (`degraded` and `undiscoverable`).
    pub missing: Vec<String>,
}

/// What a running daemon reports.
struct Running {
    port: u16,
    announced: BTreeSet<Ipv4Addr>,
    health: MdnsHealth,
}

fn facts_of(wanted: bool, daemon: Option<Running>) -> LanFacts {
    let strings = |a: &mut dyn Iterator<Item = &Ipv4Addr>| a.map(|ip| ip.to_string()).collect::<Vec<_>>();
    match daemon {
        Some(d) => LanFacts {
            wanted,
            running: true,
            port: Some(d.port),
            addresses: strings(&mut d.announced.iter()),
            health: d.health.wire_state().to_string(),
            missing: strings(&mut d.health.missing().iter()),
        },
        None => LanFacts {
            wanted,
            running: false,
            port: None,
            addresses: Vec::new(),
            health: if wanted { "down" } else { "off" }.to_string(),
            missing: Vec::new(),
        },
    }
}

impl LanDiscovery {
    fn running(&self) -> Running {
        // Copied and released first: `health()` takes the same lock, and a guard held across it would wait for itself.
        let announced = self.announced_v4.lock().clone();
        Running { port: self.port, announced, health: mdns_health::corrected(self.health()) }
    }
}

impl LanDiscoveryController {
    /// This computer's LAN advertisement now. `setting` is the person's `network:lan_discovery` switch: the daemon
    /// is wanted only when that is on AND a LAN interface is reachable, so it cannot stand for the switch.
    pub fn facts(&self, setting: bool) -> LanFacts {
        // The daemon is read in its own statement: the slot's read lock is not held while the facts are put together.
        let daemon = self.slot.read().as_ref().map(|d| d.running());
        facts_of(setting, daemon)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ip(s: &str) -> Ipv4Addr {
        s.parse().unwrap()
    }

    #[test]
    fn off_and_down_are_told_apart_and_carry_no_port() {
        let off = facts_of(false, None);
        assert_eq!((off.health.as_str(), off.running, off.port), ("off", false, None));
        let down = facts_of(true, None);
        assert_eq!((down.health.as_str(), down.wanted, down.running), ("down", true, false));
        assert!(down.addresses.is_empty() && down.missing.is_empty());
    }

    #[test]
    fn a_healthy_daemon_reports_its_port_and_announced_addresses_in_order() {
        let announced = BTreeSet::from([ip("192.0.2.20"), ip("198.51.100.5")]);
        let f = facts_of(true, Some(Running { port: 29701, announced, health: MdnsHealth::Healthy }));
        assert_eq!((f.health.as_str(), f.port, f.running), ("healthy", Some(29701), true));
        assert_eq!(f.addresses, ["192.0.2.20", "198.51.100.5"]);
        assert!(f.missing.is_empty());
    }

    #[test]
    fn an_undiscoverable_daemon_names_the_addresses_it_could_not_announce_on() {
        let health = MdnsHealth::Undiscoverable { missing: vec![ip("192.0.2.20")] };
        let f = facts_of(true, Some(Running { port: 29701, announced: BTreeSet::new(), health }));
        assert_eq!(f.health, "undiscoverable");
        assert_eq!(f.missing, ["192.0.2.20"]);
        assert!(f.addresses.is_empty());
    }

    /// A daemon past its start-up grace, where `health()` takes the announced-addresses lock the facts also read.
    fn discovery_past_grace() -> LanDiscovery {
        use parking_lot::{Mutex, RwLock};
        use std::collections::HashMap;
        use std::sync::Arc;
        LanDiscovery {
            daemon: mdns_sd::ServiceDaemon::new().expect("daemon construction (no register/browse)"),
            instances: Arc::new(RwLock::new(HashMap::new())),
            instance_id: "test".to_string(),
            event_bus: Arc::new(crate::backend::eventbus::EventBus::new()),
            service_fullname: String::new(),
            auth_key: String::new(),
            hostname: String::new(),
            version: String::new(),
            port: 29701,
            udp_cancel: Mutex::new(None),
            udp_peer_cancel: Mutex::new(None),
            agent_names_cancel: Mutex::new(None),
            instance_record_cancel: Mutex::new(None),
            instances_dir: None,
            instance_record_live: Mutex::new(false),
            announced_v4: Arc::new(Mutex::new(BTreeSet::from([ip("192.0.2.20")]))),
            monitored: true,
            started_at: std::time::Instant::now() - mdns_health::GRACE - std::time::Duration::from_secs(1),
            probe_state: Arc::new(super::super::udp_peers::ProbeState::default()),
        }
    }

    /// The facts read the announced addresses and ask `health()`, which takes the same lock: holding the guard across
    /// that call made the whole `host.facts` call wait for itself.
    #[test]
    fn reading_the_facts_of_a_daemon_past_its_grace_does_not_wait_on_its_own_lock() {
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let running = discovery_past_grace().running();
            let _ = tx.send((running.port, running.announced.len()));
        });
        let got = rx.recv_timeout(std::time::Duration::from_secs(10));
        assert_eq!(got, Ok((29701, 1)), "the facts did not come back");
    }
}
