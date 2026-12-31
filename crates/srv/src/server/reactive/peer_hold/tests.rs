// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::backend::storage::agents::test_agent_def;
use crate::server::tests::test_state;
use crate::server::ReactiveAuthVia;

const NOW: u64 = 1_000_000;

fn peer(hostname: &str, last_polled_ok: u64) -> LanInstance {
    LanInstance {
        instance_id: format!("peer-{hostname}"),
        hostname: hostname.into(),
        version: "0".into(),
        channel: String::new(),
        os: String::new(),
        install: String::new(),
        build: String::new(),
        address: "192.0.2.10".into(),
        port: 1,
        auth_key: String::new(),
        agents: vec![],
        agent_status: Default::default(),
        agent_lines: Default::default(),
        agent_providers: Default::default(),
        agent_kinds: Default::default(),
        agent_accounts: Default::default(),
        agent_resets: Default::default(),
        agent_seats: Default::default(),
        first_seen: 0,
        last_seen: NOW,
        last_polled_ok,
        install_id: String::new(),
        other_ttl_secs: 4500,
    }
}

fn seen(hostname: &str) -> Option<SeenAgent> {
    Some(SeenAgent { hostname: hostname.into(), seen_secs: NOW })
}

#[test]
fn an_agent_no_peer_ever_listed_is_nobodys() {
    assert_eq!(down_host(None, &[], NOW), None);
}

#[test]
fn a_known_agent_whose_machine_is_not_in_the_peer_list_is_down() {
    assert_eq!(down_host(seen("chamber"), &[], NOW), Some("chamber".to_string()));
    assert_eq!(down_host(seen("chamber"), &[peer("stockroom", NOW)], NOW), Some("chamber".to_string()), "another machine answering says nothing");
}

#[test]
fn a_machine_that_answers_its_poll_is_up_and_one_that_stopped_answering_is_down() {
    assert_eq!(down_host(seen("chamber"), &[peer("Chamber", NOW - POLL_FRESH_SECS)], NOW), None, "answered within the window, whatever the case");
    assert_eq!(down_host(seen("chamber"), &[peer("chamber", NOW - POLL_FRESH_SECS - 1)], NOW), Some("chamber".to_string()));
    // mDNS can keep a dead peer in the list for minutes; it never answered a poll, or stopped.
    assert_eq!(down_host(seen("chamber"), &[peer("chamber", 0)], NOW), Some("chamber".to_string()));
}

fn request(target: &str, id: &str) -> (InjectionRequest, InjectionResponse) {
    let req = InjectionRequest {
        target_agent: target.into(),
        message: "are you there?".into(),
        source_agent: Some("tester".into()),
        delivery_tier: Some("host".into()),
        request_id: Some(id.into()),
        audit_source_uid: "uid-tester".into(),
        ..Default::default()
    };
    let resp = InjectionResponse {
        deferred: None,
        success: false,
        request_id: id.into(),
        block_id: None,
        error: Some(format!("agent not found: {target}")),
        timestamp: 0,
        effective_tier: None,
        requires_stop: None,
        channel_verified: None,
    };
    (req, resp)
}

fn listed(name: &str, host: &str) {
    seen_agents::remember(&[name.to_string()], host, agentmux_common::time::now_secs_u64());
}

#[tokio::test]
async fn a_message_to_an_agent_of_a_machine_that_is_down_is_held_for_24_hours_under_the_peer_key() {
    let state = test_state();
    listed("Pholdone", "chamber");
    let (req, resp) = request("Pholdone", "req-peer-1");
    let answer = hold_for_down_peer(&state, ReactiveAuthVia::FullAuthKey, &req, &resp, "").await.expect("held");
    assert_eq!(answer["held"], true, "{answer}");
    assert_eq!(answer["held_reason"], "peer_offline", "{answer}");
    assert_eq!(answer["retry_when"], "peer_online");
    assert_eq!(answer["held_host"], "chamber");
    assert_eq!(answer["request_id"], "req-peer-1");
    assert!(answer["error"].as_str().unwrap().contains("24 h"), "{answer}");

    let rows = state.mstore.jekt_held_for_target("peer:pholdone", 10).unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!((rows[0].target_agent.as_str(), rows[0].message.as_str(), rows[0].audit_source_uid.as_str()), ("Pholdone", "are you there?", "uid-tester"));
    assert!(rows[0].expires_at_ms - rows[0].sent_at_ms >= 24 * 3600 * 1000 - 1, "kept for the full 24 h");

    // The same message again is not kept twice.
    let again = hold_for_down_peer(&state, ReactiveAuthVia::FullAuthKey, &req, &resp, "").await.expect("still answered as held");
    assert_eq!(again["held"], true);
    assert_eq!(state.mstore.jekt_held_for_target("peer:pholdone", 10).unwrap().len(), 1);
}

#[tokio::test]
async fn the_replay_for_local_agents_never_sees_a_peer_row() {
    let state = test_state();
    listed("Pholdtwo", "chamber");
    let (req, resp) = request("Pholdtwo", "req-peer-2");
    hold_for_down_peer(&state, ReactiveAuthVia::FullAuthKey, &req, &resp, "").await.unwrap();
    let outcomes = crate::server::jekt_held::replay_pass(&state).await;
    assert!(outcomes.is_empty(), "{outcomes:?}");
    assert_eq!(state.mstore.jekt_held_for_target("peer:pholdtwo", 10).unwrap().len(), 1);
}

#[tokio::test]
async fn nothing_is_held_for_a_name_no_peer_listed() {
    let state = test_state();
    let (req, resp) = request("Pnobody-listed-this", "req-peer-3");
    assert_eq!(hold_for_down_peer(&state, ReactiveAuthVia::FullAuthKey, &req, &resp, "").await, None);
    assert!(state.mstore.jekt_held_targets().unwrap().is_empty());
}

