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
        files_json: String::new(),
        sent_at_ms: agentmux_common::time::now_ms() - 1_000,
        expires_at_ms: agentmux_common::time::now_ms() + crate::backend::storage::jekt_held::HELD_TTL_MS,
        sender_expires_at_ms: None,
        attempts: 0,
        last_error: String::new(),
        hold_reason: String::new(),
        wan_json: String::new(),
    }
}

#[tokio::test]
async fn inbox_returns_the_marker_and_marks_read_while_peek_does_not() {
    let state = crate::server::tests::test_state();
    state.mstore.jekt_held_insert(&held("inbox-1", "uid-inbox", "hello there", "", Some(true))).unwrap();
    let now = agentmux_common::time::now_ms();

    let peeked = inbox(&state, "uid-inbox", true).await.unwrap();
    assert_eq!(peeked.count, 1);
    assert_eq!(peeked.messages[0].msgid, "inbox-1");
    assert_eq!(peeked.messages[0].status, "unread");
    assert!(peeked.messages[0].marker.contains("hello there"), "{}", peeked.messages[0].marker);
    assert!(peeked.messages[0].marker.contains("TRUST=host-verified"), "{}", peeked.messages[0].marker);
    assert_eq!(state.mstore.jekt_held_unread_for_target("uid-inbox", 10, now).unwrap().len(), 1, "peek marked nothing read");

    let read = inbox(&state, "uid-inbox", false).await.unwrap();
    assert_eq!(read.count, 1);
    assert_eq!(read.messages[0].status, "read");
    assert!(state.mstore.jekt_held_unread_for_target("uid-inbox", 10, now).unwrap().is_empty(), "reading consumes it");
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

    let again = inbox(&state, "uid-req", false).await.unwrap();
    assert_eq!(again.count, 1, "inbox shows it again, still withheld");
    assert!(!again.messages[0].marker.contains("hunter2"));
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
}
