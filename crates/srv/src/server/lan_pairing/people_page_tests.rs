// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What the People page says about a paired person, and what its Remove ends.
//!
//! The page's store is its own here, as in a real install (`test_state` otherwise makes every store one).

use std::sync::Arc;
use std::time::Duration;

use serde_json::{json, Value};

use super::{machine, make_pairing, TURN};
use crate::backend::rpc::engine::WshRpcEngine;
use crate::backend::rpc_types::{RpcContext, RpcMessage};
use crate::backend::storage::store::Store;
use crate::backend::storage::wan_identity::pairings::Relation;
use crate::backend::storage::wan_identity::WanIdentityStore;
use crate::server::lan_gate::people::shared_with;
use crate::server::lan_pairing::ops;
use crate::server::people::{COMMAND_PEOPLE_GET, COMMAND_PEOPLE_GRANT, COMMAND_PEOPLE_LIST, COMMAND_PEOPLE_REMOVE, COMMAND_PEOPLE_REVOKE, COMMAND_PEOPLE_SHARED};
use crate::server::AppState;

const PAT: &str = "loc:pat";
const KIT: &str = "loc:kit";

fn install() -> (AppState, tempfile::TempDir, Arc<WanIdentityStore>) {
    let (mut state, dir, wan, _me) = machine();
    let store = Store::open_in_memory().unwrap();
    store.apply_identity_schema_for_tests().unwrap();
    state.work_store = Arc::new(store);
    (state, dir, wan)
}

/// One `people.*` call, from the person's own window.
async fn call(state: &AppState, command: &str, data: Value) -> Result<Value, String> {
    let (engine, mut rx) = WshRpcEngine::new();
    crate::server::people::register(&engine, state);
    engine.set_rpc_context(RpcContext::operator_for_tests());
    engine.handle_message(RpcMessage { command: command.to_string(), reqid: "req-1".to_string(), data: Some(data), ..Default::default() });
    let resp = tokio::time::timeout(Duration::from_secs(30), rx.recv()).await.unwrap().unwrap();
    if resp.error.is_empty() {
        Ok(resp.data.unwrap_or_default())
    } else {
        Err(resp.error)
    }
}

fn listed(state: &AppState, person: &str) -> bool {
    state.work_store.people_person_get(person).unwrap().is_some()
}

fn share_korp(wan: &WanIdentityStore, person: &str) {
    wan.lan_shares_set(person, "agent", &["korp".to_string()], super::now()).unwrap();
}

#[tokio::test]
async fn a_person_paired_here_is_on_the_people_page_and_leaves_it_on_unpair() {
    let _turn = TURN.lock().await;
    let (state, _d, _wan) = install();
    let (id, _) = make_pairing(&state, Relation::Other, 180, PAT).await;
    assert!(listed(&state, PAT), "the page's own store holds them");
    ops::end(&state, &id, "me").unwrap();
    assert!(!listed(&state, PAT));
}

#[tokio::test]
async fn removing_a_person_ends_their_pairing_and_what_is_shared_with_them() {
    let _turn = TURN.lock().await;
    let (state, _d, wan) = install();
    let (id, _) = make_pairing(&state, Relation::Other, 181, PAT).await;
    share_korp(&wan, PAT);
    let pairing = wan.lan_pairing_get(&id).unwrap().unwrap();
    assert!(shared_with(&state, &pairing, "korp"));

    let out = call(&state, COMMAND_PEOPLE_REMOVE, json!({ "person_id": PAT })).await.unwrap();
    assert_eq!(out["done"], true);
    assert!(wan.lan_pairing_get(&id).unwrap().is_none(), "the computers are not paired any more");
    assert_eq!(wan.lan_pairing_revoked_get(&id).unwrap().unwrap().1, "me");
    assert!(!shared_with(&state, &pairing, "korp"), "nothing is shared");
    assert!(!listed(&state, PAT));
    let again = call(&state, COMMAND_PEOPLE_REMOVE, json!({ "person_id": PAT })).await.unwrap();
    assert_eq!(again["done"], false);
}

#[tokio::test]
async fn the_page_lists_the_agents_the_message_gate_lets_them_message() {
    let _turn = TURN.lock().await;
    let (state, _d, wan) = install();
    make_pairing(&state, Relation::Other, 182, PAT).await;
    share_korp(&wan, PAT);

    let got = call(&state, COMMAND_PEOPLE_GET, json!({ "person_id": PAT })).await.unwrap();
    assert_eq!(got["agents"], json!(["korp"]));
    assert_eq!(got["person"]["you_share"], 1);
    let list = call(&state, COMMAND_PEOPLE_LIST, json!(null)).await.unwrap();
    assert_eq!(list["people"][0]["you_share"], 1);
    let who = call(&state, COMMAND_PEOPLE_SHARED, json!({ "kind": "agent_message", "ref": "korp" })).await.unwrap();
    assert_eq!(who["people"], json!([PAT]));

    let out = call(&state, COMMAND_PEOPLE_REVOKE, json!({ "person_id": PAT, "kind": "agent_message", "ref": "korp" })).await.unwrap();
    assert_eq!(out["done"], true);
    assert!(!wan.lan_share_has(PAT, "agent", "korp").unwrap(), "the gate refuses it from now");
    let got = call(&state, COMMAND_PEOPLE_GET, json!({ "person_id": PAT })).await.unwrap();
    assert_eq!(got["agents"], json!([]));

    let err = call(&state, COMMAND_PEOPLE_GRANT, json!({ "person_id": PAT, "kind": "agent_message", "ref": "korp", "mode": "message" })).await.unwrap_err();
    assert!(err.contains("INVALID_ARG"), "{err}");
}

#[tokio::test]
async fn someone_paired_and_not_yet_listed_is_listed() {
    let _turn = TURN.lock().await;
    let (state, _d, _wan) = install();
    make_pairing(&state, Relation::Other, 183, PAT).await;
    state.work_store.people_remove(PAT).unwrap();
    let list = call(&state, COMMAND_PEOPLE_LIST, json!(null)).await.unwrap();
    assert_eq!(list["people"][0]["person_id"], PAT);
}

#[tokio::test]
async fn an_entry_for_two_merged_ids_stays_while_either_is_paired_and_removing_it_ends_both() {
    let _turn = TURN.lock().await;
    let (state, _d, wan) = install();
    let (pat, _) = make_pairing(&state, Relation::Other, 184, PAT).await;
    let (kit, _) = make_pairing(&state, Relation::Other, 185, KIT).await;
    assert!(state.work_store.people_merge(KIT, PAT, 1).unwrap());

    ops::end(&state, &pat, "me").unwrap();
    assert!(listed(&state, PAT), "a computer of the entry is still paired");
    let (pat, _) = make_pairing(&state, Relation::Other, 184, PAT).await;

    let out = call(&state, COMMAND_PEOPLE_REMOVE, json!({ "person_id": PAT })).await.unwrap();
    assert_eq!(out["done"], true);
    assert!(wan.lan_pairing_get(&pat).unwrap().is_none());
    assert!(wan.lan_pairing_get(&kit).unwrap().is_none());
    assert!(!listed(&state, PAT) && !listed(&state, KIT));
}
