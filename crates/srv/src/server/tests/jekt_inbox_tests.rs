// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `Message inbox` / `Message peek` — the pull side of the tmux support spec
//! §7.2 and §7.5 (`server::jekt_inbox`).

use super::*;
use crate::backend::storage::jekt_held::HeldJekt;

fn held(id: &str, uid: &str, message: &str, tier: &str, sig: Option<bool>) -> HeldJekt {
    HeldJekt {
        request_id: id.into(),
        target_uid: uid.into(),
        target_agent: "agenty".into(),
        source_agent: "sender".into(),
        audit_source_uid: "uid-sender".into(),
        message: message.into(),
        priority: "normal".into(),
        jekt_tier: tier.into(),
        delivery_tier: "host".into(),
        sig_verified: sig,
        reagent_verified: None,
        lan_verified: None,
        channel_verified: None,
        is_transcript_request: false,
        transcript_request_escalate_forced: false,
        read_at_ms: 0,
        claimed_at_ms: 0,
        claimed_by: String::new(),
        unproven: false,
        files_json: String::new(),
        sent_at_ms: agentmux_common::time::now_ms() - 1_000,
        expires_at_ms: agentmux_common::time::now_ms() + agentmux_common::jekt_windows::HELD_TTL_MS,
        sender_expires_at_ms: None,
        attempts: 0,
        last_error: String::new(),
        hold_reason: String::new(),
        wan_json: String::new(),
    }
}

/// Reading does not mark by itself: the message stays unread until the reader acknowledges it,
/// so a lost answer leaves it for the next read instead of losing it.
#[tokio::test]
async fn inbox_returns_the_marker_and_a_lost_answer_leaves_it_unread() {
    let state = crate::server::tests::test_state();
    state.mstore.jekt_held_insert(&held("inbox-1", "uid-inbox", "hello there", "", Some(true))).unwrap();
    let now = agentmux_common::time::now_ms();

    let first = inbox(&state, "uid-inbox", false).await.unwrap();
    assert_eq!(first.count, 1);
    assert_eq!(first.messages[0].msgid, "inbox-1");
    assert_eq!(first.messages[0].status, "unread");
    assert!(first.messages[0].marker.contains("hello there"), "{}", first.messages[0].marker);
    assert!(first.messages[0].marker.contains("TRUST=host-verified"), "{}", first.messages[0].marker);
    assert_eq!(state.mstore.jekt_held_unread_for_target("uid-inbox", 10, now).unwrap().len(), 1, "reading marks nothing");
    assert!(
        !state.mstore.jekt_held_claim_for_replay("inbox-1", now).unwrap(),
        "the reader's inbox claimed it, so the replay cannot deliver it before the ack"
    );

    // The answer never reached the reader: a retry returns the same message.
    let retry = inbox(&state, "uid-inbox", false).await.unwrap();
    assert_eq!(retry.count, 1);

    // The reader acks it: now it is marked read, kept for its expiry, and gone from the inbox.
    assert_eq!(mark_read(&state, "uid-inbox", vec!["inbox-1".to_string()]).await.unwrap(), 1);
    assert!(inbox(&state, "uid-inbox", false).await.unwrap().messages.is_empty(), "an acked message is not returned");
    assert_eq!(state.mstore.jekt_held_unread_for_target("uid-inbox", 10, now).unwrap().len(), 0);
}

