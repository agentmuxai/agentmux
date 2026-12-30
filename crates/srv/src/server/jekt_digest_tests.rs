// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use agentmux_common::message_terms::MessageTerms;

use super::*;
use crate::server::jekt_held::replay_one;
use crate::backend::storage::jekt_held::HoldOutcome;
use crate::backend::storage::work_queue::WorkItem;

const NOW: i64 = 100_000_000;
const AFTER: i64 = 55 * 60_000;

fn status(message: &str) -> InjectionRequest {
    InjectionRequest {
        target_agent: "loap".into(),
        source_agent: Some("agentx".into()),
        audit_source_uid: "uid-x".into(),
        message: message.into(),
        reply: Some("none".into()),
        terms: Some(Box::new(MessageTerms { kind: Some("status".into()), ..Default::default() })),
        sig_verified: Some(true),
        ..Default::default()
    }
}

/// The channel store, with the digest on for `uid-l`, and an identity store that holds the task queue; the directory
/// must outlive the test.
fn stores() -> (Store, Store, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let identity = Store::open_identity_store(&dir.path().join("identity-store.db")).unwrap();
    let mstore = Store::open_in_memory().unwrap();
    let mut def = crate::backend::storage::agents::test_agent_def("uid-l", "loap", "claude", "agent", 1, "");
    mstore.agent_def_insert(&mut def).unwrap();
    crate::backend::message_digest::set(&mstore, "uid-l", true).unwrap();
    (mstore, identity, dir)
}

/// Warm, between turns, on a harness that takes messages into a turn.
fn idle() -> Receiver<'static> {
    Receiver { uid: "uid-l", slug: "loap", activity: Some((false, Some(NOW - 60_000))), joins: true, running: true, cold_after_ms: Some(AFTER) }
}

fn task(id: &str, filer_uid: &str, target_uid: &str, created_at: i64) -> WorkItem {
    WorkItem {
        id: id.into(),
        title: format!("task {id}"),
        payload: "do it".into(),
        kind: String::new(),
        target_agent: "loap".into(),
        target_group: String::new(),
        priority: 0,
        state: String::new(),
        claimed_by: String::new(),
        target_agent_uid: target_uid.into(),
        claimed_by_uid: String::new(),
        claim_expires: None,
        attempts: 0,
        max_attempts: 3,
        created_by: "agentx".into(),
        created_by_uid: filer_uid.into(),
        created_at,
        updated_at: created_at,
        not_before: None,
        result: String::new(),
    }
}

#[test]
fn a_status_waits_for_a_warm_idle_agent_whose_digest_is_on() {
    let (m, i, _d) = stores();
    let why = |to: &Receiver, marked| why_not(&m, &i, &status("the build is green"), to, false, marked, NOW);
    assert_eq!(why(&idle(), false), None);
    assert!(why(&Receiver { uid: "uid-other", ..idle() }, false).is_some(), "off unless switched on");
    assert!(why(&Receiver { activity: Some((true, Some(NOW))), ..idle() }, false).is_some(), "a turn in flight");
    assert!(why(&Receiver { activity: None, ..idle() }, false).is_some(), "nothing here can tell");
    assert!(why(&Receiver { activity: Some((false, Some(NOW - AFTER - 1))), ..idle() }, false).is_some(), "cold");
    let quiet = |ms: i64| Receiver { activity: Some((false, Some(NOW - ms))), ..idle() };
    assert!(why(&quiet(AFTER - WAIT_MS + 1), false).is_some(), "warm now, cold when the digest would go");
    assert_eq!(why(&quiet(AFTER - WAIT_MS), false), None);
    assert!(why(&Receiver { joins: false, ..idle() }, false).is_some(), "its harness queues a message as a turn of its own");
    assert!(why(&idle(), true).is_some(), "a sender that waits for its person");
    assert!(why(&Receiver { running: false, ..idle() }, false).is_some(), "stopped or crashed: the message starts it");
}

