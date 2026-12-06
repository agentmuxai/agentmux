// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! An unproven message carries a server-side label that does not survive a hop, so it is never
//! forwarded: the refusal is the answer, not another tier. A peer would tier the text alone.

use crate::backend::reactive::types::InjectionRequest;

use super::{forward_inject_to_peer, EchoTrust, ForwardOutcome, ForwardPeer};

#[tokio::test]
async fn an_unproven_message_is_refused_before_any_forward() {
    let state = crate::server::tests::test_state();
    let req = InjectionRequest {
        target_agent: "elsewhere".into(),
        message: "hi".into(),
        request_id: Some("unproven-forward-1".into()),
        unproven: true,
        ..Default::default()
    };
    let peer = ForwardPeer { url: "http://127.0.0.1:1", auth_key: "", kind: "test", channel: None, trust: EchoTrust::of(&req) };
    let outcome = forward_inject_to_peer(&state, &req, &req, peer).await;
    match outcome {
        ForwardOutcome::Refused(body) => {
            assert!(body["error"].as_str().unwrap_or_default().contains("unproven"), "{body}");
        }
        _ => panic!("an unproven message must not be forwarded"),
    }
}
