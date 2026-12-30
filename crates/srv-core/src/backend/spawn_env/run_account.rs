// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The account a pane's run launched on, noted on its block at spawn.

use std::collections::HashMap;

use serde_json::json;

use crate::agents::failure::FailureClass;
use crate::backend::agent_state::{RUN_ACCOUNT_META_KEY, RUN_ROUTE_META_KEY};
use crate::backend::blockcontroller::core::META_LAST_FAILURE;
use crate::backend::obj::{self, Block, MetaMapType};
use crate::backend::storage::store::Store;

/// Note on `block_id` the account its spawn resolves: its agent's link for
/// its provider, as the identity injection resolves it. Best-effort; a pane
/// without it falls back to the agent's current link.
pub fn note_run_account(mstore: &Store, identity_store: &Store, block_id: &str) {
    use crate::backend::providers::resolve_provider_alias;
    let Ok(Some(block)) = mstore.get::<Block>(block_id) else {
        return;
    };
    let agent = obj::meta_get_string(&block.meta, "agentId", "");
    let Some(def) = mstore.agent_def_list().ok().and_then(|d| d.into_iter().find(|d| !agent.is_empty() && d.id == agent)) else {
        return;
    };
    let provider = resolve_provider_alias(&def.provider).to_string();
    let account = crate::identity::resolver::effective_identity_links(mstore, identity_store, &def)
        .unwrap_or_default()
        .into_iter()
        // A Claude agent's account is its plan or, when it is moved onto one, its Anthropic API key.
        .find(|l| resolve_provider_alias(&l.provider) == provider || (provider == "claude" && l.provider.eq_ignore_ascii_case("anthropic")))
        .map(|l| json!(l.account_id))
        .unwrap_or(serde_json::Value::Null);
    let previous = block.meta.get(RUN_ACCOUNT_META_KEY).unwrap_or(&serde_json::Value::Null);
    if previous == &account {
        return;
    }
    let mut meta = MetaMapType::new();
    // A run on a different account than the last one: the last one's usage limit or refused sign-in says
    // nothing about this account. It can land after the move cleared it (the old process's turn ending),
    // and a pane left "limited" holds its messages, so nothing would run to clear it.
    let clears_failure = previous.as_str().is_some_and(|p| !p.is_empty()) && stored_failure_is_the_accounts(&block);
    if clears_failure {
        meta.insert(META_LAST_FAILURE.to_string(), serde_json::Value::Null);
    }
    meta.insert(RUN_ACCOUNT_META_KEY.to_string(), account);
    match crate::backend::wcore::object_meta::update_object_meta(mstore, &format!("block:{block_id}"), &meta) {
        Err(e) => tracing::warn!(block_id, error = %e, "agent.spawn: couldn't note the account a pane runs on"),
        Ok(_) if clears_failure => {
            tracing::info!(block_id, "agent.spawn: a run on another account dropped the last account's limit");
            crate::backend::reactive::start_wait::end(block_id);
            crate::backend::reactive::held_jekt_wake().notify_one();
        }
        Ok(_) => {}
    }
}

/// The route an Antigravity agent's own environment chooses by hand, as noted on its pane: `key` (a Gemini API key),
/// `cloud:<project>` (Google Cloud credentials), or none (its Google account).
fn hand_chosen_route(provider: &str, own: &HashMap<String, String>) -> String {
    if provider != "agy" || !crate::backend::agy_signin::chosen_by_hand(own) {
        String::new()
    } else if own.get("GEMINI_API_KEY").is_some_and(|v| !v.trim().is_empty()) {
        "key".to_string()
    } else {
        format!("cloud:{}", own.get("GOOGLE_CLOUD_PROJECT").map(|p| p.trim()).unwrap_or_default())
    }
}

/// Note on `block_id` the route its spawn runs on when the agent's own environment chose one by hand (a Gemini API key, a
/// Google Cloud project), and drop the last route's limit when it changed: the Google account's quota, or another key's
/// or project's, says nothing about this one. A pane left "limited" holds its messages, so nothing would run to clear it.
pub fn note_run_route(mstore: &Store, block_id: &str, own: &HashMap<String, String>) {
    let Ok(Some(block)) = mstore.get::<Block>(block_id) else {
        return;
    };
    let provider = crate::backend::providers::resolve_provider_alias(obj::meta_get_string(&block.meta, "agentProvider", "").trim()).to_string();
    let route = hand_chosen_route(&provider, own);
    let previous = block.meta.get(RUN_ROUTE_META_KEY).and_then(|v| v.as_str()).unwrap_or_default();
    if previous == route {
        return;
    }
    let mut meta = MetaMapType::new();
    let clears_failure = stored_failure_is_the_accounts(&block);
    if clears_failure {
        meta.insert(META_LAST_FAILURE.to_string(), serde_json::Value::Null);
    }
    meta.insert(RUN_ROUTE_META_KEY.to_string(), if route.is_empty() { serde_json::Value::Null } else { json!(route) });
    match crate::backend::wcore::object_meta::update_object_meta(mstore, &format!("block:{block_id}"), &meta) {
        Err(e) => tracing::warn!(block_id, error = %e, "agent.spawn: couldn't note the route a pane runs on"),
        Ok(_) if clears_failure => {
            tracing::info!(block_id, "agent.spawn: a run on another sign-in route dropped the last route's limit");
            crate::backend::reactive::start_wait::end(block_id);
            crate::backend::reactive::held_jekt_wake().notify_one();
        }
        Ok(_) => {}
    }
}

