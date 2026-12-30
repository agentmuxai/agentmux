// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::super::act;
use super::*;
use crate::drone::storage::DroneStore;
use crate::server::drone_handlers::{insert_run_placeholder, upsert_drone};

fn saved(state: &AppState, name: &str, nodes: Value) -> DroneDefinition {
    let def: DroneDefinition = serde_json::from_value(json!({
        "id": "", "name": name, "created_at": 0, "updated_at": 0,
        "graph": { "nodes": nodes, "edges": [] },
    }))
    .unwrap();
    upsert_drone(state, def).unwrap()
}

fn node(id: &str, data: Value) -> Value {
    json!({ "id": id, "position": { "x": 0, "y": 0 }, "data": data })
}

async fn call(state: &AppState, action: &str, body: Value) -> Result<Value, String> {
    act(state, ("agent-uid-1", "opaz"), action, &body).await
}

#[tokio::test]
async fn schema_lists_every_kind_and_one_kind_gives_its_fields_as_json_schema() {
    let state = crate::server::tests::test_state();
    let all = call(&state, "schema", json!({})).await.unwrap();
    assert_eq!(all["kinds"].as_array().unwrap().len(), crate::drone::kinds::KINDS.len());
    assert!(all["graph"]["loops"].as_str().unwrap().contains("Condition"));

    let api = call(&state, "schema", json!({ "kind": "api" })).await.unwrap();
    assert_eq!(api["data"]["properties"]["url"]["type"], "string");
    assert!(api["data"]["required"].as_array().unwrap().contains(&json!("url")));
    assert!(api["example"]["kind"] == "api", "a worked example");

    let err = call(&state, "schema", json!({ "kind": "agnet" })).await.unwrap_err();
    assert!(err.starts_with("NOT_FOUND") && err.contains("did you mean \"agent\""), "{err}");
}

#[tokio::test]
async fn validate_returns_every_problem_at_once_and_stores_nothing() {
    let state = crate::server::tests::test_state();
    let before = state.id_store.drone_list().unwrap().len();
    let graph = json!({ "nodes": [
        node("a", json!({ "kind": "api", "method": "FETCH", "url": "" })),
        node("b", json!({ "kind": "agnet" })),
    ], "edges": [{ "id": "e", "source": "a", "target": "zz" }] });
    let r = call(&state, "validate", json!({ "graph": graph })).await.unwrap();
    assert_eq!(r["ok"], false);
    let codes: Vec<&str> = r["errors"].as_array().unwrap().iter().filter_map(|e| e["code"].as_str()).collect();
    for want in ["bad_value", "missing_param", "unknown_kind", "dangling_edge"] {
        assert!(codes.contains(&want), "{want} in {codes:?}");
    }
    assert_eq!(state.id_store.drone_list().unwrap().len(), before, "a dry run stores nothing");
}

#[tokio::test]
async fn validate_a_stored_drone_by_name_reads_its_trigger_and_says_its_revision() {
    let state = crate::server::tests::test_state();
    let nodes = json!([
        node("w", json!({ "kind": "api", "method": "POST", "url": "https://api.example.com/x", "body": "{{trigger.text}}" })),
        node("r", json!({ "kind": "response", "template": "ok" })),
    ]);
    let d = saved(&state, "Posts the text", nodes);
    let r = call(&state, "validate", json!({ "drone_id": "posts THE text" })).await.unwrap();
    assert_eq!(r["findings"][0]["node"], "w", "a hand run's fields are outside text: {r:#}");
    assert_eq!(r["revision"].as_str().unwrap().len(), 16);
    // The caller may say the field is typed; then the write reads nothing from outside.
    let typed = call(&state, "validate", json!({ "drone_id": d.id, "trigger_fields": [{ "path": "text", "clean": true }] })).await.unwrap();
    assert_eq!(typed["findings"], json!([]), "{typed:#}");
    assert_eq!(typed["ok"], true);
}

#[tokio::test]
async fn validate_needs_a_graph_or_a_drone_and_a_graph_it_can_read() {
    let state = crate::server::tests::test_state();
    for (body, why) in [
        (json!({}), "needs `graph`"),
        (json!({ "graph": "nodes" }), "graph is"),
        (json!({ "graph": { "nodes": [{ "data": {} }] } }), "graph is"),
        (json!({ "graph": { "nodes": [] }, "trigger_fields": "text" }), "trigger_fields"),
    ] {
        let err = call(&state, "validate", body.clone()).await.unwrap_err();
        assert!(err.starts_with("INVALID_ARG") && err.contains(why), "{body}: {err}");
    }
    let huge: Vec<Value> = (0..=MAX_NODES).map(|i| node(&format!("n{i}"), json!({ "kind": "variables" }))).collect();
    let err = call(&state, "validate", json!({ "graph": { "nodes": huge, "edges": [] } })).await.unwrap_err();
    assert!(err.contains("at most"), "{err}");
}

