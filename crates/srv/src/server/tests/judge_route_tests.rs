// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Whether the Supervisor's judge may ask a route's model: only one the route serves, on a route whose key the Vault holds.

use serde_json::json;

use crate::backend::supervisor::remote::RouteJudges;
use crate::backend::vault::{self, NewEntry};
use crate::server::judge_route::GatewayJudges;
use crate::server::tests::test_state;

#[tokio::test]
async fn a_route_model_is_ready_only_when_the_route_serves_it_and_its_key_is_in_the_vault() {
    vault::seal::use_test_key();
    let state = test_state();
    let judges = GatewayJudges::new(&state);
    assert!(!judges.ready("bedrock", "anthropic.claude-haiku-5-5"), "no key in the Vault yet");

    let entry: NewEntry = serde_json::from_value(json!({ "kind": "api-key", "label": "Bedrock API key", "parts": { "value": "judge-test-key-0000" } })).unwrap();
    vault::create(&state.identity_store, entry).unwrap();
    assert!(judges.ready("bedrock", "anthropic.claude-haiku-5-5"));
    assert!(!judges.ready("bedrock", "not-a-model"), "a model the route does not serve");
    assert!(!judges.ready("no-such-route", "anthropic.claude-haiku-5-5"), "a route the catalog does not have");
    assert!(!judges.ready("", ""));
}
