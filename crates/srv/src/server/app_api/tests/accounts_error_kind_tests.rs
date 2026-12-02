// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What the identity account calls and the limit check answer when they do not serve a request:
//! the HTTP status and the words, each error made by the code that makes it in use.
//!
//! An account name that matches nothing, or more than one account, is a caller's mistake answered
//! as a fault of the service (500). It is pinned as it is: changing it is a decision of its own.

use axum::http::StatusCode;

use super::memory_error_kind_tests::answer;
use super::*;
use crate::server::limit_check_api::check_account_limits;

const FORBIDDEN: StatusCode = StatusCode::FORBIDDEN;
const NOT_FOUND: StatusCode = StatusCode::NOT_FOUND;
const INTERNAL: StatusCode = StatusCode::INTERNAL_SERVER_ERROR;

fn account(id: &str, name: &str) -> crate::backend::storage::identities::IdentityAccount {
    crate::backend::storage::identities::IdentityAccount {
        id: id.to_string(),
        name: name.to_string(),
        provider: "claude".to_string(),
        kind: "oauth".to_string(),
        display_name: String::new(),
        secret_ref: crate::backend::storage::identities::SecretRef::OAuthConfigDir { dir: format!("/tmp/{id}") },
        context: json!({}),
        status: "ok".to_string(),
        created_at: 0,
        updated_at: 0,
    }
}

/// An agent (`uid-aek`) linked to one account that exists (`acct-aek`) and one that is gone.
fn state_with_a_linked_agent() -> AppState {
    let state = crate::server::tests::test_state();
    let mut def = crate::backend::storage::agents::test_agent_def("uid-aek", "Agent", "claude", "agent", 1, "");
    state.mstore.agent_def_insert(&mut def).unwrap();
    state.mstore.identity_upsert(&account("acct-aek", "claude-oauth")).unwrap();
    state.mstore.agent_identity_link("uid-aek", "acct-aek", "claude").unwrap();
    // A link whose account row is gone, which the store's own calls do not leave behind.
    state
        .mstore
        .conn()
        .lock()
        .unwrap()
        .execute_batch(
            "PRAGMA foreign_keys = OFF;
             INSERT INTO db_agent_identity_links (agent_id, account_id, provider) VALUES ('uid-aek', 'acct-aek-gone', 'claude-code');
             PRAGMA foreign_keys = ON;",
        )
        .unwrap();
    state
}

#[tokio::test]
async fn an_account_that_is_not_the_agents_is_refused_and_one_that_is_gone_is_not_found() {
    let state = state_with_a_linked_agent();
    let owner = SelfOwner::Uid("uid-aek");

    assert_eq!(
        answer(identity_account_validate_stored_impl(&state, owner, "acct-of-another").await),
        (FORBIDDEN, "FORBIDDEN: account not linked to this agent".to_string())
    );
    assert_eq!(
        answer(identity_account_validate_stored_impl(&state, owner, "acct-aek-gone").await),
        (NOT_FOUND, "identity.account.validate: account acct-aek-gone not found".to_string())
    );
}

#[tokio::test]
async fn a_caller_whose_row_is_gone_is_not_found() {
    let state = state_with_a_linked_agent();
    let gone = SelfOwner::Uid("uid-aek-gone");

    assert_eq!(
        answer(identity_self_accounts_impl(&state, gone).await),
        (NOT_FOUND, "identity.self.accounts: calling agent uid-aek-gone not found".to_string())
    );
    assert_eq!(
        answer(identity_account_validate_stored_impl(&state, gone, "acct-aek").await),
        (NOT_FOUND, "identity.account.validate: calling agent uid-aek-gone not found".to_string())
    );
}

#[tokio::test]
async fn a_limit_check_for_an_account_name_that_fits_none_or_several_is_answered_as_a_fault() {
    let state = state_with_a_linked_agent();
    state.mstore.identity_upsert(&account("acct-aek-2", "claude-oauth")).unwrap();

    assert_eq!(
        answer(check_account_limits(state.clone(), Some("work".to_string())).await),
        (INTERNAL, "no account named \"work\"; Identity with action \"accounts\" lists them".to_string())
    );
    assert_eq!(
        answer(check_account_limits(state.clone(), Some("claude-oauth".to_string())).await),
        (INTERNAL, "\"claude-oauth\" names more than one account; use its id".to_string())
    );
}

/// The status is the error's kind, whatever a value in its words says. (Read from the words, an
/// account name of `not found` turned this 500 into a 404.)
#[tokio::test]
async fn the_status_does_not_follow_a_word_the_caller_typed() {
    let state = state_with_a_linked_agent();

    assert_eq!(
        answer(check_account_limits(state, Some("not found".to_string())).await),
        (INTERNAL, "no account named \"not found\"; Identity with action \"accounts\" lists them".to_string())
    );
}