#[tokio::test]
async fn the_revision_moves_with_what_an_author_wrote_and_not_otherwise() {
    let state = crate::server::tests::test_state();
    let one = saved(&state, "Rev", json!([node("v", json!({ "kind": "variables" }))]));
    let same = saved(&state, "Rev2", json!([node("v", json!({ "kind": "variables" }))]));
    let a = revision_of(&one);
    assert_eq!(a, revision_of(&DroneDefinition { name: "Rev".into(), ..same.clone() }), "the same content, the same revision");
    assert_ne!(a, revision_of(&DroneDefinition { name: "Renamed".into(), ..one.clone() }), "a name is part of it");
    assert_ne!(a, revision_of(&DroneDefinition { description: "now described".into(), ..one.clone() }), "so is the description");
    let other = saved(&state, "Rev", json!([node("v", json!({ "kind": "variables", "entries": [] }))]));
    assert_ne!(a, revision_of(&other));
}

#[tokio::test]
async fn versions_list_what_was_saved_and_give_back_one_graph() {
    let state = crate::server::tests::test_state();
    let d = saved(&state, "Versioned", json!([node("v", json!({ "kind": "variables" }))]));
    let mut again = d.clone();
    again.graph = serde_json::from_value(json!({ "nodes": [node("v", json!({ "kind": "variables" })), node("r", json!({ "kind": "response", "template": "x" }))], "edges": [] })).unwrap();
    upsert_drone(&state, again).unwrap();

    let list = call(&state, "versions", json!({ "drone_id": d.id })).await.unwrap();
    let rows = list["versions"].as_array().unwrap();
    assert_eq!(rows.len(), 2, "{list:#}");
    assert_eq!((rows[0]["version"].as_i64(), rows[0]["nodes"].as_i64()), (Some(2), Some(2)), "newest first");
    assert_eq!(list["current_is_latest_version"], true);

    let one = call(&state, "versions", json!({ "drone_id": d.id, "version": 1 })).await.unwrap();
    assert_eq!(one["graph"]["nodes"].as_array().unwrap().len(), 1);
    assert_eq!(one["saved_by"], "operator");
    // A version with no triggers recorded does not offer `[]` to send back, which would remove the current ones.
    assert!(one.get("triggers").is_none(), "{one:#}");
    assert!(one["note"].as_str().unwrap().contains("leave `triggers` out"), "{one:#}");
    assert!(rows[0].get("triggers").is_none(), "{list:#}");
    assert!(call(&state, "versions", json!({ "drone_id": d.id, "version": 9 })).await.unwrap_err().starts_with("NOT_FOUND"));
    assert!(call(&state, "versions", json!({ "drone_id": d.id, "version": 0 })).await.unwrap_err().starts_with("INVALID_ARG"));
}

#[tokio::test]
async fn list_and_get_carry_the_revision_the_owner_and_the_graph() {
    let state = crate::server::tests::test_state();
    let mine = saved(&state, "Mine", json!([node("v", json!({ "kind": "variables" }))]));
    saved(&state, "Theirs", json!([node("v", json!({ "kind": "variables" }))]));
    state.id_store.access_set_owner(&mine.id, "opaz", 1).unwrap();

    let listed = call(&state, "list", json!({})).await.unwrap();
    assert_eq!(listed["drones"].as_array().unwrap().len(), 2);
    let only = call(&state, "list", json!({ "owned": true })).await.unwrap();
    let names: Vec<&str> = only["drones"].as_array().unwrap().iter().filter_map(|d| d["name"].as_str()).collect();
    assert_eq!(names, ["Mine"]);
    assert_eq!(only["drones"][0]["owner"], "opaz");
    assert_eq!(only["drones"][0]["enabled_triggers"], 0);

    let got = call(&state, "get", json!({ "drone_id": mine.id })).await.unwrap();
    assert_eq!(got["graph"]["nodes"].as_array().unwrap().len(), 1);
    assert_eq!(got["revision"], only["drones"][0]["revision"]);
    let small = call(&state, "get", json!({ "drone_id": mine.id, "graph": false })).await.unwrap();
    assert!(small.get("graph").is_none());
}

