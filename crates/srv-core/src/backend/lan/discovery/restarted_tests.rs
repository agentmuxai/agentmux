// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Which entry of an install is listed and chosen, round by round. Nothing here opens a connection: a round is given what
//! each entry said.

use std::collections::HashMap;

use super::*;

const OLD: &str = "192.0.2.7";
const OTHER: &str = "192.0.2.8";
const INSTALL: &str = "install-a";

/// An entry of [`INSTALL`], known since `first_seen`, that has answered if `polled` is not 0.
fn entry(address: &str, port: u16, key: &str, first_seen: u64, polled: u64) -> LanInstance {
    serde_json::from_value(serde_json::json!({
        "instance_id": "", "hostname": "other-computer", "version": "0.60.9", "channel": "stable", "address": address,
        "port": port, "auth_key": key, "agents": [], "first_seen": first_seen,
        "last_seen": agentmux_common::time::now_secs_u64(), "last_polled_ok": polled, "other_ttl_secs": 4500,
        "install_id": INSTALL
    }))
    .unwrap()
}

fn table(entries: &[(&str, &LanInstance)]) -> HashMap<String, LanInstance> {
    entries.iter().map(|(name, e)| (name.to_string(), (*e).clone())).collect()
}

fn answered(e: &LanInstance) -> (Endpoint, Option<Silent>) {
    (endpoint(e), None)
}

fn gone(e: &LanInstance) -> (Endpoint, Option<Silent>) {
    (endpoint(e), Some(Silent::Gone))
}

fn chosen(answers: &Answers, instances: &HashMap<String, LanInstance>) -> Vec<(String, u16)> {
    let listed = answers.listed(instances.values().cloned().collect());
    answers.best(listed.into_iter()).map(|e| (e.address, e.port)).into_iter().collect()
}

#[test]
fn of_two_that_answer_at_one_address_the_one_known_longer_is_chosen() {
    let answers = Answers::default();
    let (working, later) = (entry(OLD, 29701, "a", 100, 500), entry(OLD, 29703, "b", 200, 500));
    let mut instances = table(&[("one", &working), ("two", &later)]);
    answers.round(&[answered(&working), answered(&later)], &mut instances);
    assert_eq!(chosen(&answers, &instances), [(OLD.to_string(), 29701)]);
}

#[test]
fn the_first_address_is_preferred_while_two_answer_and_given_up_when_it_stops() {
    let answers = Answers::default();
    // The other address has been in the list longer, so only the first answer alone decides.
    let (first, second) = (entry(OLD, 29701, "a", 200, 500), entry(OTHER, 29703, "b", 100, 500));
    let mut instances = table(&[("one", &first)]);
    answers.round(&[answered(&first)], &mut instances);
    instances.insert("two".into(), second.clone());
    answers.round(&[answered(&first), answered(&second)], &mut instances);
    assert_eq!(chosen(&answers, &instances), [(OLD.to_string(), 29701)]);
    answers.round(&[gone(&first), answered(&second)], &mut instances);
    assert_eq!(chosen(&answers, &instances), [(OTHER.to_string(), 29703)]);
}

#[test]
fn a_late_repeat_of_the_old_announcement_is_not_chosen() {
    let answers = Answers::default();
    let (old, new) = (entry(OLD, 29701, "a", 100, 500), entry(OLD, 29703, "b", 200, 500));
    let mut instances = table(&[("old", &old), ("new", &new)]);
    for _ in 0..2 {
        answers.round(&[gone(&old), answered(&new)], &mut instances);
    }
    assert_eq!(instances.len(), 1, "the old entry has left");
    let repeat = entry(OLD, 29701, "a", 900, 0);
    instances.insert("old".into(), repeat.clone());
    assert_eq!(chosen(&answers, &instances), [(OLD.to_string(), 29703)], "not polled yet");
    answers.round(&[gone(&repeat), answered(&new)], &mut instances);
    assert_eq!(answers.listed(instances.values().cloned().collect()).len(), 1);
    assert_eq!(chosen(&answers, &instances), [(OLD.to_string(), 29703)]);
}