/// Whether the block's stored failure is the plan's usage limit or a refused sign-in: what an account causes.
/// Not a model route's out-of-credits (`ROUTE_CREDITS_TITLE`), which no account change touches.
pub fn stored_failure_is_the_accounts(block: &Block) -> bool {
    crate::backend::agent_state::failure_of_block(block).is_some_and(|f| {
        matches!(f.code, FailureClass::UsageLimit | FailureClass::Auth | FailureClass::AccountRefused) && f.title != crate::agents::failure::ROUTE_CREDITS_TITLE
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pane(store: &Store, meta: &[(&str, serde_json::Value)]) -> String {
        let mut block = Block { oid: uuid::Uuid::new_v4().to_string(), ..Default::default() };
        for (k, v) in meta {
            block.meta.insert(k.to_string(), v.clone());
        }
        store.insert(&mut block).expect("insert block");
        block.oid
    }

    fn env(pairs: &[(&str, &str)]) -> HashMap<String, String> {
        pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
    }

    fn limit() -> serde_json::Value {
        json!({ "code": "usage_limit", "title": "Antigravity starter quota used up", "detail": "", "retryable": false, "resetsAtMs": 99_999_999_999_999_u64 })
    }

    fn stored(store: &Store, id: &str) -> Block {
        store.get::<Block>(id).unwrap().unwrap()
    }

    fn fail_again(store: &Store, id: &str) {
        let mut m = MetaMapType::new();
        m.insert(META_LAST_FAILURE.to_string(), limit());
        crate::backend::wcore::object_meta::update_object_meta(store, &format!("block:{id}"), &m).unwrap();
    }

    #[test]
    fn a_launch_on_a_cloud_project_or_a_key_drops_the_last_routes_limit_and_a_restart_on_the_same_route_keeps_its_own() {
        let store = Store::open_in_memory().unwrap();
        let on_project = env(&[("AGY_ADC_AUTH", "true"), ("GOOGLE_CLOUD_PROJECT", "proj-12345")]);
        let id = pane(&store, &[("agentProvider", json!("agy")), (META_LAST_FAILURE, limit())]);
        note_run_route(&store, &id, &on_project);
        let block = stored(&store, &id);
        assert!(block.meta.get(META_LAST_FAILURE).is_none(), "the old account's limit no longer holds the agent");
        assert_eq!(block.meta.get(RUN_ROUTE_META_KEY), Some(&json!("cloud:proj-12345")));
        fail_again(&store, &id);
        note_run_route(&store, &id, &on_project);
        assert!(stored(&store, &id).meta.get(META_LAST_FAILURE).is_some(), "the same route keeps its limit");
        note_run_route(&store, &id, &env(&[("GEMINI_API_KEY", "vault:k")]));
        let block = stored(&store, &id);
        assert!(block.meta.get(META_LAST_FAILURE).is_none(), "another key or project is another quota");
        assert_eq!(block.meta.get(RUN_ROUTE_META_KEY), Some(&json!("key")));
        fail_again(&store, &id);
        note_run_route(&store, &id, &HashMap::new());
        let block = stored(&store, &id);
        assert!(block.meta.get(META_LAST_FAILURE).is_none(), "back on the Google account");
        assert!(block.meta.get(RUN_ROUTE_META_KEY).is_none());
    }

    #[test]
    fn an_agent_on_its_own_account_other_failures_and_other_harnesses_are_left_alone() {
        let store = Store::open_in_memory().unwrap();
        let own = pane(&store, &[("agentProvider", json!("agy")), (META_LAST_FAILURE, limit())]);
        note_run_route(&store, &own, &HashMap::new());
        assert!(stored(&store, &own).meta.get(META_LAST_FAILURE).is_some(), "its own account's limit stays");
        let rate = json!({ "code": "rate_limited", "title": "t", "detail": "", "retryable": true });
        let transient = pane(&store, &[("agentProvider", json!("agy")), (META_LAST_FAILURE, rate)]);
        note_run_route(&store, &transient, &env(&[("GEMINI_API_KEY", "vault:k")]));
        assert!(stored(&store, &transient).meta.get(META_LAST_FAILURE).is_some(), "a transient failure stays");
        let claude = pane(&store, &[("agentProvider", json!("claude")), (META_LAST_FAILURE, limit())]);
        note_run_route(&store, &claude, &env(&[("GOOGLE_CLOUD_PROJECT", "proj-12345")]));
        let block = stored(&store, &claude);
        assert!(block.meta.get(META_LAST_FAILURE).is_some() && block.meta.get(RUN_ROUTE_META_KEY).is_none(), "another harness has no such route");
    }
}