#[tokio::test]
async fn an_escalate_required_message_is_withheld_and_kept_for_the_person() {
    let state = crate::server::tests::test_state();
    state.mstore.jekt_held_insert(&held("requ-1", "uid-req", "the secret is hunter2", "sensitive", None)).unwrap();
    let now = agentmux_common::time::now_ms();

    let first = inbox(&state, "uid-req", false).await.unwrap();
    assert_eq!(first.count, 1);
    assert_eq!(first.messages[0].status, "waiting for the person");
    assert!(first.messages[0].marker.contains("ESCALATE=required"), "{}", first.messages[0].marker);
    assert!(!first.messages[0].marker.contains("hunter2"), "the body is never released: {}", first.messages[0].marker);
    assert_eq!(state.mstore.jekt_held_unread_for_target("uid-req", 10, now).unwrap().len(), 1, "kept for the person's decision");
    assert!(
        state.mstore.jekt_held_claim_for_replay("requ-1", now).unwrap(),
        "a withheld message is not held by the reader's claim"
    );
    state.mstore.jekt_held_release_claim("requ-1").unwrap();

    // The reader has not been given the body, so it is never acknowledged: the inbox shows it again.
    let again = inbox(&state, "uid-req", false).await.unwrap();
    assert_eq!(again.count, 1, "inbox shows it again, still withheld");
    assert!(!again.messages[0].marker.contains("hunter2"));
    assert_eq!(again.messages[0].status, "waiting for the person");
}

/// A withheld message's file list is withheld too: it is built from sender-chosen names and local
/// paths, and the person has released neither.
#[tokio::test]
async fn a_withheld_message_with_files_shows_neither_its_body_nor_its_files() {
    let state = crate::server::tests::test_state();
    let mut row = held("requ-files", "uid-req", "the secret is hunter2", "sensitive", None);
    row.files_json = serde_json::to_string(&vec![agentmux_common::jekt_files::JektFile {
        sha256: "ab".repeat(32),
        name: "sender-controlled-name.txt".into(),
        size: 3,
    }])
    .unwrap();
    state.mstore.jekt_held_insert(&row).unwrap();

    let inbox = inbox(&state, "uid-req", false).await.unwrap();
    assert_eq!(inbox.count, 1);
    assert_eq!(inbox.messages[0].status, "waiting for the person");
    assert!(!inbox.messages[0].marker.contains("hunter2"), "{}", inbox.messages[0].marker);
    assert!(!inbox.messages[0].marker.contains("sender-controlled-name"), "{}", inbox.messages[0].marker);
    assert!(!inbox.messages[0].marker.contains("FILES="), "{}", inbox.messages[0].marker);
    assert_eq!(
        mark_read(&state, "uid-req", vec![inbox.messages[0].msgid.clone()]).await.unwrap(),
        0,
        "a withheld id cannot be acknowledged away"
    );
    assert_eq!(state.mstore.jekt_held_unread_for_target("uid-req", 10, agentmux_common::time::now_ms()).unwrap().len(), 1);
}

#[tokio::test]
async fn an_empty_inbox_says_nothing_is_waiting() {
    let state = crate::server::tests::test_state();
    let inbox = inbox(&state, "uid-nobody", false).await.unwrap();
    assert_eq!(inbox, Inbox { count: 0, messages: Vec::new() });
}

#[tokio::test]
async fn another_agents_message_is_not_in_this_inbox() {
    let state = crate::server::tests::test_state();
    state.mstore.jekt_held_insert(&held("other-1", "uid-other", "not yours", "", Some(true))).unwrap();
    let inbox = inbox(&state, "uid-inbox", false).await.unwrap();
    assert_eq!(inbox.count, 0);
    // And this agent cannot acknowledge another's message.
    assert_eq!(mark_read(&state, "uid-inbox", vec!["other-1".to_string()]).await.unwrap(), 0);
    assert_eq!(state.mstore.jekt_held_unread_for_target("uid-other", 10, agentmux_common::time::now_ms()).unwrap().len(), 1);
}

#[tokio::test]
async fn reading_a_held_urgent_resend_tells_the_senders_of_the_copies_it_replaced() {
    use crate::backend::jekt_receipts::{take_waiting, tell_when_resent, Owed};
    let state = crate::server::tests::test_state();
    state.mstore.jekt_held_insert(&held("resend-read", "uid-resend", "hello there", "", Some(true))).unwrap();
    let owed = Owed { msg: "m-replaced".into(), env: "hash".into(), from: "loap".into(), to: "agentx".into(), ..Default::default() };
    tell_when_resent("resend-read", vec![owed]);
    assert_eq!(mark_read(&state, "uid-resend", vec!["resend-read".to_string()]).await.unwrap(), 1);
    assert_eq!(take_waiting("resend-read"), vec![], "told when the resend was read, and only then");
}

