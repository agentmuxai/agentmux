// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;

fn peer(host: &str, install: &str, agents: &[&str]) -> LanInstance {
    serde_json::from_value(json!({
        "instance_id": "v0", "hostname": host, "version": "0.60.40", "channel": "stable", "os": "macos", "install_id": install,
        "address": "192.0.2.10", "port": 29700, "auth_key": "k", "agents": agents, "first_seen": 0, "last_seen": 0,
        "other_ttl_secs": 4500
    }))
    .unwrap()
}

fn peers() -> Vec<LanInstance> {
    vec![peer("starpower", "install-a", &["Lee", "Max"]), peer("charlie", "install-b", &["Beeb"])]
}

fn ask_text(act: &str) -> String {
    Ask { act: act.into(), msg_id: "m-1".into() }.wire()
}

#[test]
fn a_request_is_taken_from_the_lead_as_name_at_computer() {
    let (act, msg_id, caller) = judge_ask(&ask_text("dismiss"), "Lee", Some(true), Some("install-a"), &peers()).unwrap();
    assert_eq!((act, msg_id.as_str(), caller.as_str()), (Act::Dismiss, "m-1", "lee@starpower"));
}

#[test]
fn a_request_nothing_proved_is_refused() {
    for verified in [None, Some(false)] {
        assert_eq!(judge_ask(&ask_text("dismiss"), "Lee", verified, Some("install-a"), &peers()), Err("the sender is not proven"));
    }
}

#[test]
fn a_request_from_an_install_not_approved_here_is_refused() {
    for install in [None, Some("")] {
        let refused = judge_ask(&ask_text("dismiss"), "Lee", Some(true), install, &peers()).unwrap_err();
        assert_eq!(refused, "the install that vouches for the sender is not approved here", "{install:?}");
    }
}

#[test]
fn a_computer_of_another_install_cannot_speak_for_the_lead_by_listing_the_name() {
    let mut listed = peers();
    listed.push(peer("intruder", "install-c", &["Lee"]));
    let (.., caller) = judge_ask(&ask_text("raise"), "Lee", Some(true), Some("install-a"), &listed).unwrap();
    assert_eq!(caller, "lee@starpower", "the computer is the approved install's, whoever else lists the name");
    assert!(judge_ask(&ask_text("raise"), "Lee", Some(true), Some("install-z"), &listed).is_err(), "no peer of that install");
    listed.push(peer("twin", "install-a", &["Lee"]));
    assert!(judge_ask(&ask_text("raise"), "Lee", Some(true), Some("install-a"), &listed).is_err(), "two peers: which one is not said");
}

#[test]
fn a_confirm_or_a_request_with_more_in_it_is_refused() {
    assert_eq!(judge_ask(&ask_text("confirm"), "Lee", Some(true), Some("install-a"), &peers()), Err(REMOTE_CONFIRM));
    let more = format!(r#"{ASK_PREFIX}{{"act":"dismiss","msg_id":"m-1","also":"x"}}"#);
    assert!(judge_ask(&more, "Lee", Some(true), Some("install-a"), &peers()).is_err());
    assert!(judge_ask(&ask_text("release"), "Lee", Some(true), Some("install-a"), &peers()).is_err());
}

#[test]
fn a_note_is_taken_only_from_the_computer_that_hosts_the_agent_when_proven_and_approved() {
    let text = Told { agent: "Beeb".into(), msg_id: "m-1".into(), trust: "self-declared".into() }.wire();
    let from = lan::instance_sender_id("charlie", "stable");
    let (told, machine) = judge_told(&text, &from, Some(true), true, &peers()).unwrap();
    assert_eq!((told.agent.as_str(), machine.as_str()), ("Beeb", "charlie"));
    assert!(judge_told(&text, &from, None, true, &peers()).is_err(), "nothing proven");
    assert!(judge_told(&text, &from, Some(true), false, &peers()).is_err(), "not approved");
    let other = lan::instance_sender_id("starpower", "stable");
    assert_eq!(judge_told(&text, &other, Some(true), true, &peers()), Err("the named agent is not on the sending computer"));
    assert!(judge_told(&text, "Beeb", Some(true), true, &peers()).is_err(), "an agent's own name is no computer's");
}