#[tokio::test]
async fn run_reads_one_run_step_by_step_and_withholds_what_an_agent_may_not_read() {
    let state = crate::server::tests::test_state();
    let drone = saved(&state, "Say hello", json!([node("v", json!({ "kind": "variables" }))]));
    state.id_store.access_set_owner(&drone.id, "opaz", 1).unwrap();
    let fired = call(&state, "fire", json!({ "drone_id": drone.id, "input": { "who": "world" } })).await.unwrap();
    let run_id = fired["run_id"].as_str().unwrap().to_string();

    let r = call(&state, "run", json!({ "run_id": run_id })).await.unwrap();
    assert_eq!((r["run_id"].as_str(), r["drone"].as_str()), (Some(run_id.as_str()), Some("Say hello")));
    assert!(r["steps"].is_array() && r.get("output_withheld").is_none(), "{r:#}");
    assert!(r.get("checkpoint").is_some());

    // A drone an agent may not fire: its step output and error are not the agent's to read.
    let runs_cmd = saved(&state, "Runs a command", json!([node("c", json!({ "kind": "run", "command": ["true"] }))]));
    insert_run_placeholder(&state, "run-withheld", &runs_cmd.id, 1).unwrap();
    let w = call(&state, "run", json!({ "run_id": "run-withheld" })).await.unwrap();
    assert!(w["output_withheld"].as_str().unwrap().contains("is not yours"), "{w:#}");
    assert!(w.get("output").is_none() && w.get("error").is_none());

    assert!(call(&state, "run", json!({})).await.unwrap_err().starts_with("INVALID_ARG"));
    assert!(call(&state, "run", json!({ "run_id": "nope" })).await.unwrap_err().starts_with("NOT_FOUND"));
}

#[test]
fn a_long_step_output_is_cut_and_says_so() {
    let (v, cut) = bounded(&json!({ "a": "x".repeat(10) }));
    assert!(!cut && v["a"] == "xxxxxxxxxx");
    let (v, cut) = bounded(&json!("y".repeat(STEP_CHARS * 2)));
    assert!(cut && v.as_str().unwrap().chars().count() == STEP_CHARS);
}

#[test]
fn a_drone_template_is_a_card_with_its_settings_and_what_it_touches() {
    let tmp = tempfile::tempdir().unwrap();
    let svc = jt::JobTemplates::new(tmp.path().join("job-templates"), &tmp.path().join("data"), &[]);
    let dir = svc.templates_dir.join("acme.report");
    std::fs::create_dir_all(&dir).unwrap();
    let manifest = json!({
        "templateVersion": 1, "id": "acme.report", "name": "Report", "version": "1.0.0", "kind": "drone",
        "description": "Tell an agent about a repository.",
        "params": { "type": "object", "properties": { "repo": { "type": "string" } }, "required": ["repo"] },
        "trigger": { "kind": "manual" }
    });
    let graph = json!({ "nodes": [{ "id": "tell", "position": { "x": 0, "y": 0 }, "data": { "kind": "message", "to": "loap", "body": "{{param.repo}}" } }], "edges": [] });
    std::fs::write(dir.join("template.json"), serde_json::to_vec(&manifest).unwrap()).unwrap();
    std::fs::write(dir.join("graph.json"), serde_json::to_vec(&graph).unwrap()).unwrap();

    let list = templates_from(&svc, &json!({})).unwrap();
    let cards = list["templates"].as_array().unwrap();
    assert_eq!(cards.len(), 1);
    assert_eq!((cards[0]["id"].as_str(), cards[0]["trigger"].as_str(), cards[0]["state"].as_str()), (Some("acme.report"), Some("manual"), Some("needs_approval")));
    assert_eq!(cards[0]["settings"]["required"], json!(["repo"]));
    assert_eq!(cards[0]["touches"]["nodes"], 1);

    let one = templates_from(&svc, &json!({ "template": "acme.report" })).unwrap();
    assert_eq!(one["graph"]["nodes"][0]["id"], "tell");
    assert!(templates_from(&svc, &json!({ "template": "acme.nothing" })).unwrap_err().starts_with("NOT_FOUND"));
}

