// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use serde_json::json;

use super::*;
use crate::backend::jobs::app_events::{self, name};

fn peer(id: &str, host: &str, os: &str) -> LanInstance {
    serde_json::from_value(json!({
        "instance_id": id, "hostname": host, "version": "0.60.66", "os": os,
        "address": "peer.example", "port": 29700, "agents": [], "first_seen": 1, "last_seen": 1, "other_ttl_secs": 120,
    }))
    .unwrap()
}

fn names(events: &[AppEvent]) -> Vec<(&'static str, String)> {
    events.iter().map(|e| (e.name, e.input["peer"].as_str().unwrap().to_string())).collect()
}

#[test]
fn the_first_list_only_says_who_is_there() {
    let mut w = PeerWatch::default();
    assert!(w.changes(&[peer("i-1", "charlie", "linux")], 1).is_empty());
    assert!(w.changes(&[peer("i-1", "charlie", "linux")], 2).is_empty(), "nothing changed");
}

#[test]
fn a_new_peer_is_online_with_its_name_and_system() {
    let mut w = PeerWatch::default();
    w.changes(&[peer("i-1", "charlie", "linux")], 1);
    let events = w.changes(&[peer("i-1", "charlie", "linux"), peer("i-2", "gamerlove", "windows")], 2);
    assert_eq!(names(&events), vec![(name::PEER_ONLINE, "gamerlove".to_string())]);
    assert_eq!(events[0].input["os"], json!("windows"));
    assert_eq!(events[0].input["event"], json!(name::PEER_ONLINE));
}

#[test]
fn a_peer_is_gone_only_when_missing_two_looks_in_a_row() {
    let mut w = PeerWatch::default();
    w.changes(&[peer("i-1", "charlie", "linux")], 1);
    assert!(w.changes(&[], 2).is_empty(), "one look without it is a blink");
    assert!(w.changes(&[peer("i-1", "charlie", "linux")], 3).is_empty(), "back, and no event: it never went");
    assert!(w.changes(&[], 4).is_empty());
    let gone = w.changes(&[], 5);
    assert_eq!(names(&gone), vec![(name::PEER_OFFLINE, "charlie".to_string())]);
    assert!(w.changes(&[], 6).is_empty(), "said once");
    let back = w.changes(&[peer("i-1", "charlie", "linux")], 7);
    assert_eq!(names(&back), vec![(name::PEER_ONLINE, "charlie".to_string())]);
}

#[test]
fn a_peer_that_comes_back_is_a_new_event_not_a_repeat() {
    let mut w = PeerWatch::default();
    w.changes(&[], 1);
    let a = w.changes(&[peer("i-1", "charlie", "linux")], 2);
    w.changes(&[], 3);
    w.changes(&[], 4);
    let b = w.changes(&[peer("i-1", "charlie", "linux")], 5);
    assert_ne!(a[0].id, b[0].id, "online twice is two events");
}

#[test]
fn a_filter_may_name_the_peer_and_its_system() {
    let f = |v: serde_json::Value| v.as_object().unwrap().clone();
    assert!(app_events::validate_filter(&f(json!({ "event": "peer.online", "peer": "charlie", "os": "linux" }))).is_ok());
    assert!(app_events::validate_filter(&f(json!({ "event": "peer.offline", "peer": "charlie" }))).is_ok());
    assert!(app_events::validate_filter(&f(json!({ "event": "peer.online", "agent": "a" }))).is_err());
}
