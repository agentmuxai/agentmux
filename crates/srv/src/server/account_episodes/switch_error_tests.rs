// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The HTTP status and the words of every error the account switch answers with. The engine
//! gives the reason and one place maps it to a status: a request that does not say enough is a
//! 400, an agent or account nobody has a 404, a right request that cannot be served as things
//! stand (no quota, an account that cannot run) a 409.

use axum::http::StatusCode;

use super::*;
use crate::server::api_error::ApiError;
use switch::AccountSwitchWhen::AfterTurn;

const BAD_REQUEST: StatusCode = StatusCode::BAD_REQUEST;
const NOT_FOUND: StatusCode = StatusCode::NOT_FOUND;
const CONFLICT: StatusCode = StatusCode::CONFLICT;

/// The accounts a refusal lists, as it writes them: two sign-ins of one email, then another.
const TWO: &str = "me@example.com (claude:e5a76b18d9784205), me@example.com (claude:e5a76b18d9784205)";
const THREE: &str = "me@example.com (claude:e5a76b18d9784205), me@example.com (claude:e5a76b18d9784205), solo@example.com (claude:ebd16258523b79a5)";

/// The status and the words a route answers this error with.
#[track_caller]
fn answer<T: std::fmt::Debug>(result: Result<T, impl Into<ApiError>>) -> (StatusCode, String) {
    let error: ApiError = result.map(|_| ()).unwrap_err().into();
    (error.status(), error.to_string())
}

fn key(id: &str, status: &str) -> IdentityAccount {
    IdentityAccount {
        id: id.to_string(),
        name: format!("{id}-name"),
        provider: "anthropic".to_string(),
        kind: "api_key".to_string(),
        display_name: "Work key".to_string(),
        secret_ref: SecretRef::Env { env_var: format!("AMX_TEST_KEY_{id}") },
        context: json!({}),
        status: status.to_string(),
        created_at: 0,
        updated_at: 0,
    }
}

fn mail(id: &str, status: &str, email: &str) -> IdentityAccount {
    let mut a = account(id, "claude", status);
    a.context = json!({ "email": email });
    a
}

fn switch_error(state: &AppState, agent: &str, wanted: &str) -> (StatusCode, String) {
    answer(switch::switch(state, "", &switch_req(agent, wanted, AfterTurn)))
}

#[tokio::test]
async fn a_switch_that_names_no_agent_is_a_bad_request_and_an_unknown_one_is_not_found() {
    let state = test_state();
    state.id_store.identity_upsert(&account("a", "claude", "valid")).unwrap();
    agent_def(&state, "camper");
    agent_def(&state, "twin-1");
    let mut twin = crate::backend::storage::agents::test_agent_def("twin-2", "Agent twin-1", "claude", "host", 1, "");
    state.mstore.agent_def_insert(&mut twin).unwrap();

    let nobody = switch::AgentAccountSwitchReq { agent_id: None, account: "a".into(), when: AfterTurn };
    assert_eq!(answer(switch::switch(&state, "", &nobody)), (BAD_REQUEST, "agent.account.switch: say which agent".to_string()));
    let blank = switch::AgentAccountSwitchReq { agent_id: Some("  ".into()), account: "a".into(), when: AfterTurn };
    assert_eq!(answer(switch::switch(&state, "", &blank)), (BAD_REQUEST, "agent.account.switch: say which agent".to_string()));
    assert_eq!(
        switch_error(&state, "ghost", "a"),
        (NOT_FOUND, "agent.account.switch: unknown agent 'ghost': no agent row, definition or active registry record resolves it".to_string())
    );
    assert_eq!(
        switch_error(&state, "Agent twin-1", "a"),
        (BAD_REQUEST, "agent.account.switch: more than one agent is named 'Agent twin-1'; use its agent_id".to_string())
    );
}

