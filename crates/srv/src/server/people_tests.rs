// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::backend::rpc_types::{RpcContext, RpcMessage};
use crate::server::tests::test_state;
use serde_json::json;
use std::time::Duration;

const SAM: &str = "acct:4f2a9c";
const KIT: &str = "loc:77aa10";

struct Harness {
    engine: Arc<WshRpcEngine>,
    rx: tokio::sync::mpsc::UnboundedReceiver<RpcMessage>,
    state: AppState,
}

fn person(id: &str, name: &str) -> PersonRow {
    PersonRow { person_id: id.into(), name: name.into(), sources: vec!["lan".into()], ..Default::default() }
}

async fn harness(ctx: RpcContext) -> Harness {
    let state = test_state();
    state.work_store.people_person_upsert(&person(SAM, "Sam"), 100).unwrap();
    state.work_store.people_person_upsert(&person(KIT, "Kit"), 200).unwrap();
    let (engine, rx) = WshRpcEngine::new();
    register(&engine, &state);
    engine.set_rpc_context(ctx);
    Harness { engine, rx, state }
}

impl Harness {
    async fn call(&mut self, command: &str, data: serde_json::Value) -> Result<serde_json::Value, String> {
        self.engine.handle_message(RpcMessage { command: command.to_string(), reqid: "req-1".to_string(), data: Some(data), ..Default::default() });
        let resp = tokio::time::timeout(Duration::from_secs(10), self.rx.recv()).await.unwrap().unwrap();
        if resp.error.is_empty() {
            Ok(resp.data.unwrap_or_default())
        } else {
            Err(resp.error)
        }
    }
}

fn share(kind: &str, r: &str) -> serde_json::Value {
    json!({ "person_id": SAM, "kind": kind, "ref": r })
}

#[tokio::test]
async fn the_window_shares_lists_and_stops_sharing() {
    let mut h = harness(RpcContext::operator_for_tests()).await;
    let listed = h.call(COMMAND_PEOPLE_LIST, json!(null)).await.unwrap();
    assert_eq!(listed["people"].as_array().unwrap().len(), 2);
    assert_eq!(listed["people"][0]["you_share"], 0, "no one is shared with by default");

    let out = h.call(COMMAND_PEOPLE_GRANT, json!({ "person_id": SAM, "kind": "kanban_board", "ref": "board-a", "mode": "read" })).await.unwrap();
    assert_eq!(out["share"]["mode"], "read");
    h.call(COMMAND_PEOPLE_GRANT, json!({ "person_id": SAM, "kind": "audit_agents", "ref": "agent-1", "mode": "read" })).await.unwrap();
    assert!(h.state.work_store.people_may(SAM, "kanban_board", "board-a", "read"));

    let who = h.call(COMMAND_PEOPLE_SHARED, json!({ "kind": "kanban_board", "ref": "board-a" })).await.unwrap();
    assert_eq!(who["people"], json!([SAM]));
    let nobody = h.call(COMMAND_PEOPLE_SHARED, json!({ "kind": "kanban_board", "ref": "board-b" })).await.unwrap();
    assert_eq!(nobody["people"], json!([]));

    let got = h.call(COMMAND_PEOPLE_GET, json!({ "person_id": SAM })).await.unwrap();
    assert_eq!(got["person"]["you_share"], 2);
    assert_eq!(got["shares"].as_array().unwrap().len(), 2);
    assert_eq!(got["agents"], json!([]), "no computer of theirs is paired");

    assert_eq!(h.call(COMMAND_PEOPLE_REVOKE, share("kanban_board", "board-a")).await.unwrap()["done"], true);
    assert!(!h.state.work_store.people_may(SAM, "kanban_board", "board-a", "read"));
    assert_eq!(h.call(COMMAND_PEOPLE_REVOKE, share("kanban_board", "board-a")).await.unwrap()["done"], false);
    assert_eq!(h.call(COMMAND_PEOPLE_RESTORE, share("kanban_board", "board-a")).await.unwrap()["done"], true);
    assert!(h.state.work_store.people_may(SAM, "kanban_board", "board-a", "read"));
}