/// The Vault's entry names are the Vault's to show: an agent that made the drone sees what it reads, any other does not.
#[tokio::test]
async fn the_vault_entry_a_graph_reads_is_shown_only_to_the_agent_that_owns_the_drone() {
    let state = crate::server::tests::test_state();
    let d = saved(&state, "Reads with a key", json!([node("g", json!({ "kind": "api", "url": "https://example.com/x", "auth": { "vault": "entry-1", "as": "bearer" } }))]));

    for (action, body) in [("get", json!({ "drone_id": d.id })), ("versions", json!({ "drone_id": d.id, "version": 1 }))] {
        let other = call(&state, action, body.clone()).await.unwrap();
        assert!(!other.to_string().contains("entry-1"), "{action}: {other}");
        assert_eq!(other["graph"]["nodes"][0]["data"]["auth"]["vault"], HIDDEN_ENTRY, "{action}: the place is shown, not the entry");
    }
    state.id_store.access_set_owner(&d.id, "opaz", 1).unwrap();
    let mine = call(&state, "get", json!({ "drone_id": d.id })).await.unwrap();
    assert_eq!(mine["graph"]["nodes"][0]["data"]["auth"]["vault"], "entry-1");
    let v = call(&state, "versions", json!({ "drone_id": d.id, "version": 1 })).await.unwrap();
    assert_eq!(v["graph"]["nodes"][0]["data"]["auth"]["vault"], "entry-1");
}

#[tokio::test]
async fn the_cards_say_who_made_each_drone_whether_it_is_on_and_how_it_last_ran() {
    let state = crate::server::tests::test_state();
    let mine = saved(&state, "Mine", json!([node("v", json!({ "kind": "variables" }))]));
    let other = saved(&state, "Other", json!([node("v", json!({ "kind": "variables" }))]));
    state.id_store.access_set_owner(&mine.id, "opaz", 1).unwrap();
    insert_run_placeholder(&state, "run-card", &mine.id, 1).unwrap();

    let got = cards(&state, &[mine.clone(), other.clone()]);
    assert_eq!(got.len(), 2);
    assert_eq!((got[0].id.as_str(), got[0].owner.as_str(), got[0].enabled_jobs), (mine.id.as_str(), "opaz", 0));
    let last = got[0].last_run.as_ref().expect("it has run");
    assert_eq!((last.status.as_str(), last.ended_at), ("running", 0), "a run in progress has not ended");
    assert_eq!(got[1].owner, "", "no record says who made it");
    assert!(got[1].last_run.is_none(), "it has never run");
    // The RPC answers the same cards, for every saved drone.
    assert_eq!(crate::server::drone_handlers::list_drone_cards(&state).unwrap().len(), 2);
}

#[tokio::test]
async fn a_waits_key_is_shown_when_the_graph_the_run_is_on_was_not_kept() {
    let state = crate::server::tests::test_state();
    let event = crate::backend::drone_wait::new_key();
    let approval = crate::backend::drone_wait::new_key();
    let _event = crate::backend::drone_wait::open(&event);
    let _approval = crate::backend::drone_wait::open_for_person(&approval);
    let checkpoint = json!({
        "schema_version": 1, "run_id": "run-old", "step": 0,
        "state": { "vars": {}, "reducers": {} },
        "frontier": { "ready": [], "running": [], "waiting": ["hold", "ask"] },
        "loop_counters": {}, "cost_usd": 0.0, "elapsed_ms": 1, "deadlines": {},
        "resume_on": { "hold": event, "ask": approval },
        "graph": { "version": 0, "hash": "a graph nobody kept" }, "drone_id": "gone",
    });
    state.mstore.drone_checkpoint_put("run-old", 0, "full", &serde_json::to_vec(&checkpoint).unwrap(), 1).unwrap();
    let shown = checkpoint_of(&state, "run-old");
    assert_eq!(shown["waiting"][0]["resume_key"], json!(event), "{shown:#}");
    assert!(shown["waiting"][1].get("resume_key").is_none(), "no key for what only the person answers: {shown:#}");
}

#[tokio::test]
async fn a_run_whose_bodies_were_removed_says_so_instead_of_having_no_checkpoint() {
    let state = crate::server::tests::test_state();
    let drone = saved(&state, "Old", json!([node("v", json!({ "kind": "variables" }))]));
    let day = 24 * 3_600_000;
    let at = 1_800_000_000_000;
    insert_run_placeholder(&state, "run-swept", &drone.id, at).unwrap();
    state.mstore.drone_checkpoint_put("run-swept", 0, "full", b"{}", 1).unwrap();
    let mut row = state.mstore.drone_run_get("run-swept").unwrap().unwrap();
    (row.status, row.ended_at) = ("done".to_string(), at + 1);
    state.mstore.drone_run_update(&row).unwrap();
    assert_eq!(state.mstore.drone_run_bodies_drop(at + 31 * day).unwrap(), 1);
    let shown = checkpoint_of(&state, "run-swept");
    assert!(shown["removed"].as_str().unwrap().contains("30 days"), "{shown:#}");
}