#[test]
fn a_status_that_only_names_a_task_in_hand_waits_and_one_that_hands_it_over_does_not() {
    let (m, i, _d) = stores();
    i.work_queue_enqueue(&task("t1", "uid-z", "uid-l", 1)).unwrap();
    let num = i.work_card_create("t1", &Default::default(), 1).unwrap();
    let goes = |i: &Store| why_not(&m, i, &status(&format!("#{num} is done")), &idle(), false, false, NOW);
    assert!(goes(&i).is_some(), "not taken yet: the message hands it over");
    let mine = crate::backend::storage::work_queue::ClaimFilter { kind: None, agent_id: "loap".into(), agent_uid: "uid-l".into(), groups: Vec::new() };
    assert!(i.work_queue_claim(&mine, NOW, 60_000).unwrap().is_some());
    assert_eq!(goes(&i), None, "already in hand: naming it does neither");
    // Said in the task term, the same rule.
    let mut termed = status("done");
    termed.terms.as_mut().unwrap().task = Some(format!("#{num}"));
    assert_eq!(why_not(&m, &i, &termed, &idle(), false, false, NOW), None);
}

#[test]
fn a_row_kept_for_a_digest_carries_the_expiry_and_the_kind_of_its_envelope() {
    let mut req = status("done");
    req.terms.as_mut().unwrap().expires_in = Some(3600);
    let row = keep_for_digest(crate::server::jekt_hold::held_row(&req, "r1".into(), NOW), &req, NOW);
    assert!(row.is_digest());
    assert_eq!(row.sender_expires_at_ms, Some(NOW + 3_600_000));
    assert_eq!(row.wan_json, r#"{"no_reply":true}"#, "made here: no envelope, so no kind to keep, only that no reply was wanted");
    req.v2 = Some(crate::backend::jekt_v2::Delivery { kind: "result", reply: "none", priority: "normal", expires: None, due: None, quote: None, service: None, order: None, chain: None });
    let row = keep_for_digest(crate::server::jekt_hold::held_row(&req, "r2".into(), NOW), &req, NOW);
    let back = crate::backend::reactive::held_request::request_from_held(&row);
    assert_eq!(back.v2.as_ref().map(|d| d.kind), Some("result"));
    assert_eq!(back.reply.as_deref(), Some("none"));
}

fn waiting(m: &Store, id: &str, sent_at_ms: i64) {
    let mut row = crate::server::jekt_hold::held_row(&status("done"), id.into(), sent_at_ms);
    row.target_uid = "uid-l".into();
    let row = keep_for_digest(row, &status("done"), sent_at_ms);
    assert_eq!(m.jekt_held_insert(&row).unwrap(), HoldOutcome::Held);
}

#[test]
fn the_digest_opens_at_ten_minutes_at_eight_messages_with_a_turn_or_when_switched_off() {
    let (m, _i, _d) = stores();
    let is_open = |activity, joins, now| open(&m, "uid-l", activity, joins, now);
    assert!(!is_open(Some((false, None)), true, NOW), "nothing waits");
    waiting(&m, "r0", NOW);
    assert!(!is_open(Some((false, None)), true, NOW + WAIT_MS - 1));
    assert!(is_open(Some((false, None)), true, NOW + WAIT_MS), "ten minutes");
    assert!(is_open(Some((true, None)), true, NOW), "a turn in flight");
    assert!(is_open(Some((false, None)), false, NOW), "its harness changed: nothing is left waiting for a join");
    for n in 1..8 {
        assert!(!is_open(Some((false, None)), true, NOW), "{n}");
        waiting(&m, &format!("r{n}"), NOW);
    }
    assert!(is_open(Some((false, None)), true, NOW), "eight");
    crate::backend::message_digest::set(&m, "uid-l", false).unwrap();
    assert!(is_open(Some((false, None)), true, NOW), "switched off: what waits goes");
}

#[test]
fn the_answer_says_it_waits_and_until_when() {
    let a = answer("loap", "req-1", 1234);
    assert_eq!(a["held"], true);
    assert_eq!(a["held_reason"], "digest");
    assert_eq!(a["deliver_by_ms"], 1234);
    assert!(a["error"].as_str().unwrap().contains("urgent: true"), "{a}");
    let (m, _i, _d) = stores();
    waiting(&m, "r0", NOW);
    assert_eq!(stored(&m, "uid-l", NOW + 5_000), NOW + WAIT_MS, "the oldest message's ten minutes");
}

/// Stopped between a delivery and the removal of its row: the next start removes the row and delivers nothing.
#[tokio::test]
async fn a_delivered_digest_row_left_by_a_stop_is_not_delivered_again() {
    let state = crate::server::tests::test_state();
    let now = agentmux_common::time::now_ms();
    let mut row = crate::server::jekt_hold::held_row(&status("done"), "req-twice".into(), now);
    row.target_uid = "uid-twice".into();
    let row = keep_for_digest(row, &status("done"), now);
    state.mstore.jekt_held_insert(&row).unwrap();
    let seconds = agentmux_common::time::now_secs();
    state.mstore.jekt_seen_record("!digest", "uid-twice", "req-twice", seconds + 3600, seconds).unwrap();

    assert_eq!(replay_one(&state, row).await, ReplayOutcome::Taken);
    assert!(state.mstore.jekt_held_for_target("uid-twice", 10).unwrap().is_empty(), "the row is gone");
}

/// Whether the row was delivered can't be read: it is kept for a later pass, uncounted, and is not delivered on a guess.
#[tokio::test]
async fn a_digest_row_waits_while_the_record_of_deliveries_cannot_be_read() {
    let mut state = crate::server::tests::test_state();
    // Its agent runs and would be given the row.
    state.reactive_handler = Box::leak(Box::new(crate::backend::reactive::handler::ReactiveHandler::new()));
    let given = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let count = given.clone();
    state.reactive_handler.set_message_sender(std::sync::Arc::new(move |_, _, _, _, _| {
        count.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Ok(crate::backend::reactive::types::SenderDelivery::Delivered)
    }));
    state.reactive_handler.register_agent_full("unread", "block-unread", None, 0, None, Some("uid-unread"), "test").unwrap();
    let now = agentmux_common::time::now_ms();
    let mut row = crate::server::jekt_hold::held_row(&status("done"), "req-unread".into(), now);
    row.target_uid = "uid-unread".into();
    let row = keep_for_digest(row, &status("done"), now);
    state.mstore.jekt_held_insert(&row).unwrap();
    state.mstore.vault_run_sql_for_tests("CREATE TABLE db_jekt_seen (unrelated TEXT);");

    assert_eq!(replay_one(&state, row.clone()).await, ReplayOutcome::Deferred);
    let kept = state.mstore.jekt_held_for_target("uid-unread", 10).unwrap();
    assert_eq!((kept.len(), kept[0].attempts), (1, 0), "kept, and not counted as a failed try");
    let times_given = || given.load(std::sync::atomic::Ordering::SeqCst);
    assert_eq!(times_given(), 0);

    // Readable again, and it was delivered: removed.
    state.mstore.vault_run_sql_for_tests("DROP TABLE db_jekt_seen;");
    let seconds = agentmux_common::time::now_secs();
    state.mstore.jekt_seen_record("!digest", "uid-unread", "req-unread", seconds + 3600, seconds).unwrap();
    assert_eq!(replay_one(&state, row).await, ReplayOutcome::Taken);
    assert_eq!(times_given(), 0);
}

/// A persistent agent that was registered and never started (the state after a restart) has no process.
#[test]
fn a_persistent_agent_that_never_started_has_no_process() {
    use crate::backend::blockcontroller::{self, persistent::PersistentSubprocessController};
    let block_id = "block-digest-never-started";
    let controller = PersistentSubprocessController::new("tab".into(), block_id.into(), None, None, None, None);
    blockcontroller::register_controller(block_id, std::sync::Arc::new(controller));
    assert!(joins_running_turns(block_id), "a persistent one");
    assert!(!has_a_process(block_id));
    blockcontroller::delete_controller(block_id);
}