#[tokio::test]
async fn the_window_renames_merges_splits_and_removes() {
    let mut h = harness(RpcContext::operator_for_tests()).await;
    assert_eq!(h.call(COMMAND_PEOPLE_RENAME, json!({ "person_id": SAM, "nickname": "Sammy" })).await.unwrap()["done"], true);
    assert_eq!(h.state.work_store.people_person_get(SAM).unwrap().unwrap().nickname, "Sammy");
    h.call(COMMAND_PEOPLE_GRANT, json!({ "person_id": KIT, "kind": "atlas", "ref": "*", "mode": "read" })).await.unwrap();
    assert_eq!(h.call(COMMAND_PEOPLE_MERGE, json!({ "from_id": KIT, "into_id": SAM })).await.unwrap()["done"], true);
    assert!(h.state.work_store.people_may(SAM, "atlas", "x", "read"));
    assert_eq!(h.call(COMMAND_PEOPLE_SPLIT, json!({ "from_id": KIT, "into_id": SAM })).await.unwrap()["done"], true);
    assert!(h.state.work_store.people_may(KIT, "atlas", "x", "read"));
    assert_eq!(h.call(COMMAND_PEOPLE_REMOVE, json!({ "person_id": KIT })).await.unwrap()["done"], true);
    assert!(!h.state.work_store.people_may(KIT, "atlas", "x", "read"));
    let err = h.call(COMMAND_PEOPLE_GET, json!({ "person_id": KIT })).await.unwrap_err();
    assert!(err.contains("NOT_FOUND"), "{err}");
}

#[tokio::test]
async fn remove_keeps_a_person_whose_paired_computers_cannot_be_read() {
    let mut h = harness(RpcContext::operator_for_tests()).await;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("wan.db");
    let wan = Arc::new(crate::backend::storage::wan_identity::WanIdentityStore::open(&path).unwrap());
    h.state.mstore.set_wan_identity(wan);
    rusqlite::Connection::open(&path).unwrap().execute("DROP TABLE lan_pairings", []).unwrap();
    let err = h.call(COMMAND_PEOPLE_REMOVE, json!({ "person_id": KIT })).await.unwrap_err();
    assert!(err.contains("could not be read"), "{err}");
    assert!(h.state.work_store.people_person_get(KIT).unwrap().is_some());
}

#[tokio::test]
async fn what_is_never_shareable_and_who_is_not_a_person_are_refused() {
    let mut h = harness(RpcContext::operator_for_tests()).await;
    for kind in ["vault", "terminal", "browser", "credential"] {
        let err = h.call(COMMAND_PEOPLE_GRANT, json!({ "person_id": SAM, "kind": kind, "ref": "x", "mode": "read" })).await.unwrap_err();
        assert!(err.contains("INVALID_ARG") && err.contains("never shared"), "{kind}: {err}");
    }
    let err = h.call(COMMAND_PEOPLE_GRANT, json!({ "person_id": "acct:stranger", "kind": "atlas", "ref": "*", "mode": "read" })).await.unwrap_err();
    assert!(err.contains("not one of your people"), "{err}");
    let err = h.call(COMMAND_PEOPLE_GRANT, json!({ "person_id": SAM, "kind": "kanban_board", "ref": "b", "mode": "write" })).await.unwrap_err();
    assert!(err.contains("INVALID_ARG"), "no writes yet: {err}");
    assert!(h.state.work_store.people_shares(SAM).unwrap().is_empty());
}

#[tokio::test]
async fn an_agent_connection_changes_nothing_and_an_unproven_one_neither() {
    for ctx in [RpcContext { agent_id: "posa".to_string(), ..Default::default() }, RpcContext::default()] {
        let mut h = harness(ctx).await;
        for (command, data) in [
            (COMMAND_PEOPLE_LIST, json!(null)),
            (COMMAND_PEOPLE_GET, json!({ "person_id": SAM })),
            (COMMAND_PEOPLE_SHARED, json!({ "kind": "atlas", "ref": "*" })),
            (COMMAND_PEOPLE_GRANT, json!({ "person_id": SAM, "kind": "atlas", "ref": "*", "mode": "read" })),
            (COMMAND_PEOPLE_REVOKE, share("atlas", "*")),
            (COMMAND_PEOPLE_RESTORE, share("atlas", "*")),
            (COMMAND_PEOPLE_RENAME, json!({ "person_id": SAM, "nickname": "x" })),
            (COMMAND_PEOPLE_REMOVE, json!({ "person_id": SAM })),
            (COMMAND_PEOPLE_MERGE, json!({ "from_id": KIT, "into_id": SAM })),
            (COMMAND_PEOPLE_SPLIT, json!({ "from_id": KIT, "into_id": SAM })),
        ] {
            let err = h.call(command, data).await.unwrap_err();
            assert!(err.contains("FORBIDDEN"), "{command}: {err}");
        }
        assert!(h.state.work_store.people_shares(SAM).unwrap().is_empty());
        assert_eq!(h.state.work_store.people_person_list().unwrap().len(), 2);
    }
}