#[tokio::test]
async fn a_sensitive_action_is_refused_and_never_held_for_a_machine_that_is_down() {
    let state = test_state();
    listed("Pholdaction", "chamber");
    let (mut req, resp) = request("Pholdaction", "req-peer-action-1");
    req.terms = Some(Box::new(agentmux_common::message_terms::MessageTerms { action: Some("deploy".into()), ..Default::default() }));
    req.v2 = Some(crate::backend::jekt_v2::Delivery { kind: "work", reply: "optional", priority: "normal", expires: None, due: None, quote: None, service: None, order: None, chain: None });
    let answer = hold_for_down_peer(&state, ReactiveAuthVia::FullAuthKey, &req, &resp, "").await.expect("answered");
    assert_eq!(answer["refused"], true, "{answer}");
    assert!(answer["error"].as_str().unwrap().contains("not kept for later"), "{answer}");
    assert!(state.mstore.jekt_held_for_target("peer:pholdaction", 10).unwrap().is_empty(), "nothing was held");
    // A machine that answers its polls but not this message may have taken it: it is not told "not sent", and nothing is held either.
    let (mut silent, resp) = request("Pholdaction", "req-peer-action-3");
    silent.terms = req.terms.clone();
    silent.v2 = req.v2.clone();
    assert_eq!(hold_for_silent_peer(&state, ReactiveAuthVia::FullAuthKey, &silent, &resp, "").await, None);
    assert!(state.mstore.jekt_held_for_target("peer:pholdaction", 10).unwrap().is_empty(), "nothing was held for the silent one");
    // The silent one's poll may go stale before the down branch runs: the down branch (which would refuse it as "not sent") is not
    // tried for it, nor after a candidate that answered inconclusively.
    assert!(down_hold_may_follow(false, false), "a machine that did not answer at all");
    assert!(!down_hold_may_follow(false, true), "a silent peer is never refused as not sent by the down branch");
    assert!(!down_hold_may_follow(true, false));
    assert!(!down_hold_may_follow(true, true));
    // The hold for an agent defined here refuses a sensitive action (the person's words are not kept), so after a silent peer it is not
    // tried for one; a plain message, and a send that no peer was silent on, are held as before.
    assert!(!local_hold_may_follow(false, true, &silent), "a silent peer may have taken the action: it is not refused as unsent");
    assert!(local_hold_may_follow(false, false, &silent), "no peer was silent");
    assert!(local_hold_may_follow(false, true, &request("Pholdaction", "req-peer-plain").0), "a plain message is held for the agent here");
    assert!(!local_hold_may_follow(true, false, &silent), "an inconclusive candidate");
    // A quote alone is held as words, as before.
    let (mut quoting, resp) = request("Pholdaction", "req-peer-action-2");
    quoting.terms = Some(Box::new(agentmux_common::message_terms::MessageTerms { quote_of: Some("1".into()), ..Default::default() }));
    quoting.v2 = req.v2.clone();
    assert_eq!(hold_for_down_peer(&state, ReactiveAuthVia::FullAuthKey, &quoting, &resp, "").await.unwrap()["held"], true);
}

#[tokio::test]
async fn the_hold_follows_the_rules_of_any_hold() {
    let state = test_state();
    listed("Pholdthree", "chamber");
    let (req, resp) = request("Pholdthree", "req-peer-4");
    // A LAN caller never fills the hold.
    assert_eq!(hold_for_down_peer(&state, ReactiveAuthVia::LanKey, &req, &resp, "").await, None);
    // Nor does a periodic cron fire.
    let cron = InjectionRequest { source_agent: Some("cron".into()), ..req.clone() };
    assert_eq!(hold_for_down_peer(&state, ReactiveAuthVia::FullAuthKey, &cron, &resp, "").await, None);
    // Nor a message with no id to key the row by.
    let no_id = InjectionResponse { request_id: String::new(), ..request("Pholdthree", "").1 };
    assert_eq!(hold_for_down_peer(&state, ReactiveAuthVia::FullAuthKey, &req, &no_id, "").await, None);
    assert!(state.mstore.jekt_held_targets().unwrap().is_empty());
}

#[tokio::test]
async fn an_agent_defined_here_is_held_the_old_way_even_when_a_peer_once_listed_its_name() {
    let state = test_state();
    listed("Pholdfour", "chamber");
    let mut def = test_agent_def("uid-pholdfour", "Pholdfour", "claude", "agent", 1, "");
    def.slug = "pholdfour".into();
    state.mstore.agent_def_insert(&mut def).unwrap();
    let (req, resp) = request("Pholdfour", "req-peer-5");
    assert_eq!(hold_for_down_peer(&state, ReactiveAuthVia::FullAuthKey, &req, &resp, "").await, None);
}

#[tokio::test]
async fn a_replay_with_the_machine_still_down_keeps_the_message() {
    let state = test_state();
    listed("Pholdfive", "chamber");
    let (req, resp) = request("Pholdfive", "req-peer-6");
    hold_for_down_peer(&state, ReactiveAuthVia::FullAuthKey, &req, &resp, "").await.unwrap();
    replay_pass(&state).await;
    assert_eq!(state.mstore.jekt_held_for_target("peer:pholdfive", 10).unwrap().len(), 1, "no peer, no relay: it waits");
}

#[tokio::test]
async fn a_refused_message_counts_and_a_taken_one_goes() {
    let state = test_state();
    listed("Pholdsix", "chamber");
    let (req, resp) = request("Pholdsix", "req-peer-7");
    hold_for_down_peer(&state, ReactiveAuthVia::FullAuthKey, &req, &resp, "").await.unwrap();
    let row = state.mstore.jekt_held_for_target("peer:pholdsix", 10).unwrap().remove(0);

    settle(&state, &row, Sent::Later).await;
    assert_eq!(state.mstore.jekt_held_for_target("peer:pholdsix", 10).unwrap().len(), 1, "not now: it stays, uncounted");
    assert_eq!(state.mstore.jekt_held_for_target("peer:pholdsix", 10).unwrap()[0].attempts, 0);

    settle(&state, &row, Sent::Refused).await;
    assert_eq!(state.mstore.jekt_held_for_target("peer:pholdsix", 10).unwrap()[0].attempts, 1, "a refusal is counted");

    settle(&state, &row, Sent::Gone).await;
    assert!(state.mstore.jekt_held_for_target("peer:pholdsix", 10).unwrap().is_empty());
}

#[tokio::test]
async fn a_message_refused_too_often_is_dropped() {
    let state = test_state();
    listed("Pholdseven", "chamber");
    let (req, resp) = request("Pholdseven", "req-peer-8");
    hold_for_down_peer(&state, ReactiveAuthVia::FullAuthKey, &req, &resp, "").await.unwrap();
    let row = state.mstore.jekt_held_for_target("peer:pholdseven", 10).unwrap().remove(0);
    for _ in 0..MAX_REFUSALS {
        settle(&state, &row, Sent::Refused).await;
    }
    assert!(state.mstore.jekt_held_for_target("peer:pholdseven", 10).unwrap().is_empty());
}

