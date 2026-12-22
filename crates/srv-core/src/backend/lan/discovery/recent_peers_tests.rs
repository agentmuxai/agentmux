// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;

/// A peer at a distinct address per test: the memory is process-wide, and the tests run side by side.
fn peer(address: &str, port: u16, last_seen: u64) -> LanInstance {
    LanInstance {
        instance_id: "v0.60.82".into(),
        hostname: "area54".into(),
        version: "0.60.82".into(),
        channel: "stable".into(),
        os: String::new(),
        install: String::new(),
        build: String::new(),
        address: address.into(),
        port,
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
        last_seen,
        last_polled_ok: 0,
        install_id: String::new(),
        other_ttl_secs: 4500,
    }
}

fn table(peers: Vec<(&str, LanInstance)>) -> HashMap<String, LanInstance> {
    peers.into_iter().map(|(name, p)| (name.to_string(), p)).collect()
}

fn asked(address: &str, now: u64) -> Vec<(String, u16)> {
    to_ask(&[], now).into_iter().filter(|p| p.address == address).map(|p| (p.address, p.port)).collect()
}

#[test]
fn a_peer_that_goes_stale_is_still_asked_for_a_key_for_a_while_and_a_fresh_one_is_not_kept() {
    let now = 1_800_000_000;
    let mut instances = table(vec![
        ("quiet", peer("198.51.100.71", 7380, now - 4501)),
        ("fresh", peer("198.51.100.72", 7380, now - 10)),
    ]);
    assert!(sweep(&mut instances, now), "the stale one was removed");
    assert_eq!(instances.len(), 1, "only the fresh one stays listed");
    assert_eq!(asked("198.51.100.71", now), [("198.51.100.71".to_string(), 7380)], "the quiet one is asked");
    assert!(asked("198.51.100.72", now).is_empty(), "a listed peer is not a quiet one");
}

#[test]
fn a_quiet_peer_is_dropped_after_six_hours() {
    let now = 1_800_000_000;
    let mut instances = table(vec![("quiet", peer("198.51.100.73", 7380, now - 4501))]);
    sweep(&mut instances, now);
    assert_eq!(asked("198.51.100.73", now + 3600).len(), 1, "an hour later it is still asked");
    assert!(asked("198.51.100.73", now + KEEP_SECS + 4600).is_empty(), "past six hours of silence it is not");
}

#[test]
fn a_peer_that_came_back_is_listed_and_not_asked_twice() {
    let now = 1_800_000_000;
    let mut instances = table(vec![("quiet", peer("198.51.100.74", 7380, now - 4501))]);
    sweep(&mut instances, now);
    let back = peer("198.51.100.74", 7380, now);
    let asked = to_ask(&[back], now);
    assert!(asked.iter().all(|p| p.address != "198.51.100.74"), "the listed address is skipped: {asked:?}");
}

#[test]
fn a_peer_with_no_address_or_no_key_is_not_kept() {
    let now = 1_800_000_000;
    let mut no_key = peer("198.51.100.75", 7380, now - 4501);
    no_key.auth_key = String::new();
    let mut no_address = peer("", 7381, now - 4501);
    no_address.auth_key = "k".into();
    let mut instances = table(vec![("a", no_key), ("b", no_address)]);
    sweep(&mut instances, now);
    assert!(asked("198.51.100.75", now).is_empty());
    assert!(to_ask(&[], now).iter().all(|p| !p.address.is_empty()));
}
