// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// A message with files asks the same rule as one without (`jekt_start::waits_for_a_start`).

use super::*;
use crate::server::jekt_start::waits_tests::registered_without_process;
use crate::server::tests::test_state;
use crate::server::ReactiveAuthVia::{FullAuthKey, LanKey};
use agentmux_common::jekt_files::JektFile;

const BYTES: &[u8] = b"eleven byte";

/// A message with one file for `to`, over `tier`.
fn with_a_file(to: &str, tier: &str, reply: Option<&str>) -> InjectionRequest {
    use sha2::Digest;
    let files = vec![JektFile { sha256: hex::encode(sha2::Sha256::digest(BYTES)), name: "notes.txt".into(), size: BYTES.len() as u64 }];
    InjectionRequest {
        target_agent: to.into(),
        message: "see the file".into(),
        source_agent: Some("sender".into()),
        request_id: Some(jekt_files::bind_msgid(&format!("m-{to}"), &files)),
        delivery_tier: Some(tier.into()),
        reply: reply.map(str::to_string),
        files: Some(files),
        ..Default::default()
    }
}

/// From another channel on this computer, as the files route takes it.
async fn refused_at_the_files_route(to: &str, stopped: bool, reply: Option<&str>) {
    let state = test_state();
    registered_without_process(&state, to, stopped).await;
    let mut reader = BYTES;
    let answer = receive(&state, FullAuthKey, "", with_a_file(to, "channel", reply), &mut reader).await;
    assert_eq!((answer["success"].as_bool(), answer["refused_reason"].as_str()), (Some(false), Some("not_running")), "{answer}");
    assert_eq!(reader.len(), BYTES.len(), "refused before a byte is read");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_message_with_files_does_not_start_an_agent_the_person_stopped() {
    refused_at_the_files_route("ag-f-stopped", true, None).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_status_with_files_does_not_start_an_agent_with_no_process() {
    refused_at_the_files_route("ag-f-down", false, Some("none")).await;
}

/// What `receive` does with a verified peer's message once its files are in the store.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_verified_peers_message_with_files_waits_for_a_stopped_agent_with_them() {
    let state = test_state();
    registered_without_process(&state, "ag-f-peer", true).await;
    let mut req = InjectionRequest { lan_verified: Some(true), ..with_a_file("ag-f-peer", "lan", None) };
    let mut replay = crate::server::reactive::replay::reserve(&mut req, agentmux_common::time::now_secs());
    let held = crate::server::jekt_hold::hold_if_waiting_for_a_start(&state, LanKey, &req, &mut replay).await.expect("it waits");
    assert_eq!((held["held"].as_bool(), held["held_reason"].as_str()), (Some(true), Some("not_running")), "{held}");
    let rows = state.mstore.jekt_held_for_target("ag-f-peer", 10).unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(serde_json::from_str::<Vec<JektFile>>(&rows[0].files_json).unwrap(), req.files.unwrap(), "held with its files");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_token_sends_a_message_with_files_only_under_its_own_name() {
    use axum::{extract::Extension, extract::State};
    let state = test_state();
    let mut def = crate::backend::storage::agents::test_agent_def("uid-ag-f-own", "ag-f-own", "claude", "agent", 1, "");
    def.slug = "ag-f-own".into();
    state.mstore.agent_def_insert(&mut def).unwrap();
    let error_for = |claimed: &'static str| {
        let state = state.clone();
        async move {
            let json = serde_json::json!({ "target_agent": "ag-f-to", "message": "hi", "source_agent": claimed }).to_string().into_bytes();
            let body = [&(json.len() as u32).to_be_bytes()[..], &json[..]].concat();
            let caller = crate::server::caller::Caller::Agent { uid: "uid-ag-f-own".into() };
            let answer = handle_reactive_inject_files(State(state), Extension(FullAuthKey), Some(Extension(caller)), None, None, axum::body::Body::from(body)).await;
            let bytes = axum::body::to_bytes(answer.into_body(), usize::MAX).await.unwrap();
            serde_json::from_slice::<serde_json::Value>(&bytes).unwrap()["error"].as_str().unwrap_or_default().to_string()
        }
    };
    assert!(error_for("ag-f-else").await.starts_with("FORBIDDEN"), "another agent's name");
    assert!(error_for("ag-f-own").await.contains("names no files"), "its own name gets past the check");
}