#[test]
fn a_replayed_message_is_addressed_by_name_and_a_late_one_says_so() {
    let (req, _) = request("Pholdeight", "req-peer-9");
    let mut row = crate::server::jekt_hold::held_row(&req, "req-peer-9".into(), 1_700_000_000_000);
    row.target_uid = peer_key("pholdeight");

    let replayed = request_for(&row);
    assert_eq!(replayed.target_agent, "Pholdeight", "the name the sender used, not the key");
    assert_eq!((replayed.delivery_tier.as_deref(), replayed.marker_target.as_deref()), (Some("host"), None));
    assert_eq!(replayed.request_id.as_deref(), Some("req-peer-9"), "the same id, so the receiver can tell a repeat");

    assert!(late_message(&row, 1_700_000_000_000 + 60_000).starts_with("are you there?"), "a minute late is not marked");
    let late = late_message(&row, 1_700_000_000_000 + 3 * 3600 * 1000);
    assert!(late.starts_with("(sent ") && late.ends_with("are you there?"), "{late}");
}

#[test]
fn every_agent_gets_to_the_front_of_the_replay_in_turn() {
    let keys: Vec<String> = (0..10).map(|i| format!("peer:a{i}")).collect();
    let mut firsts: Vec<String> = (0..keys.len()).map(|pass| rotated(keys.clone(), pass)[0].clone()).collect();
    firsts.sort();
    let mut all = keys.clone();
    all.sort();
    assert_eq!(firsts, all, "after one lap each agent has led a pass, so a machine that stays down cannot hold the front");
    assert_eq!(rotated(keys.clone(), keys.len() + 3)[0], "peer:a3", "past a lap it wraps");
    assert_eq!(rotated(Vec::new(), 5), Vec::<String>::new(), "nothing held is nothing to rotate");
    assert_eq!(rotated(keys.clone(), 4).len(), keys.len(), "none is lost");
}

#[test]
fn a_row_is_spent_at_its_hold_or_its_senders_deadline() {
    let (req, _) = request("Pspent", "req-spent");
    let mut row = crate::server::jekt_hold::held_row(&req, "req-spent".into(), 1_000);
    row.expires_at_ms = 5_000;
    assert!(!spent(&row, 4_999));
    assert!(spent(&row, 5_000), "the hold ran out");
    row.sender_expires_at_ms = Some(3_000);
    assert!(spent(&row, 3_000), "the sender's deadline came first");
    assert!(!spent(&row, 2_999));
}

#[tokio::test]
async fn a_row_that_ran_out_is_dropped_not_sent_and_a_live_one_waits() {
    let state = test_state();
    listed("Pspenttwo", "chamber");
    let (req, resp) = request("Pspenttwo", "req-spent-2");
    hold_for_down_peer(&state, ReactiveAuthVia::FullAuthKey, &req, &resp, "").await.unwrap();
    let mut row = state.mstore.jekt_held_for_target("peer:pspenttwo", 10).unwrap().remove(0);

    // No peer and no relay login here, so a live row is not sent: it waits.
    assert_eq!(send_row(&state, &row, &None).await, Sent::Later);
    // The same row once its 24 h ran out is settled as gone without any send being tried.
    row.expires_at_ms = agentmux_common::time::now_ms() - 1;
    let sent = send_row(&state, &row, &None).await;
    assert_eq!(sent, Sent::Expired);
    settle(&state, &row, sent).await;
    assert!(state.mstore.jekt_held_for_target("peer:pspenttwo", 10).unwrap().is_empty());
}

/// A peer that answers its polls but not the message: held under the peer key like one that is down, so the replay
/// sends it again (task #2512); not for an agent defined here, which is held the old way.
#[tokio::test]
async fn a_message_a_live_peer_did_not_answer_is_held_for_the_replay() {
    let state = test_state();
    let (req, resp) = request("Pholdsilent", "req-silent-1");
    let answer = hold_for_silent_peer(&state, ReactiveAuthVia::FullAuthKey, &req, &resp, "").await.expect("held");
    assert_eq!((answer["held"].clone(), answer["held_reason"].as_str()), (serde_json::json!(true), Some("peer_offline")), "{answer}");
    let rows = state.mstore.jekt_held_for_target("peer:pholdsilent", 10).unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].request_id, "req-silent-1");
    assert!(hold_for_silent_peer(&state, ReactiveAuthVia::LanKey, &req, &resp, "").await.is_none(), "a message that came over the LAN is not held again here");
}

#[test]
fn a_message_the_relay_took_and_that_is_also_held_names_the_machine_it_waits_for() {
    let queued = serde_json::json!({ "success": true, "request_id": "inj-1" });
    let answer = with_held_copy(queued.clone(), "Atrium");
    assert_eq!(answer["success"], true, "still the relay's answer");
    assert_eq!(answer["request_id"], "inj-1");
    assert_eq!(answer["held_copy_host"], "Atrium");
    // Not an object: nothing to add to, nothing lost.
    assert_eq!(with_held_copy(serde_json::Value::Null, "Atrium"), serde_json::Value::Null);
}

/// A sender's own hold, replayed hours later, sends the message with the note that it was sent earlier in front of its words (`late_message`).
/// Received here past the signature's window, it is the message that was delivered at first, not a second delivery.
#[test]
fn a_message_the_senders_hold_sends_hours_later_is_a_copy_of_the_one_delivered_at_first() {
    let now = agentmux_common::time::now_secs();
    let sent = InjectionRequest {
        source_agent: Some("sevi".into()),
        target_agent: "opaz".into(),
        request_id: Some("m-held-resend-1".into()),
        message: "the words as written".into(),
        delivery_tier: Some("lan".into()),
        lan_verified: Some(true),
        ..Default::default()
    };
    let row = crate::server::jekt_hold::held_row(&sent, "m-held-resend-1".into(), now * 1000 - 3 * 60 * 60 * 1000);
    let mut first = sent.clone();
    super::super::replay::reserve(&mut first, now - 3 * 60 * 60).delivered();
    let mut resend = InjectionRequest { message: late_message(&row, now * 1000), ..sent };
    assert!(resend.message.starts_with("(sent "), "{}", resend.message);
    assert!(super::super::replay::reserve(&mut resend, now).is_redelivery(), "the note is not part of the words");
}

