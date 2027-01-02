// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What the People page says about a paired person, and what its Remove ends.
//!
//! The page's store is its own here, as in a real install (`test_state` otherwise makes every store one).

use std::sync::Arc;
use std::time::Duration;

use serde_json::{json, Value};

use super::{hello, machine, make_pairing, post, remote, sid, TURN};
use crate::backend::blockcontroller::waiting_others;
use crate::backend::message_origin::{MessageOrigin, OriginPerson, OriginRelation};
use crate::backend::reactive::types::InjectionRequest;
use crate::backend::rpc::engine::WshRpcEngine;
use crate::backend::rpc_types::{RpcContext, RpcMessage};
use crate::backend::storage::store::Store;
use crate::backend::storage::wan_identity::pairings::Relation;
use crate::backend::storage::wan_identity::WanIdentityStore;
use crate::server::lan_gate::jekt::still_stands;
use crate::server::lan_gate::people::{person_of, shared_with, unclear_shares};
use crate::server::lan_pairing::ops;
use crate::server::leaving_pane::{self, Leaving};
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

/// Their message came while the agent goes to another pane, where it would be given it (`server::leaving_pane`).
#[tokio::test]
async fn what_someone_sent_to_an_agent_on_its_way_is_dropped_on_unpair_and_on_remove() {
    let _turn = TURN.lock().await;
    for (n, remove) in [(186, false), (187, true)] {
        // A machine of its own for each: here, another computer paired after the first would be a person of its own.
        let (state, _d, _wan) = install();
        let (id, _) = make_pairing(&state, Relation::Other, n, PAT).await;
        let (agent, pane) = (format!("uid-{id}"), format!("pane-{id}"));
        let leaving = Leaving::start(&agent, &pane, "new-pane");
        for (person, text) in [(Some(PAT), "theirs"), (Some(KIT), "another's"), (None, "ours")] {
            let mut from = MessageOrigin::from_sender("an-agent");
            from.person = person.map(|id| OriginPerson { id: id.to_string(), name: "Name".to_string(), relation: OriginRelation::Other });
            assert!(leaving_pane::keep(&pane, text, &from, &[], None, false));
        }
        if remove {
            call(&state, COMMAND_PEOPLE_REMOVE, json!({ "person_id": PAT })).await.unwrap();
        } else {
            ops::end(&state, &id, "me").unwrap();
        }
        leaving.hand_over(Vec::new(), |_| ());
        let goes_along = std::iter::from_fn(|| waiting_others::next_for(&agent).inspect(|m| { waiting_others::given(&agent, m); }));
        assert_eq!(goes_along.map(|m| m.text).collect::<Vec<_>>(), ["another's", "ours"], "remove: {remove}");
    }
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

#[tokio::test]
async fn removing_one_person_leaves_the_others_as_they_were() {
    let _turn = TURN.lock().await;
    let (state, _d, wan) = install();
    let (pat, _) = make_pairing(&state, Relation::Other, 186, PAT).await;
    let (kit, _) = make_pairing(&state, Relation::Other, 187, KIT).await;
    share_korp(&wan, PAT);
    share_korp(&wan, KIT);

    call(&state, COMMAND_PEOPLE_REMOVE, json!({ "person_id": PAT })).await.unwrap();

    assert!(wan.lan_pairing_get(&pat).unwrap().is_none());
    let pairing = wan.lan_pairing_get(&kit).unwrap().expect("the other person is still paired");
    assert!(shared_with(&state, &pairing, "korp"));
    assert!(listed(&state, KIT) && !listed(&state, PAT));
}

#[tokio::test]
async fn a_remove_that_stops_part_way_says_so_and_can_be_done_again() {
    let _turn = TURN.lock().await;
    let (state, dir, wan) = install();
    let (id, _) = make_pairing(&state, Relation::Other, 188, PAT).await;
    share_korp(&wan, PAT);
    let pairing = wan.lan_pairing_get(&id).unwrap().unwrap();
    let db = rusqlite::Connection::open(dir.path().join("wan.db")).unwrap();
    db.execute_batch("CREATE TRIGGER keep BEFORE DELETE ON lan_pairings BEGIN SELECT RAISE(ABORT, 'kept'); END").unwrap();

    let err = call(&state, COMMAND_PEOPLE_REMOVE, json!({ "person_id": PAT })).await.unwrap_err();
    assert!(err.contains("could not be unpaired"), "{err}");
    assert!(listed(&state, PAT), "they stay on the page");
    assert!(!shared_with(&state, &pairing, "korp"), "what was shared is withdrawn first");

    db.execute_batch("DROP TRIGGER keep").unwrap();
    assert_eq!(call(&state, COMMAND_PEOPLE_REMOVE, json!({ "person_id": PAT })).await.unwrap()["done"], true);
    assert!(wan.lan_pairing_get(&id).unwrap().is_none() && !listed(&state, PAT));
}

#[tokio::test]
async fn a_pairing_half_made_with_them_does_not_go_on_after_remove() {
    let _turn = TURN.lock().await;
    *crate::server::lan_pairing::registry() = Default::default();
    let (state, _d, wan) = install();
    make_pairing(&state, Relation::Other, 189, PAT).await;
    let me = wan.instance_ensure(&crate::backend::reactive::registry::local_host_label()).unwrap().instance_id;
    let app = crate::server::build_router(state.clone());
    let (seed, _key, second) = remote(190);
    let (status, answer) = post(&app, &state, "/agentmux/lan/pair/hello", "192.0.2.190", &hello(&seed, &second, &me, &sid(90), PAT)).await;
    assert_eq!(status, axum::http::StatusCode::OK, "{answer}");
    assert!(crate::server::lan_pairing::registry().open_with(&second));

    call(&state, COMMAND_PEOPLE_REMOVE, json!({ "person_id": PAT })).await.unwrap();

    assert!(!crate::server::lan_pairing::registry().open_with(&second));
}

/// A message that passed the gate and then waited is checked again when it is delivered.
#[tokio::test]
async fn a_message_that_waited_is_refused_once_the_person_is_removed() {
    let _turn = TURN.lock().await;
    let (state, _d, wan) = install();
    let (id, _) = make_pairing(&state, Relation::Other, 191, PAT).await;
    share_korp(&wan, PAT);
    let pairing = wan.lan_pairing_get(&id).unwrap().unwrap();
    let req = InjectionRequest { target_agent: "korp".into(), message: "hi".into(), lan_person: Some(person_of(&state, &pairing)), ..Default::default() };
    assert!(still_stands(&state, &req).is_ok());

    call(&state, COMMAND_PEOPLE_REMOVE, json!({ "person_id": PAT })).await.unwrap();

    assert!(still_stands(&state, &req).is_err());
}

/// What went with an agent to another pane is checked again when it is given: what someone sent whom it is no longer shared with
/// is dropped, and the rest stays in order. (No pane is there to take one, so what may come goes on waiting.)
#[tokio::test]
async fn a_message_that_went_with_its_agent_is_given_only_while_the_agent_is_shared() {
    let _turn = TURN.lock().await;
    let (state, _d, wan) = install();
    make_pairing(&state, Relation::Other, 194, PAT).await;
    let (uid, _) = agent(&state, "uid-carried-check", "Carried Check");
    wan.lan_shares_set(PAT, "agent", &[uid.clone()], super::now()).unwrap();
    let message = |person: Option<&str>, text: &str| {
        let mut origin = MessageOrigin::from_sender("an-agent");
        origin.person = person.map(|id| OriginPerson { id: id.to_string(), name: "Name".to_string(), relation: OriginRelation::Other });
        waiting_others::WaitingOther { text: text.to_string(), origin, files: Vec::new(), notes: Vec::new(), recorded: false, expires_at_ms: None }
    };
    let carry = |messages| waiting_others::carry(&uid, messages, agentmux_common::time::now_ms());
    carry(vec![message(Some(PAT), "theirs"), message(None, "ours"), message(Some(PAT), "theirs too"), message(None, "ours too")]);
    let next = || waiting_others::next_for(&uid).map(|m| m.text);

    crate::server::carried_messages::deliver(&state, &uid, "no-pane").await;
    assert_eq!(next().as_deref(), Some("theirs"), "shared: it waits for a pane");

    wan.lan_shares_set(PAT, "agent", &[], super::now()).unwrap();
    for ours in ["ours", "ours too"] {
        crate::server::carried_messages::deliver(&state, &uid, "no-pane").await;
        assert_eq!(next().as_deref(), Some(ours));
        waiting_others::given(&uid, &message(None, ours));
    }
    assert_eq!(next(), None);
}

/// A computer paired afterwards is an entry of its own. The open page is told of each change to a pairing, and Remove
/// on the old entry answers that it removed nothing.
#[tokio::test]
async fn a_change_of_pairing_is_told_to_the_page_and_the_old_entry_removes_nothing() {
    let _turn = TURN.lock().await;
    let (state, _d, wan) = install();
    let told = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let seen = told.clone();
    state.broker.add_observer(Arc::new(move |e: &crate::backend::mps::MuxEvent| {
        if e.event == crate::backend::people_events::EVENT_PEOPLE_CHANGED {
            seen.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        }
    }));
    let count = || told.swap(0, std::sync::atomic::Ordering::SeqCst);

    let (id, _) = make_pairing(&state, Relation::Other, 192, PAT).await;
    assert!(count() > 0, "a new pairing");
    let me = crate::server::lan_pairing::me(&state).await.unwrap();
    ops::share(&state, &me, &id, &["korp".to_string()]).await.unwrap();
    assert!(count() > 0, "a change of the agents shared");
    ops::end(&state, &id, "peer").unwrap();
    assert!(count() > 0, "the end of a pairing");

    let (other, _) = make_pairing(&state, Relation::Other, 193, KIT).await;
    let out = call(&state, COMMAND_PEOPLE_REMOVE, json!({ "person_id": PAT })).await.unwrap();
    assert_eq!(out["done"], false);
    assert!(listed(&state, KIT));
    assert!(wan.lan_pairing_get(&other).unwrap().is_some(), "the new pairing is not touched");
}

/// An agent of this computer named `name`, as the picker offers it. Returns its id and the name it signs as.
fn agent(state: &AppState, id: &str, name: &str) -> (String, String) {
    let mut def = crate::backend::storage::agents::test_agent_def(id, name, "claude", "host", 1_700_000_000_000, "");
    def.slug = String::new();
    state.mstore.agent_def_insert(&mut def).unwrap();
    (def.id, def.slug)
}

#[tokio::test]
async fn an_agent_whose_name_has_a_space_is_shared_by_the_name_the_picker_shows() {
    let _turn = TURN.lock().await;
    let (state, _d, wan) = install();
    let (id, _) = make_pairing(&state, Relation::Other, 193, PAT).await;
    let (_, slug) = agent(&state, "uid-ada", "Demo Ada");
    let me = crate::server::lan_pairing::me(&state).await.unwrap();

    let done = ops::share(&state, &me, &id, &["Demo Ada".to_string()]).await.unwrap();

    assert_eq!(done, ops::Shares { shared: vec![slug.clone()], not_shared: vec![] });
    assert_eq!(wan.lan_shares_get(PAT, "agent").unwrap(), vec![slug.clone()]);
    let pairing = wan.lan_pairing_get(&id).unwrap().unwrap();
    assert!(shared_with(&state, &pairing, &slug), "the name it signs as is let through");
}

#[tokio::test]
async fn what_cannot_be_shared_is_named_and_two_agents_of_one_name_are_shared_by_id() {
    let _turn = TURN.lock().await;
    let (state, _d, wan) = install();
    let (id, _) = make_pairing(&state, Relation::Other, 194, PAT).await;
    let (first, first_slug) = agent(&state, "uid-1", "Demo Cat");
    let (_, second_slug) = agent(&state, "uid-2", "Demo Cat");
    let me = crate::server::lan_pairing::me(&state).await.unwrap();

    let asked = ["Demo Cat".to_string(), "Nobody Here".to_string()];
    let done = ops::share(&state, &me, &id, &asked).await.unwrap();
    assert_eq!(done, ops::Shares { shared: vec![], not_shared: asked.to_vec() });

    let done = ops::share(&state, &me, &id, &[first, second_slug.clone(), first_slug.clone()]).await.unwrap();
    assert_eq!(done, ops::Shares { shared: vec![first_slug, second_slug], not_shared: vec![] });
    assert_eq!(wan.lan_shares_get(PAT, "agent").unwrap().len(), 2, "one share for each agent, however it was asked for");
}

#[tokio::test]
async fn an_agent_of_another_channel_is_shared_and_what_was_shared_stays() {
    let _turn = TURN.lock().await;
    let (state, _d, wan) = install();
    let (id, _) = make_pairing(&state, Relation::Other, 195, PAT).await;
    let dir = tempfile::tempdir().unwrap();
    let registry = crate::registry::DefinitionStore::open(dir.path().join("definitions")).unwrap();
    let data = crate::registry::DefinitionRecordV1 { id: "uid-elsewhere".into(), name: "Elsewhere".into(), provider: "claude".into(), ..Default::default() };
    registry.upsert(&crate::registry::DefinitionRecord { schema_version: crate::registry::DEF_MAX_SUPPORTED_SCHEMA, data }).unwrap();
    state.mstore.set_def_registry(std::sync::Arc::new(registry));
    wan.lan_shares_set(PAT, "agent", &["gone-agent".to_string()], 1).unwrap();
    let me = crate::server::lan_pairing::me(&state).await.unwrap();

    let asked = ["Elsewhere".to_string(), "gone-agent".to_string()];
    let done = ops::share(&state, &me, &id, &asked).await.unwrap();

    assert!(done.not_shared.is_empty(), "{done:?}");
    assert_eq!(done.shared.len(), 2, "{done:?}");
    assert_eq!(wan.lan_shares_get(PAT, "agent").unwrap().len(), 2);
}

#[tokio::test]
async fn a_share_covers_the_one_agent_it_means_and_a_name_two_agents_have_covers_neither() {
    let _turn = TURN.lock().await;
    let (state, _d, wan) = install();
    let (id, _) = make_pairing(&state, Relation::Other, 196, PAT).await;
    let (_, first) = agent(&state, "uid-one", "Claude Helper");
    let (_, second) = agent(&state, "uid-two", "Claude Helper");
    let pairing = wan.lan_pairing_get(&id).unwrap().unwrap();
    let share = |item: &str| wan.lan_shares_set(PAT, "agent", &[item.to_string()], agentmux_common::time::now_secs()).unwrap();

    // Kept by a display name that both now go by: neither is covered, and it is to be chosen again.
    share("Claude Helper");
    assert!(!shared_with(&state, &pairing, &first) && !shared_with(&state, &pairing, &second));
    assert!(!shared_with(&state, &pairing, "Claude Helper"));
    assert_eq!(unclear_shares(&state, PAT), vec!["Claude Helper".to_string()]);

    // Kept by the name one signs as: that one and no other, whatever either is called.
    share(&first);
    assert!(shared_with(&state, &pairing, &first) && shared_with(&state, &pairing, "uid-one"));
    assert!(!shared_with(&state, &pairing, &second) && !shared_with(&state, &pairing, "Claude Helper"));
    assert!(unclear_shares(&state, PAT).is_empty());
}
