// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `Agents routes` (`POST /api/v1/agent/routes`): the model routes a caller may choose, one row per route with its
//! models, prices and whether its key is in the Vault. Read-only, and open to every agent, container agents included
//! (`docs/specs/SPEC_AGENT_MODEL_ROUTES_ANY_MODEL_SPAWN_AND_SWITCH_2026_11_06.md` section 5.1).

use axum::extract::State;
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde::Deserialize;

use crate::backend::model_gateway::ask;
use crate::backend::vault::route_key;
use crate::server::state::AppState;

#[derive(Debug, Default, Deserialize)]
pub(crate) struct RoutesRequest {
    /// Only the routes that serve this harness; absent, all of them.
    #[serde(default)]
    harness: Option<String>,
}

pub(crate) async fn handle_agent_routes(State(state): State<AppState>, Json(req): Json<RoutesRequest>) -> Response {
    let harness = req.harness.as_deref().map(str::trim).filter(|h| !h.is_empty());
    crate::backend::model_gateway::local_server::picker_touched();
    let mut listing = ask::listing(harness, |route| route_key::present(&state.identity_store, route.key_label));
    // The DeepSeek account the DeepSeek Harness bills is no route, but its balance is what its agents spend from.
    if harness.is_none_or(|h| h == "dsh") {
        let key_present = route_key::present(&state.identity_store, crate::backend::dsh_balance::KEY_LABEL);
        listing["accounts"] = serde_json::json!([{ "account": "deepseek", "label": "DeepSeek account", "harness": "dsh", "key_label": crate::backend::dsh_balance::KEY_LABEL, "key_present": key_present, "balance": crate::backend::dsh_balance::view() }]);
    }
    Json(listing).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::server::tests::test_state;

    async fn listed(state: &AppState, body: serde_json::Value) -> serde_json::Value {
        let resp = handle_agent_routes(State(state.clone()), Json(serde_json::from_value(body).unwrap())).await;
        let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
        serde_json::from_slice(&bytes).unwrap()
    }

    #[tokio::test]
    async fn the_listing_says_whether_the_key_is_in_the_vault_and_filters_by_harness() {
        let state = test_state();
        crate::backend::vault::seal::use_test_key();
        assert_eq!(listed(&state, serde_json::json!({})).await["routes"][0]["key_present"], false);
        let entry: crate::backend::vault::NewEntry = serde_json::from_value(serde_json::json!({ "kind": "api-key", "label": "OpenRouter API key", "parts": { "value": "sk-or-test" } })).unwrap();
        crate::backend::vault::create(&state.identity_store, entry).unwrap();
        let all = listed(&state, serde_json::json!({})).await;
        assert_eq!(all["routes"][0]["key_present"], true);
        assert!(!serde_json::to_string(&all).unwrap().contains("sk-or-test"));
        assert!(listed(&state, serde_json::json!({ "harness": "gemini" })).await["routes"].as_array().unwrap().is_empty());
    }

    #[tokio::test]
    async fn the_deepseek_account_is_listed_with_its_key_state_and_balance_and_never_its_key() {
        let state = test_state();
        crate::backend::vault::seal::use_test_key();
        crate::backend::dsh_balance::forget();
        let none = listed(&state, serde_json::json!({})).await;
        assert_eq!(none["accounts"][0]["key_present"], false);
        assert!(none["accounts"][0]["balance"].is_null(), "nothing is shown before a reading");
        let entry: crate::backend::vault::NewEntry = serde_json::from_value(serde_json::json!({ "kind": "api-key", "label": "DeepSeek API key (harness)", "parts": { "value": "sk-ds-test" } })).unwrap();
        crate::backend::vault::create(&state.identity_store, entry).unwrap();
        crate::backend::dsh_balance::observe(crate::backend::dsh_balance::Reading { is_available: true, balances: vec![crate::backend::dsh_balance::Balance { currency: "USD".into(), total: 12.5, granted: 0.0, topped_up: 12.5 }], at_ms: agentmux_common::time::now_ms() }, "id");
        let shown = listed(&state, serde_json::json!({ "harness": "dsh" })).await;
        assert_eq!(shown["accounts"][0]["key_present"], true);
        assert_eq!(shown["accounts"][0]["balance"]["balances"][0]["balance"], 12.5);
        assert!(!serde_json::to_string(&shown).unwrap().contains("sk-ds-test"));
        assert!(listed(&state, serde_json::json!({ "harness": "codex" })).await.get("accounts").is_none(), "only the harness it serves lists it");
        crate::backend::dsh_balance::forget();
    }
}