#[test]
fn a_copy_the_relay_already_holds_ends_the_row_or_sends_it_anew_and_never_waits_past_its_window() {
    use crate::backend::jekt_receipts::State;
    // It reached its target: by a receipt, or by the relay's word.
    assert_eq!(after_used_key(Some(State::Delivered), Some("gave up"), Some(false)), UsedKey::Gone);
    assert_eq!(after_used_key(None, Some("sent"), Some(true)), UsedKey::Gone);
    // The receiver only has it, whatever the relay says.
    assert_eq!(after_used_key(Some(State::Accepted), Some("sent"), Some(true)), UsedKey::Taken);
    // The receiver would not have it, or let it expire: picked up is not delivered.
    assert_eq!(after_used_key(Some(State::Refused), Some("sent"), Some(true)), UsedKey::SendAnew);
    assert_eq!(after_used_key(Some(State::Expired), Some("sent"), Some(true)), UsedKey::SendAnew);
    // Its window still runs: it may be picked up yet.
    assert_eq!(after_used_key(None, Some("sent"), Some(false)), UsedKey::Later);
    // Its window ran out unpicked: the held one goes under a new id.
    assert_eq!(after_used_key(None, Some("gave up"), Some(false)), UsedKey::SendAnew);
    assert_eq!(after_used_key(None, Some("gave up"), None), UsedKey::Later, "the relay could not be asked this time");
    assert_eq!(after_used_key(None, None, None), UsedKey::SendAnew, "nothing is watched any more");
}

/// A receiver that has only accepted a message has not given it to its agent: its sender must not be told "delivered".
#[tokio::test]
async fn a_copy_the_receiver_has_only_accepted_is_not_told_as_delivered() {
    use crate::backend::jekt_receipts::{self, Kept, State};
    let msg = "req-accepted-only";
    jekt_receipts::record(msg, "hash-1", "tester", "otherbox", None, 1_790_000_000);
    jekt_receipts::put_in_outbox(msg, agentmux_common::time::now_secs() + 300, true, 0);
    let mut kept = jekt_receipts::to_keep(msg).unwrap();
    kept.kept = Some(Kept { state: State::Accepted, reason: None, at: 1_790_000_000, probably: false });
    jekt_receipts::restore(kept);
    let (req, _) = request("Paccepted", msg);
    let row = crate::server::jekt_hold::held_row(&req, msg.into(), agentmux_common::time::now_ms());
    let used = first_copy(&row, msg).await;
    assert_ne!(used, UsedKey::Gone, "accepted is not delivered");
    assert_ne!(used, UsedKey::SendAnew, "the receiver has it");
}

#[tokio::test]
async fn a_message_still_being_sent_again_says_so_when_no_relay_can_take_it() {
    let state = test_state();
    let (req, resp) = request("Pholdresent", "req-resent-1");
    let answer = being_sent_again(&state, &req, &resp, "otherbox", agentmux_common::time::now_secs() + 300).await.expect("held");
    assert!(answer["error"].as_str().unwrap().contains("for up to 5 min"), "the message's own end: {answer}");
    assert_eq!((time_left(86_400, 0).as_str(), time_left(10, 0).as_str(), time_left(0, 10).as_str()), ("24 h", "1 min", "1 min"));
    assert_eq!((answer["success"].as_bool(), answer["held"].as_bool(), answer["held_reason"].as_str()), (Some(false), Some(true), Some("peer_offline")));
    assert_eq!(answer["request_id"].as_str(), Some("req-resent-1"));
    assert!(state.mstore.jekt_held_for_target("peer:pholdresent", 10).unwrap().is_empty(), "the outbox has it: no second copy");
}

#[test]
fn a_message_still_being_sent_is_not_agent_not_found_when_nothing_else_took_it() {
    use crate::backend::jekt_receipts;
    let msg = "req-resent-nothing-took";
    jekt_receipts::record(msg, "hash-1", "tester", "otherbox", None, 1_790_000_000);
    jekt_receipts::put_in_outbox(msg, agentmux_common::time::now_secs() + 300, true, 0);
    let state = jekt_receipts::to_keep(msg).unwrap();
    let row = crate::backend::jekt_outbox::Row { state, request: String::new(), caller_uid: String::new(), pin_expires: None, pin_reply_by: None, pin_quote: None, pin_seq: None, pin_chain: None, pin_action: None, told: false, tell: None };
    let (req, resp) = request("Pholdnothingtook", msg);
    let answer = still_being_sent(Some(row), &req, &resp).expect("on its way");
    assert_eq!((answer["held"].as_bool(), answer["held_reason"].as_str(), answer["request_id"].as_str()), (Some(true), Some("peer_offline"), Some(msg)));
    assert!(still_being_sent(None, &req, &resp).is_none(), "a message the outbox is not sending");
}

/// A peer that answered its last poll, at `addr` ("127.0.0.1:port").
fn polled_just_now(hostname: &str, addr: &str) -> LanInstance {
    let (address, port) = addr.rsplit_once(':').unwrap();
    let now = agentmux_common::time::now_secs_u64();
    LanInstance { address: address.into(), port: port.parse().unwrap(), auth_key: "k".into(), last_seen: now, ..peer(hostname, now) }
}

/// An address nothing listens on: a computer that was just shut down.
fn nothing_there() -> String {
    std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().to_string()
}

/// A peer that is up and says it has no such agent.
async fn peer_without_the_agent() -> String {
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap().to_string();
    tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            let mut buf = [0u8; 4096];
            let _ = stream.read(&mut buf).await;
            let _ = stream.write_all(b"HTTP/1.1 404 Not Found\r\ncontent-length: 0\r\nconnection: close\r\n\r\n").await;
        }
    });
    addr
}

#[tokio::test]
async fn a_send_that_cannot_reach_a_machine_that_just_answered_its_poll_is_held() {
    let state = test_state();
    listed("Pfirstminute", "justoff");
    state.lan_discovery.seed_peers_for_test(vec![polled_just_now("justoff", &nothing_there())]);
    let (req, _) = request("Pfirstminute", "req-first-minute");
    let answer = crate::server::reactive::deliver(&state, ReactiveAuthVia::FullAuthKey, "", req).await;
    assert_eq!((answer["held"].clone(), answer["held_reason"].as_str()), (serde_json::json!(true), Some("peer_offline")), "{answer}");
    assert_eq!(state.mstore.jekt_held_for_target("peer:pfirstminute", 10).unwrap().len(), 1);
}

/// A peer that is up, has every agent asked about, and takes what it is sent.
async fn peer_that_takes_it() -> String {
    peer_counting_sends().await.0
}

/// [`peer_that_takes_it`], counting the messages it is sent.
async fn peer_counting_sends() -> (String, std::sync::Arc<std::sync::atomic::AtomicUsize>) {
    let sends = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let count = sends.clone();
    let app = axum::Router::new()
        .route("/agentmux/reactive/agent", axum::routing::get(|| async { axum::Json(serde_json::json!({})) }))
        .route("/agentmux/reactive/inject", axum::routing::post(move || {
            count.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            async { axum::Json(serde_json::json!({ "success": true })) }
        }));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap().to_string();
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    (addr, sends)
}

