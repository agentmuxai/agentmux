// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The relay's steps on an install as it is: this instance's records in one store, what all of them share in another.

use std::sync::Arc;

use super::*;
use crate::backend::storage::store::Store;
use crate::server::jekt_hold::held_row;

/// `state` with a shared store of its own beside the instance's. The folder keeps it on disk.
pub(in crate::server) fn with_a_shared_store(mut state: AppState) -> (AppState, tempfile::TempDir) {
    let tmp = tempfile::tempdir().unwrap();
    state.id_store = Arc::new(Store::open_shared(&tmp.path().join("store.db")).unwrap());
    (state, tmp)
}

fn relayed(target: &str, id: &str, message: &str) -> InjectionRequest {
    InjectionRequest {
        target_agent: target.into(),
        message: message.into(),
        source_agent: Some("sender".into()),
        request_id: Some(id.into()),
        delivery_tier: Some("wan".into()),
        ..Default::default()
    }
}

#[tokio::test]
async fn a_kept_copy_is_gone_once_the_relayed_resend_that_replaces_it_has_landed() {
    let (state, _tmp) = with_a_shared_store(crate::server::tests::test_state());
    let now = agentmux_common::time::now_ms();
    let mut row = held_row(&relayed("qa", "kept-1", "deploy is done"), "kept-1".into(), now);
    row.target_uid = "uid-qa".into();
    row.hold_reason = crate::backend::cold_hold::REASON_IDLE.into();
    state.mstore.jekt_held_insert(&row).unwrap();
    assert_eq!(state.mstore.jekt_held_set_aside_idle_copies("uid-qa", "sender", "deploy is done", "resend-1", now).unwrap().0, 1);

    Hooks { state: state.clone() }.resend_landed(Some("resend-1"));

    assert!(state.mstore.jekt_held_unread_get("uid-qa", "kept-1").unwrap().is_none(), "left, it would be delivered a second time");
}

#[tokio::test]
async fn a_relayed_message_in_its_agents_queue_is_known_to_wait_there() {
    let (state, _tmp) = with_a_shared_store(crate::server::tests::test_state());
    let req = InjectionRequest { delivery_tier: Some("host".into()), audit_source_uid: "uid-sender".into(), ..relayed("qa", "queued-1", "hello") };
    let (_copy, ticket) = crate::backend::reactive::queued_copy::QueuedCopy::new();
    super::super::jekt_queued::keep(&state, &req, "queued-1", "uid-qa", ticket);

    let hooks = Hooks { state };
    assert!(hooks.waits_in_a_queue("queued-1"));
    assert!(!hooks.waits_in_a_queue("written-1"));
}

#[tokio::test]
async fn an_agent_set_to_ask_is_asked_about_a_transcript_request_that_came_by_the_relay() {
    let (state, _tmp) = with_a_shared_store(crate::server::tests::test_state());
    let mut def = crate::backend::storage::agents::test_agent_def("uid-asks", "Asks", "claude", "standalone", 0, "");
    def.slug = "asks".into();
    def.conversation_visibility = "ask".into();
    state.mstore.agent_def_insert(&mut def).unwrap();
    let mut req = relayed("asks", "wants-1", r#"{"type":"transcript_request","request_id":"r1","max_lines":50}"#);

    Hooks { state }.resolve_transcript_request_tier_fields(&mut req);

    assert!(req.is_transcript_request && req.transcript_request_escalate_forced);
}