#[test]
fn the_old_port_used_again_comes_back() {
    let answers = Answers::default();
    let (old, new) = (entry(OLD, 29701, "a", 100, 500), entry(OLD, 29703, "b", 200, 500));
    let mut instances = table(&[("old", &old), ("new", &new)]);
    for _ in 0..2 {
        answers.round(&[gone(&old), answered(&new)], &mut instances);
    }
    // The computer restarted on its first port: a new key there.
    let again = entry(OLD, 29701, "c", 900, 0);
    instances.insert("old".into(), again.clone());
    answers.round(&[answered(&again), gone(&new)], &mut instances);
    instances.get_mut("old").unwrap().last_polled_ok = 901;
    assert_eq!(chosen(&answers, &instances), [(OLD.to_string(), 29701)]);
}

#[test]
fn neither_of_two_that_give_no_answer_is_dropped() {
    let answers = Answers::default();
    let (one, two) = (entry(OLD, 29701, "a", 100, 500), entry(OLD, 29703, "b", 200, 500));
    let mut instances = table(&[("one", &one), ("two", &two)]);
    for _ in 0..3 {
        answers.round(&[gone(&one), gone(&two)], &mut instances);
    }
    assert_eq!(instances.len(), 2);
    assert_eq!(answers.listed(instances.values().cloned().collect()).len(), 2);
}

#[test]
fn looking_again_gives_another_entry_and_never_the_one_tried() {
    let bus = std::sync::Arc::new(crate::backend::eventbus::EventBus::new());
    let controller = LanDiscoveryController::new("self".into(), "this-computer".into(), "0.60.9".into(), 1, bus, "k".into());
    let (old, new) = (entry(OLD, 29701, "a", 100, 500), entry(OLD, 29703, "b", 200, 0));
    controller.seed_peers_for_test(vec![old.clone(), new.clone()]);
    assert_eq!(controller.entry_of_install(INSTALL).map(|e| e.port), Some(29701));
    assert_eq!(controller.entry_of_install_besides(&old).map(|e| e.port), Some(29703));
    assert_eq!(controller.entry_of_install("another-install").map(|e| e.port), None);
    let mut channel = new.clone();
    channel.channel = "dev".into();
    controller.seed_peers_for_test(vec![old.clone(), channel]);
    assert_eq!(controller.entry_of_install_besides(&old).map(|e| e.port), None);
    controller.seed_peers_for_test(vec![old.clone()]);
    assert_eq!(controller.entry_of_install_besides(&old).map(|e| e.port), None);
}

#[test]
fn an_entry_that_answered_and_no_longer_does_has_stopped_answering() {
    let never = entry("192.0.2.1", 29700, "k", 1, 0);
    assert!(!never.stopped_answering(10_000), "never polled: nothing is known either way");
    let answered = entry("192.0.2.1", 29700, "k", 1, 1_000);
    assert!(!answered.stopped_answering(1_090));
    assert!(answered.stopped_answering(1_091));
}

#[test]
fn an_entry_that_is_no_longer_asked_has_not_stopped_answering() {
    let mut silent = entry("192.0.2.1", 29700, "k", 1, 1_000);
    apply_poll(&mut silent, Err(Silent::Gone), 1_100);
    assert!(silent.stopped_answering(1_100), "asked, and nothing answered");
    assert!(apply_poll(&mut silent, Err(Silent::NotAsked), 1_100), "it changed");
    assert!(!silent.stopped_answering(1_100), "not asked: nothing is known either way");
}

#[test]
fn a_stretch_with_no_rounds_is_not_counted_as_silence() {
    let answers = Answers::default();
    let asleep = agentmux_common::time::now_secs_u64() - 600;
    let answering = entry("192.0.2.1", 29700, "k", 1, asleep);
    let quit = entry("192.0.2.2", 29700, "j", 1, asleep - 600);
    let mut instances = table(&[("one", &answering), ("two", &quit)]);
    answers.round_at.store(asleep, Ordering::Relaxed);

    answers.round(&[], &mut instances);

    let now = agentmux_common::time::now_secs_u64();
    assert!(!instances["one"].stopped_answering(now), "it gets its three rounds");
    assert!(instances["two"].stopped_answering(now), "it had stopped before");
}