/// Let this test machine send to a peer that announces no install id, as its stub peers don't: a forward is otherwise
/// refused as not paired. The directory keeps the store alive.
fn may_send_to_test_peers(state: &AppState) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let wan = std::sync::Arc::new(crate::backend::storage::wan_identity::WanIdentityStore::open(&dir.path().join("wan.db")).unwrap());
    wan.instance_ensure("thishost").unwrap();
    state.mstore.set_wan_identity(wan.clone());
    let public = ed25519_dalek::SigningKey::from_bytes(&[70u8; 32]).verifying_key().to_bytes();
    let older = agentmux_common::jekt_sign::wan_instance_id(&public);
    wan.agent_instance_pin_get_or_set("nova", "stable", &older, "otherhost", agentmux_common::time::now_secs()).unwrap();
    dir
}

/// A computer that is just back answers before its agents are listed, and the relay may already say it has one: the message is
/// still kept here, and delivered over the LAN once the agent is listed.
#[tokio::test]
async fn a_message_to_an_agent_its_machine_does_not_list_yet_is_kept_until_it_does() {
    let state = test_state();
    let _wan = may_send_to_test_peers(&state);
    listed("Pnotyetlisted", "justback");
    crate::muxbus::wan_lease::note_not_holder("pnotyetlisted", &serde_json::json!({}));
    state.lan_discovery.seed_peers_for_test(vec![polled_just_now("justback", &peer_without_the_agent().await)]);
    let (req, _) = request("Pnotyetlisted", "req-not-yet");
    let answer = crate::server::reactive::deliver(&state, ReactiveAuthVia::FullAuthKey, "", req).await;
    assert_eq!((answer["held"].clone(), answer["peer_answers"].clone()), (serde_json::json!(true), serde_json::json!(true)), "{answer}");
    assert_eq!(state.mstore.jekt_held_for_target("peer:pnotyetlisted", 10).unwrap().len(), 1);

    state.lan_discovery.seed_peers_for_test(vec![polled_just_now("justback", &peer_that_takes_it().await)]);
    state.lan_discovery.evict_agent("Pnotyetlisted");
    replay_pass(&state).await;
    assert!(state.mstore.jekt_held_for_target("peer:pnotyetlisted", 10).unwrap().is_empty(), "sent once listed");
}

#[tokio::test]
async fn a_held_message_whose_relay_copy_arrived_is_not_sent_over_the_lan_as_well() {
    use crate::backend::jekt_receipts;
    let state = test_state();
    let _wan = may_send_to_test_peers(&state);
    listed("Prelayfirst", "atback");
    state.lan_discovery.seed_peers_for_test(vec![polled_just_now("atback", &nothing_there())]);
    let (req, _) = request("Prelayfirst", "req-relay-first");
    let answer = crate::server::reactive::deliver(&state, ReactiveAuthVia::FullAuthKey, "", req).await;
    let msg = answer["request_id"].as_str().unwrap().to_string();
    let now = agentmux_common::time::now_secs();
    jekt_receipts::record(&msg, "hash-1", "tester", "prelayfirst", None, now);
    assert!(jekt_receipts::delivered_here(&msg, now), "the relay copy's receipt");

    let (addr, sends) = peer_counting_sends().await;
    state.lan_discovery.seed_peers_for_test(vec![polled_just_now("atback", &addr)]);
    state.lan_discovery.evict_agent("Prelayfirst");
    replay_pass(&state).await;
    assert_eq!(sends.load(std::sync::atomic::Ordering::SeqCst), 0, "the agent has it already");
    assert!(state.mstore.jekt_held_for_target("peer:prelayfirst", 10).unwrap().is_empty(), "and the held copy is done");
}

/// The sender is told a copy is held: the relay copy's window passing must not then tell it to send the message again.
#[tokio::test]
async fn a_held_message_is_not_to_be_sent_again_when_its_relay_copy_runs_out() {
    use crate::muxbus::relay_watch;
    let state = test_state();
    let _wan = may_send_to_test_peers(&state);
    listed("Pheldwatch", "awayhost");
    state.lan_discovery.seed_peers_for_test(vec![polled_just_now("awayhost", &nothing_there())]);
    // What the relay's taking the copy sent at once leaves behind.
    relay_watch::seed_for_test("tester", "pheldwatch", "inj-held-watch", Some("req-held-watch"));
    let (req, _) = request("Pheldwatch", "req-held-watch");
    let answer = crate::server::reactive::deliver(&state, ReactiveAuthVia::FullAuthKey, "", req).await;
    assert_eq!(answer["held"], serde_json::json!(true), "{answer}");
    assert!(!relay_watch::owes_note_for_test("inj-held-watch"), "no note telling its sender to send it again");

    relay_watch::end_for_test("inj-held-watch");
    let told = crate::server::app_api::message_receipt::answer_for(&state.mstore, "tester", "inj-held-watch").ok().unwrap();
    assert_eq!(told["state"], "held", "{told}");
}

/// A sender may name its message itself, also with the ending a second relay copy gets.
#[tokio::test]
async fn a_held_message_whose_own_id_ends_like_a_second_copy_is_found() {
    use crate::muxbus::relay_watch;
    let state = test_state();
    let _wan = may_send_to_test_peers(&state);
    listed("Pheldsuffix", "gonehost");
    state.lan_discovery.seed_peers_for_test(vec![polled_just_now("gonehost", &nothing_there())]);
    relay_watch::seed_for_test("tester", "pheldsuffix", "inj-held-suffix", Some("req-try-again"));
    let (req, _) = request("Pheldsuffix", "req-try-again");
    let answer = crate::server::reactive::deliver(&state, ReactiveAuthVia::FullAuthKey, "", req).await;
    assert_eq!(answer["held"], serde_json::json!(true), "{answer}");
    relay_watch::end_for_test("inj-held-suffix");
    let told = crate::server::app_api::message_receipt::answer_for(&state.mstore, "tester", "inj-held-suffix").ok().unwrap();
    assert_eq!(told["state"], "held", "{told}");
}

#[test]
fn the_lan_copy_takes_the_id_of_a_second_relay_copy_still_waiting() {
    let (req, _) = request("Plansecond", "req-lan-second");
    let row = crate::server::jekt_hold::held_row(&req, "req-lan-second".into(), agentmux_common::time::now_ms());
    assert_eq!(lan_id(&row), "req-lan-second");
    crate::muxbus::relay_watch::seed_for_test("tester", "plansecond", "inj-lan-second", Some("req-lan-second-again"));
    assert_eq!(lan_id(&row), "req-lan-second-again", "the receiver takes the two as one");
}

