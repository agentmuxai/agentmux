// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The account a pane's run launched on, noted on its block at spawn.

use serde_json::json;

use crate::agents::failure::FailureClass;
use crate::backend::agent_state::RUN_ACCOUNT_META_KEY;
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
            crate::backend::reactive::held_jekt_wake().notify_one();
        }
        Ok(_) => {}
    }
}

/// Whether the block's stored failure is the plan's usage limit or a refused sign-in: what an account causes.
/// Not a model route's out-of-credits (`ROUTE_CREDITS_TITLE`), which no account change touches.
fn stored_failure_is_the_accounts(block: &Block) -> bool {
    crate::backend::agent_state::failure_of_block(block)
        .is_some_and(|f| matches!(f.code, FailureClass::UsageLimit | FailureClass::Auth) && f.title != crate::agents::failure::ROUTE_CREDITS_TITLE)
}
