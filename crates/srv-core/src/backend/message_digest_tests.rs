// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use agentmux_common::message_terms::MessageTerms;

use super::*;
use crate::backend::reactive::types::JektTier;

const NOW: i64 = 1_000_000_000;

fn status(kind: &str) -> InjectionRequest {
    InjectionRequest {
        target_agent: "loap".into(),
        source_agent: Some("agentx".into()),
        message: "the build is green, #12 is done".into(),
        reply: Some("none".into()),
        terms: Some(Box::new(MessageTerms { kind: Some(kind.into()), ..Default::default() })),
        sig_verified: Some(true),
        ..Default::default()
    }
}

fn goes(req: &InjectionRequest) -> Option<&'static str> {
    why_at_once(req, false, NOW)
}

#[test]
fn a_status_info_or_result_that_wants_no_reply_may_wait_and_nothing_else_does() {
    for kind in ["info", "status", "result"] {
        assert_eq!(goes(&status(kind)), None, "{kind}");
    }
    for kind in ["work", "question"] {
        assert!(goes(&status(kind)).is_some(), "{kind}");
    }
    let mut no_kind = status("info");
    no_kind.terms = None;
    assert!(goes(&no_kind).is_some(), "a message with no kind goes at once, though it wants no reply");
    for reply in [None, Some("optional"), Some("required")] {
        let mut r = status("status");
        r.reply = reply.map(str::to_string);
        assert!(goes(&r).is_some(), "{reply:?}");
    }
}

#[test]
fn urgent_unproven_sensitive_and_answers_go_at_once() {
    for priority in ["urgent", "high"] {
        let mut r = status("status");
        r.priority = Some(priority.into());
        assert!(goes(&r).is_some(), "{priority}");
    }
    let mut unproven = status("status");
    unproven.sig_verified = None;
    assert!(goes(&unproven).is_some());
    assert_eq!(why_at_once(&unproven, true, NOW), None, "a proven peer on another machine may wait");
    let mut sensitive = status("status");
    sensitive.jekt_tier = Some(JektTier::Sensitive);
    assert!(goes(&sensitive).is_some());
    let mut words = status("status");
    words.message = "here is the password: hunter2".into();
    assert!(goes(&words).is_some());
    let mut answer = status("result");
    answer.in_reply_to = Some("m-1".into());
    assert!(goes(&answer).is_some());
}

#[test]
fn a_persons_words_an_action_or_what_a_row_cannot_keep_goes_at_once() {
    for terms in [
        MessageTerms { kind: Some("status".into()), quote_of: Some("1".into()), ..Default::default() },
        MessageTerms { kind: Some("status".into()), act_on: Some("m".into()), ..Default::default() },
        MessageTerms { kind: Some("status".into()), action: Some("release".into()), ..Default::default() },
    ] {
        let mut r = status("status");
        r.terms = Some(Box::new(terms.clone()));
        assert!(goes(&r).is_some(), "{terms:?}");
    }
    let envelope = |edit: fn(&mut crate::backend::jekt_v2::Delivery)| {
        let mut delivery = crate::backend::jekt_v2::Delivery { kind: "status", reply: "none", priority: "normal", expires: None, due: None, quote: None, service: None, order: None, chain: None };
        edit(&mut delivery);
        let mut r = status("status");
        r.v2 = Some(delivery);
        goes(&r)
    };
    assert_eq!(envelope(|_| {}), None, "a plain checked envelope may wait");
    assert!(envelope(|d| d.quote = Some(Box::new(crate::backend::jekt_v2::Quoted { status: "invalid", typed: None, raw: None }))).is_some());
    assert!(envelope(|d| d.chain = Some(Box::new(crate::backend::jekt_v2::Chained { status: "broken", path: String::new(), raw: serde_json::json!({}), root: None, action: None }))).is_some());
    assert!(envelope(|d| d.due = Some(Box::new(crate::backend::jekt_v2::Due { msg: "m".into(), env: "e".into(), digest: "d".into(), to: "quill".into() }))).is_some());
    assert!(envelope(|d| d.kind = "work").is_some(), "the envelope's kind counts, not the terms'");
}

#[test]
fn a_message_that_would_expire_first_goes_at_once_and_the_earliest_expiry_is_kept() {
    let mut r = status("status");
    assert_eq!(expiry_of(&r, NOW), None);
    r.terms.as_mut().unwrap().expires_in = Some(60);
    assert_eq!(expiry_of(&r, NOW), Some(NOW + 60_000));
    assert!(goes(&r).is_some(), "a minute is less than the digest waits");
    r.terms.as_mut().unwrap().expires_in = Some(3600);
    assert_eq!(goes(&r), None);
    r.expires_at_ms = Some(NOW + 1_800_000);
    assert_eq!(expiry_of(&r, NOW), Some(NOW + 1_800_000));
}

#[test]
fn the_digest_is_due_at_ten_minutes_or_eight_messages() {
    assert!(!due(1, NOW - WAIT_MS + 1, NOW));
    assert!(due(1, NOW - WAIT_MS, NOW));
    assert!(!due(7, NOW, NOW));
    assert!(due(8, NOW, NOW));
}

#[test]
fn the_setting_is_off_until_it_is_switched_on_for_the_agent() {
    let store = Store::open_in_memory().unwrap();
    let mut def = crate::backend::storage::agents::test_agent_def("uid-d", "digest-agent", "claude", "agent", 1, "");
    store.agent_def_insert(&mut def).unwrap();
    assert!(!enabled(&store, "uid-d"));
    set(&store, "uid-d", true).unwrap();
    assert!(enabled(&store, "uid-d"));
    assert!(!enabled(&store, "uid-other"));
    set(&store, "uid-d", false).unwrap();
    assert!(!enabled(&store, "uid-d"));
}