#[tokio::test]
async fn a_held_message_the_relay_takes_later_is_still_held() {
    use crate::server::reactive::CloudVerdict;
    let (req, _) = request("Prelaylater", "req-relay-later");
    let row = crate::server::jekt_hold::held_row(&req, "req-relay-later".into(), agentmux_common::time::now_ms());
    let taken = over_relay(&row, |_| async { CloudVerdict::Accepted(serde_json::json!({})) }).await;
    assert_eq!(taken, Sent::Kept, "the relay having a copy says nothing of the agent");
    // Its first copy ran out unpicked, and the relay takes the second.
    let again = over_relay(&row, |req: InjectionRequest| async move {
        match req.request_id.as_deref() {
            Some("req-relay-later-again") => CloudVerdict::Accepted(serde_json::json!({})),
            _ => CloudVerdict::KeyUsed,
        }
    })
    .await;
    assert_eq!(again, Sent::Kept);
}

#[tokio::test]
async fn the_sender_of_a_held_message_is_told_once_it_is_back_that_it_arrived() {
    let state = test_state();
    let _wan = may_send_to_test_peers(&state);
    let handler = crate::backend::reactive::get_global_handler();
    listed("Pheldtold", "backsoon");
    state.lan_discovery.seed_peers_for_test(vec![polled_just_now("backsoon", &nothing_there())]);
    let (mut req, _) = request("Pheldtold", "req-held-told");
    req.source_agent = Some("Heldsender".into());
    let answer = crate::server::reactive::deliver(&state, ReactiveAuthVia::FullAuthKey, "", req).await;
    assert_eq!(answer["held"], serde_json::json!(true), "{answer}");
    let msg = answer["request_id"].as_str().unwrap().to_string();
    let receipt = |from: &str| crate::server::app_api::message_receipt::answer_for(&state.mstore, from, &msg).unwrap();
    assert_eq!(receipt("heldsender")["state"], "held");

    // The other computer is back, and the sender is not running when its message arrives.
    state.lan_discovery.seed_peers_for_test(vec![polled_just_now("backsoon", &peer_that_takes_it().await)]);
    state.lan_discovery.evict_agent("Pheldtold");
    replay_pass(&state).await;
    assert!(state.mstore.jekt_held_for_target("peer:pheldtold", 10).unwrap().is_empty(), "it was sent");
    assert_eq!(receipt("heldsender")["state"], "delivered");
    assert_eq!(receipt("someoneelse")["state"], "unknown", "another agent is told nothing of it");
    assert_eq!(state.mstore.jekt_peer_ends_untold(10).unwrap().len(), 1, "it waits for its sender");

    handler.register_agent("heldsender", "held-sender-block", None).unwrap();
    replay_pass(&state).await;
    assert!(handler.holds_system_note("heldsender", ENDS_KEY), "told when it is back");
    assert_eq!(state.mstore.jekt_peer_ends_untold(10).unwrap().len(), 1, "not told while the note only waits");
    crate::backend::reactive::held_notes::attach("held-sender-block", "x").1.delivered();
    assert!(state.mstore.jekt_peer_ends_untold(10).unwrap().is_empty(), "told once the note has gone");
    replay_pass(&state).await;
    assert!(!handler.holds_system_note("heldsender", ENDS_KEY), "and only once");
}

#[tokio::test]
async fn a_held_message_that_expires_is_recorded_as_expired() {
    let state = test_state();
    listed("Pheldlate", "farbox");
    let (req, resp) = request("Pheldlate", "req-held-late");
    hold_for_down_peer(&state, ReactiveAuthVia::FullAuthKey, &req, &resp, "").await.unwrap();
    // Past the 24 h hold and the sender's own limit, the local pass is what drops it.
    let long_after = agentmux_common::time::now_ms() + 3 * 24 * 60 * 60 * 1000;
    state.mstore.jekt_held_delete_expired(long_after).unwrap();
    let ended = state.mstore.jekt_peer_ends_untold(10).unwrap();
    assert_eq!(ended.iter().map(|e| (e.request_id.as_str(), e.state.as_str(), e.from.as_str())).collect::<Vec<_>>(), vec![("req-held-late", "expired", "tester")]);
}

#[tokio::test]
async fn a_sender_hears_of_every_ending_however_many_there_are() {
    let state = test_state();
    listed("Pmanyends", "farbox");
    for i in 0..12 {
        let (mut req, resp) = request("Pmanyends", &format!("req-many-{i:02}"));
        req.source_agent = Some("manyends".into());
        hold_for_down_peer(&state, ReactiveAuthVia::FullAuthKey, &req, &resp, "").await.unwrap();
    }
    for row in state.mstore.jekt_held_for_target("peer:pmanyends", 20).unwrap() {
        settle(&state, &row, Sent::Delivered).await;
    }
    crate::backend::reactive::get_global_handler().register_agent("manyends", "many-ends-block", None).unwrap();
    replay_pass(&state).await;
    let (told, _taken) = crate::backend::reactive::held_notes::attach("many-ends-block", "x");
    assert!((0..12).all(|i| told.contains(&format!("req-many-{i:02}"))), "{told}");
}

#[tokio::test]
async fn an_answer_that_arrives_after_the_hold_ran_out_says_delivered() {
    let state = test_state();
    listed("Prace", "farbox");
    let (req, resp) = request("Prace", "req-race");
    hold_for_down_peer(&state, ReactiveAuthVia::FullAuthKey, &req, &resp, "").await.unwrap();
    let row = state.mstore.jekt_held_for_target("peer:prace", 10).unwrap().remove(0);
    state.mstore.jekt_held_delete_expired(agentmux_common::time::now_ms() + 3 * 24 * 60 * 60 * 1000).unwrap();
    settle(&state, &row, Sent::Delivered).await;
    assert_eq!(state.mstore.jekt_peer_message("tester", "req-race").unwrap().map(|m| m.1).as_deref(), Some("delivered"));
}