/// The runtime row counts the messages AgentMux holds for an agent, unread only: what the pane's one
/// "agent can't run" panel counts beside its own held messages, so a leader sees a no-pane worker's
/// waiting messages (the agent pane's one can't-run panel, §10). Counts only: no body, no sender.
#[tokio::test]
async fn the_runtime_row_counts_the_messages_held_for_an_agent() {
    let state = crate::server::tests::test_state();
    let mut def = crate::backend::storage::agents::test_agent_def("uid-held", "Held", "claude", "host", 1, "");
    state.mstore.agent_def_insert(&mut def).unwrap();
    let mut other = crate::backend::storage::agents::test_agent_def("uid-other", "Other", "claude", "host", 1, "");
    state.mstore.agent_def_insert(&mut other).unwrap();
    let mut none = crate::backend::storage::agents::test_agent_def("uid-none", "None", "claude", "host", 1, "");
    state.mstore.agent_def_insert(&mut none).unwrap();
    state.mstore.jekt_held_insert(&held("held-1", "uid-held", "one", "", Some(true))).unwrap();
    state.mstore.jekt_held_insert(&held("held-2", "uid-held", "two", "quota", Some(true))).unwrap();
    state.mstore.jekt_held_insert(&held("held-3", "uid-other", "three", "", Some(true))).unwrap();
    let now = agentmux_common::time::now_ms_u64();
    let row = |id: &str| crate::server::agent_runtime::list(&state, now).into_iter().find(|r| r.agent_id == id).unwrap();

    assert_eq!(row("uid-held").held_for_you, Some(2), "both of its messages, whichever reason they are held for");
    assert_eq!(row("uid-other").held_for_you, Some(1), "another agent's message never counts here");
    assert_eq!(row("uid-none").held_for_you, None, "nothing held is absent, not a zero");

    let now_i = agentmux_common::time::now_ms();
    assert_eq!(state.mstore.jekt_held_mark_read("uid-held", &["held-1".to_string()], now_i).unwrap(), 1);
    assert_eq!(row("uid-held").held_for_you, Some(1), "a read message is no longer waiting");
}

/// A row that stands for two copies settles both when the agent reads it: each sender is owed its own receipt.
#[tokio::test]
async fn reading_a_merged_row_tells_every_copys_sender_it_was_delivered() {
    use crate::backend::jekt_dedup::{answer_for, attach_store, Answer};
    let state = crate::server::tests::test_state();
    // The record receipts are noted in is one per process: whichever store it has, it is the one asked below.
    attach_store(state.mstore.clone());
    let now = agentmux_common::time::now_ms();
    for (id, msg) in [("merged-1", "inbox-merged-msg-1"), ("merged-2", "inbox-merged-msg-2")] {
        let wan_json = serde_json::json!({ "owed": { "msg": msg, "env": "env", "from": "agenty", "to": "sender", "digest": "digest", "expires": null } }).to_string();
        let copy = HeldJekt { wan_json, ..held(id, "uid-merged", "one set of words", "", Some(true)) };
        state.mstore.jekt_held_insert_once(&copy, now).unwrap();
    }
    assert_eq!(inbox(&state, "uid-merged", false).await.unwrap().count, 1, "kept as one row");

    assert_eq!(mark_read(&state, "uid-merged", vec!["merged-1".into()]).await.unwrap(), 1);
    for msg in ["inbox-merged-msg-1", "inbox-merged-msg-2"] {
        let answer = answer_for("sender", "agenty", msg, "digest", "env-again", agentmux_common::time::now_secs()).unwrap();
        assert!(matches!(answer, Answer::Receipt { state: crate::backend::jekt_receipts::State::Delivered, .. }), "{msg}: {answer:?}");
    }
}