#[tokio::test]
async fn a_switch_to_an_account_nobody_has_is_not_found_and_a_shared_name_is_a_bad_request() {
    let state = test_state();
    for a in [mail("one", "valid", "me@example.com"), mail("two", "valid", "me@example.com"), mail("solo", "valid", "solo@example.com"), account("gh", "github", "valid")] {
        state.id_store.identity_upsert(&a).unwrap();
    }
    agent_def(&state, "ag");
    state.identity_store.agent_identity_link("ag", "solo", "claude").unwrap();
    let tab = new_tab(&state).await;
    let limited = pane(&state, &tab, "other", "Other", "solo", Some(failure("usage_limit", Some(4_102_444_800_000), None)), false).await;

    assert_eq!(switch_error(&state, "ag", "nope"), (NOT_FOUND, format!("UNKNOWN_ACCOUNT: no claude account \"nope\"; the accounts are: {THREE}")));
    assert_eq!(switch_error(&state, "ag", "gh"), (NOT_FOUND, format!("UNKNOWN_ACCOUNT: no claude account \"gh\"; the accounts are: {THREE}")));
    assert_eq!(switch_error(&state, "ag", "me@example.com"), (BAD_REQUEST, format!("AMBIGUOUS_ACCOUNT: 2 claude accounts of me@example.com have quota; name one: {TWO}")));
    assert_eq!(switch_error(&state, "ag", "solo@example.com"), (CONFLICT, format!("NO_ACCOUNT_WITH_QUOTA: no claude account of solo@example.com has quota now; the accounts are: {THREE}")));
    cleanup(&[&limited]);
}

#[tokio::test]
async fn a_switch_with_no_account_with_quota_is_a_conflict() {
    let state = test_state();
    state.id_store.identity_upsert(&account("only", "claude", "valid")).unwrap();
    agent_def(&state, "ag");
    state.identity_store.agent_identity_link("ag", "only", "claude").unwrap();
    assert_eq!(switch_error(&state, "ag", "any with quota"), (CONFLICT, "NO_ACCOUNT_WITH_QUOTA: no claude account has quota now; the accounts are: only-name".to_string()));
}

#[tokio::test]
async fn a_switch_onto_an_account_that_cannot_run_is_a_conflict() {
    let state = test_state();
    state.id_store.identity_upsert(&account("old", "claude", "valid")).unwrap();
    state.id_store.identity_upsert(&account("out", "claude", "expired")).unwrap();
    state.id_store.identity_upsert(&key("bad", "invalid")).unwrap();
    state.id_store.identity_upsert(&key("good", "valid")).unwrap();
    agent_def(&state, "ag");
    state.identity_store.agent_identity_link("ag", "old", "claude").unwrap();

    assert_eq!(switch_error(&state, "ag", "out"), (CONFLICT, "ACCOUNT_CANT_RUN: out-name: its access token has lapsed and AgentMux cannot tell that it will renew; sign in to it again".to_string()));
    assert_eq!(switch_error(&state, "ag", "bad"), (CONFLICT, "ACCOUNT_CANT_RUN: Work key: its key was rejected; replace it in Connectors > Accounts".to_string()));

    // An agent on a model route is billed to the route, so it cannot take a key.
    crate::backend::model_gateway::launch::set_choice(&state.mstore, "ag", "claude", "openrouter", "").unwrap();
    assert_eq!(switch_error(&state, "ag", "good"), (CONFLICT, "ACCOUNT_CANT_RUN: this agent runs on a model route, which is billed to the route's key; move it back to its own sign-in first".to_string()));
}

#[tokio::test]
async fn an_api_key_for_an_agent_that_is_not_claude_is_a_bad_request() {
    let state = test_state();
    state.id_store.identity_upsert(&key("good", "valid")).unwrap();
    let mut other = crate::backend::storage::agents::test_agent_def("cx", "Agent cx", "codex", "host", 1, "");
    state.mstore.agent_def_insert(&mut other).unwrap();
    let accounts = fresh::identity_list(&state).unwrap();
    let to = accounts.iter().find(|a| a.id == "good").unwrap();
    assert_eq!(answer(switch::switch_to(&state, "operator", "cx", to, "codex", &accounts, AfterTurn)), (BAD_REQUEST, "agent.account.switch: an API key is chosen from a Claude agent's own account menu".to_string()));
}