#[tokio::test]
async fn an_ending_is_told_again_until_its_note_has_gone_to_the_sender() {
    use crate::backend::reactive::held_notes;
    let state = test_state();
    let handler = crate::backend::reactive::get_global_handler();
    listed("Pnotelost", "farbox");
    let (mut req, resp) = request("Pnotelost", "req-note-lost");
    req.source_agent = Some("notelost".into());
    hold_for_down_peer(&state, ReactiveAuthVia::FullAuthKey, &req, &resp, "").await.unwrap();
    let row = state.mstore.jekt_held_for_target("peer:pnotelost", 10).unwrap().remove(0);
    settle(&state, &row, Sent::Delivered).await;
    let block = "note-lost-block";
    handler.register_agent("notelost", block, None).unwrap();
    replay_pass(&state).await;
    // The note is lost before the sender's next turn, as with a restart or newer notes pushing it out.
    held_notes::forget_key(block, ENDS_KEY);
    replay_pass(&state).await;
    assert!(handler.holds_system_note("notelost", ENDS_KEY), "told again");
    // Out with a message that has not gone yet: not held a second time.
    let (_, out) = held_notes::attach(block, "x");
    replay_pass(&state).await;
    assert!(!handler.holds_system_note("notelost", ENDS_KEY), "it is on its way");
    drop(out);
    assert!(handler.holds_system_note("notelost", ENDS_KEY), "the message did not go");
    let (text, out) = held_notes::attach(block, "y");
    assert!(text.contains("req-note-lost"), "{text}");
    out.delivered();
    replay_pass(&state).await;
    assert!(state.mstore.jekt_peer_ends_untold(10).unwrap().is_empty());
    assert!(!handler.holds_system_note("notelost", ENDS_KEY));
}

#[tokio::test]
async fn a_message_passed_on_after_the_hold_ran_out_is_not_called_expired() {
    let state = test_state();
    listed("Ppassed", "farbox");
    let (req, resp) = request("Ppassed", "req-passed");
    hold_for_down_peer(&state, ReactiveAuthVia::FullAuthKey, &req, &resp, "").await.unwrap();
    let row = state.mstore.jekt_held_for_target("peer:ppassed", 10).unwrap().remove(0);
    state.mstore.jekt_held_delete_expired(agentmux_common::time::now_ms() + 3 * 24 * 60 * 60 * 1000).unwrap();
    settle(&state, &row, Sent::Gone).await;
    assert_eq!(state.mstore.jekt_peer_message("tester", "req-passed").unwrap().map(|m| m.1).as_deref(), Some("passed on"));
}

/// An ending recorded straight into the store: `from`'s message `id`, ended `delivered` at `at_ms`.
fn ended_at(state: &AppState, from: &str, id: &str, at_ms: i64) {
    let (mut req, resp) = request("Pflood", id);
    req.source_agent = Some(from.into());
    let mut row = crate::server::jekt_hold::held_row(&req, resp.request_id.clone(), at_ms);
    row.target_uid = peer_key("pflood");
    state.mstore.jekt_held_insert(&row).unwrap();
    state.mstore.jekt_peer_end_record(id, "delivered", at_ms).unwrap();
    state.mstore.jekt_held_delete(id).unwrap();
}

#[tokio::test]
async fn senders_that_never_take_another_turn_do_not_hide_a_newer_ending() {
    let state = test_state();
    let start = agentmux_common::time::now_ms() - 60_000;
    for i in 0..1000 {
        ended_at(&state, "floodgone", &format!("req-flood-{i:04}"), start + i);
    }
    ended_at(&state, "floodlater", "req-flood-newer", start + 2000);
    let handler = crate::backend::reactive::get_global_handler();
    handler.register_agent("floodlater", "flood-later-block", None).unwrap();
    replay_pass(&state).await;
    let (text, _out) = crate::backend::reactive::held_notes::attach("flood-later-block", "x");
    assert!(text.contains("req-flood-newer"), "{text}");
}

#[tokio::test]
async fn a_message_the_outbox_delivers_is_told_to_the_sender_that_was_told_to_wait() {
    use crate::backend::jekt_receipts;
    let state = test_state();
    let now = agentmux_common::time::now_secs();
    let (arrives, fails) = ("req-outbox-arrives", "req-outbox-fails");
    for msg in [arrives, fails] {
        jekt_receipts::record(msg, "hash-1", "outboxsender", "poutbox", None, now);
        jekt_receipts::put_in_outbox(msg, now + 300, true, 0);
        let (mut req, resp) = request("Poutbox", msg);
        req.source_agent = Some("outboxsender".into());
        still_waiting(&state, &req, &resp, now + 300).await;
    }
    let handler = crate::backend::reactive::get_global_handler();
    handler.register_agent("outboxsender", "outbox-sender-block", None).unwrap();
    replay_pass(&state).await;
    assert!(!handler.holds_system_note("outboxsender", ENDS_KEY), "both are still on their way");

    assert!(jekt_receipts::delivered_here(arrives, now));
    assert!(jekt_receipts::refused_here(fails, Some("not_permitted"), now));
    replay_pass(&state).await;
    let (text, out) = crate::backend::reactive::held_notes::attach("outbox-sender-block", "x");
    assert!(text.contains("req-outbox-arrives to Poutbox was delivered"), "{text}");
    assert!(!text.contains(fails), "the outbox's own note tells of a bad ending: {text}");
    out.delivered();
    replay_pass(&state).await;
    assert!(!handler.holds_system_note("outboxsender", ENDS_KEY), "told once");
}

/// The sender of `req` is told that its message is still being sent.
async fn still_waiting(state: &AppState, req: &InjectionRequest, resp: &InjectionResponse, expires: i64) {
    let answer = being_sent_again(state, req, resp, "otherbox", expires).await.expect("held");
    assert_eq!(answer["held"], true, "{answer}");
}

/// A peer that takes a message and answers that it sent it on to the cloud relay.
async fn peer_that_passes_it_on() -> String {
    let queued = crate::muxbus::relay_watch::queued_answer("req-queued-on".into(), Some(true), vec![], Some(1800), 7);
    let app = axum::Router::new()
        .route("/agentmux/reactive/agent", axum::routing::get(|| async { axum::Json(serde_json::json!({})) }))
        .route("/agentmux/reactive/inject", axum::routing::post(move || { let queued = queued.clone(); async move { axum::Json(queued) } }));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap().to_string();
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    addr
}

#[tokio::test]
async fn a_held_message_the_peer_only_passed_on_is_not_told_as_delivered() {
    let state = test_state();
    let _wan = may_send_to_test_peers(&state);
    listed("Ppassedon", "relayed");
    state.lan_discovery.seed_peers_for_test(vec![polled_just_now("relayed", &nothing_there())]);
    let (mut req, _) = request("Ppassedon", "req-passed-on");
    req.source_agent = Some("passedsender".into());
    let answer = crate::server::reactive::deliver(&state, ReactiveAuthVia::FullAuthKey, "", req).await;
    assert_eq!(answer["held"], serde_json::json!(true), "{answer}");
    let msg = answer["request_id"].as_str().unwrap().to_string();
    state.lan_discovery.seed_peers_for_test(vec![polled_just_now("relayed", &peer_that_passes_it_on().await)]);
    state.lan_discovery.evict_agent("Ppassedon");
    replay_pass(&state).await;
    assert!(state.mstore.jekt_held_for_target("peer:ppassedon", 10).unwrap().is_empty(), "the peer has it");
    assert_eq!(state.mstore.jekt_peer_message("passedsender", &msg).unwrap().map(|m| m.1).as_deref(), Some("passed on"));
}

#[test]
fn only_a_refusal_no_retry_changes_is_final() {
    use crate::backend::agent_availability::WaitReason;
    use crate::server::jekt_hold::with_refusal;
    let plain = serde_json::json!({ "success": false, "error": "too many messages at once" });
    for waits in [
        with_refusal(plain.clone(), WaitReason::NeedsLogin, None),
        with_refusal(plain.clone(), WaitReason::UsageLimit, Some(1)),
        serde_json::json!({ "success": false, "refused_reason": "not_running_here" }),
        plain,
    ] {
        assert!(!is_final(&waits), "{waits}");
    }
    for ends in [
        serde_json::json!({ "success": false, "reason": "not_paired" }),
        serde_json::json!({ "success": false, "refused_reason": "not_paired" }),
        serde_json::json!({ "success": false, "refused_reason": "cannot_run", "retry_when": "never" }),
    ] {
        assert!(is_final(&ends), "{ends}");
    }
}

#[test]
fn a_try_that_got_no_answer_is_remembered_whatever_is_said_later() {
    let may = remembered("", true, None);
    let later = remembered(&may, false, Some("bo needs to sign in"));
    assert!(later.starts_with(person_send::MAY_HAVE_ARRIVED) && later.ends_with("bo needs to sign in"), "{later}");
    assert_eq!(words_of(&later), "bo needs to sign in");
    assert_eq!(remembered(&later, false, None), later);
    // Words that look like a row's own state are only words.
    let odd = remembered("", false, Some("to tell|x"));
    assert!(!odd.starts_with(TO_TELL) && words_of(&odd) == "to tell|x", "{odd}");
}

/// A peer that could not take the message now said nothing about it: the message is kept and sent again, and does not count towards the
/// refusals that end the hold.
#[test]
fn a_busy_peer_does_not_use_up_the_hold() {
    assert_eq!(after_refusal(&serde_json::json!({ "success": false, "refused": true, "refused_reason": "busy" })), Sent::Later);
    assert_eq!(after_refusal(&serde_json::json!({ "success": false, "refused": true, "refused_reason": "not_paired" })), Sent::Refused);
    assert_eq!(after_refusal(&serde_json::json!({ "success": false, "error": "no" })), Sent::Refused);
    assert_eq!(after_refusal(&serde_json::json!({ "success": false, "held": true })), Sent::Gone);
}

#[tokio::test]
async fn a_message_only_a_resend_delivered_is_copied_into_its_senders_pane_once() {
    use crate::backend::jekt_receipts;
    let state = test_state();
    let now = agentmux_common::time::now_secs();
    let msg = "req-resend-copy";
    jekt_receipts::record(msg, "hash-1", "copysender", "pcopy", None, now);
    jekt_receipts::put_in_outbox(msg, now + 300, true, 0);
    let (mut req, resp) = request("Pcopy", msg);
    req.source_agent = Some("copysender".into());
    let kept = crate::backend::jekt_outbox::Row {
        state: jekt_receipts::to_keep(msg).unwrap(),
        request: serde_json::to_string(&req).unwrap(),
        caller_uid: String::new(),
        pin_expires: None,
        pin_reply_by: None,
        pin_quote: None,
        pin_seq: None,
        pin_chain: None,
        pin_action: None,
        told: false,
        tell: None,
    };
    state.mstore.jekt_outbox_put(msg, None, None, &serde_json::to_string(&kept).unwrap(), now).unwrap();
    still_waiting(&state, &req, &resp, now + 300).await;
    let block = "copy-sender-block";
    state.reactive_handler.register_agent("copysender", block, None).unwrap();
    let pane = || {
        let stored = state.filestore.read_file(block, crate::backend::agent_session::OUTPUT_FILE).ok().flatten().unwrap_or_default();
        String::from_utf8_lossy(&stored).matches("are you there?").count()
    };
    replay_pass(&state).await;
    assert_eq!(pane(), 0, "not there yet");
    // What a resend's answer does: the message is settled, and nothing writes a pane copy for a resend.
    assert!(jekt_receipts::delivered_here(msg, now));
    replay_pass(&state).await;
    replay_pass(&state).await;
    assert_eq!(pane(), 1);
}

#[tokio::test]
async fn a_held_message_whose_relay_copy_arrived_does_not_expire() {
    use crate::backend::jekt_receipts;
    let state = test_state();
    listed("Pgotthere", "farbox");
    let (req, resp) = request("Pgotthere", "req-got-there");
    hold_for_down_peer(&state, ReactiveAuthVia::FullAuthKey, &req, &resp, "").await.unwrap();
    let now = agentmux_common::time::now_secs();
    jekt_receipts::record("req-got-there", "hash-1", "tester", "pgotthere", None, now);
    assert!(jekt_receipts::delivered_here("req-got-there", now));
    crate::server::jekt_held::drop_expired(&state, agentmux_common::time::now_ms() + 3 * 24 * 60 * 60 * 1000).await;
    assert!(state.mstore.jekt_held_for_target("peer:pgotthere", 10).unwrap().is_empty());
    let ended = state.mstore.jekt_peer_message("tester", "req-got-there").unwrap().map(|m| m.1);
    assert_eq!(ended.as_deref(), Some("delivered"));
}

#[tokio::test]
async fn a_relay_that_does_not_answer_about_one_message_does_not_hold_up_the_sweep() {
    let state = test_state();
    listed("Pnoanswer", "farbox");
    listed("Panswered", "farbox");
    for (to, id) in [("Pnoanswer", "req-no-answer"), ("Panswered", "req-answered")] {
        let (req, resp) = request(to, id);
        hold_for_down_peer(&state, ReactiveAuthVia::FullAuthKey, &req, &resp, "").await.unwrap();
    }
    let later = agentmux_common::time::now_ms() + 3 * 24 * 60 * 60 * 1000;
    let sweep = settle_spent_asking(&state, later, std::time::Duration::from_millis(500), |row| async move {
        if row.request_id == "req-no-answer" {
            std::future::pending::<()>().await;
        }
        UsedKey::Gone
    });
    tokio::time::timeout(std::time::Duration::from_secs(30), sweep).await.expect("the sweep goes on without the answer");
    assert!(state.mstore.jekt_held_for_target("peer:panswered", 10).unwrap().is_empty());
    assert_eq!(state.mstore.jekt_held_for_target("peer:pnoanswer", 10).unwrap().len(), 1);
}
