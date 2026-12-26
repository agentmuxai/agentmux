// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::super::act;
use super::*;
use crate::backend::storage::drone_store::DroneStore;
use crate::server::drone_handlers::{insert_run_placeholder, upsert_drone};

fn node(id: &str, data: Value) -> Value {
    json!({ "id": id, "position": { "x": 0, "y": 0 }, "data": data })
}

/// variables → response: a graph the check passes.
fn plain(text: &str) -> Value {
    json!({
        "nodes": [node("v", json!({ "kind": "variables", "entries": [] })), node("done", json!({ "kind": "response", "template": text }))],
        "edges": [{ "id": "e1", "source": "v", "target": "done" }],
    })
}

async fn call_as(state: &AppState, slug: &str, action: &str, body: Value) -> Result<Value, String> {
    act(state, ("agent-uid-1", slug), action, &body).await
}

async fn call(state: &AppState, action: &str, body: Value) -> Result<Value, String> {
    call_as(state, "opaz", action, body).await
}

fn stored(state: &AppState, id: &str) -> DroneDefinition {
    state.id_store.drone_get(id).unwrap().unwrap()
}

#[tokio::test]
async fn create_stores_a_checked_graph_owned_by_the_agent_and_laid_out() {
    let state = crate::server::tests::test_state();
    let made = call(&state, "create", json!({ "name": "Says ok", "description": "Replies ok", "graph": plain("ok") })).await.unwrap();
    assert_eq!((made["saved"].clone(), made["ok"].clone(), made["nodes"].clone()), (json!(true), json!(true), json!(2)), "{made:#}");
    assert_eq!(made["revision"].as_str().unwrap().len(), 16);
    let id = made["drone_id"].as_str().unwrap();

    let drone = stored(&state, id);
    assert_eq!((drone.name.as_str(), drone.description.as_str()), ("Says ok", "Replies ok"));
    assert_eq!(state.id_store.access_get(id).unwrap().owner, "opaz", "the agent that made it owns it");
    assert_eq!(state.id_store.version_list(id, 5).unwrap()[0].saved_by, "agent:opaz", "the save is recorded as the agent");
    let at: Vec<(f64, f64)> = drone.graph.nodes.iter().map(|n| (n.position.x, n.position.y)).collect();
    assert_eq!(at, [(0.0, 0.0), (COLUMN, 0.0)], "a graph with no positions is laid out in columns");
}

#[tokio::test]
async fn a_graph_the_check_refuses_is_not_stored_and_every_problem_is_in_the_answer() {
    let state = crate::server::tests::test_state();
    let bad = json!({ "nodes": [node("a", json!({ "kind": "api", "method": "FETCH", "url": "" })), node("b", json!({ "kind": "agnet" }))], "edges": [] });
    let err = call(&state, "create", json!({ "name": "Broken", "graph": bad })).await.unwrap_err();
    assert!(err.starts_with("INVALID_ARG") && err.contains("not saved") && err.contains("unknown_kind") && err.contains("missing_param"), "{err}");
    assert!(state.id_store.drone_list().unwrap().is_empty(), "nothing was stored");

    for (body, why) in [
        (json!({ "graph": plain("ok") }), "needs `name`"),
        (json!({ "name": "No graph" }), "needs `graph`"),
    ] {
        let err = call(&state, "create", body.clone()).await.unwrap_err();
        assert!(err.contains(why), "{body}: {err}");
    }
}

#[tokio::test]
async fn a_name_picks_one_drone_so_a_second_with_the_same_name_is_refused() {
    let state = crate::server::tests::test_state();
    call(&state, "create", json!({ "name": "Daily", "graph": plain("a") })).await.unwrap();
    let err = call(&state, "create", json!({ "name": "Daily", "graph": plain("b") })).await.unwrap_err();
    assert!(err.starts_with("INVALID_ARG") && err.contains("exists already"), "{err}");
    assert_eq!(state.id_store.drone_list().unwrap().len(), 1);
}

#[tokio::test]
async fn a_step_that_runs_on_the_host_is_refused_for_an_agent() {
    let state = crate::server::tests::test_state();
    let g = json!({ "nodes": [node("r", json!({ "kind": "run", "where": "host", "command": "ls" }))], "edges": [] });
    let err = call(&state, "create", json!({ "name": "Host run", "graph": g })).await.unwrap_err();
    assert!(err.starts_with("INVALID_ARG") && err.contains("runs on the host"), "{err}");
    assert!(state.id_store.drone_list().unwrap().is_empty());
}

#[tokio::test]
async fn an_update_names_the_revision_it_was_made_from_and_a_stale_one_is_a_conflict() {
    let state = crate::server::tests::test_state();
    let made = call(&state, "create", json!({ "name": "Versioned", "graph": plain("one") })).await.unwrap();
    let id = made["drone_id"].as_str().unwrap().to_string();
    let first = made["revision"].as_str().unwrap().to_string();

    let err = call(&state, "update", json!({ "drone_id": id, "graph": plain("two") })).await.unwrap_err();
    assert!(err.starts_with("INVALID_ARG") && err.contains("expected_revision"), "{err}");
    let err = call(&state, "update", json!({ "drone_id": id, "expected_revision": first })).await.unwrap_err();
    assert!(err.contains("at least one of"), "{err}");

    let next = call(&state, "update", json!({ "drone_id": id, "expected_revision": first, "graph": plain("two"), "description": "Now two" })).await.unwrap();
    let second = next["revision"].as_str().unwrap().to_string();
    assert_ne!(first, second);
    assert_eq!(stored(&state, &id).description, "Now two");
    assert_eq!(state.id_store.version_list(&id, 5).unwrap().len(), 2, "each save is a version");

    // A second author still holding the first revision is told what changed, and nothing is overwritten.
    let err = call(&state, "update", json!({ "drone_id": id, "expected_revision": first, "name": "Taken over" })).await.unwrap_err();
    assert!(err.starts_with("CONFLICT") && err.contains(&second) && err.contains("agent:opaz") && err.contains("saved_at"), "{err}");
    assert_eq!(stored(&state, &id).name, "Versioned");
    let err = call(&state, "update", json!({ "drone_id": id, "expected_revision": first, "graph": plain("three") })).await.unwrap_err();
    assert!(err.contains("changed") && err.contains("difference"), "{err}");

    // A graph the check refuses is not saved over a good one.
    let bad = json!({ "nodes": [node("a", json!({ "kind": "agnet" }))], "edges": [] });
    let err = call(&state, "update", json!({ "drone_id": id, "expected_revision": second, "graph": bad })).await.unwrap_err();
    assert!(err.starts_with("INVALID_ARG") && err.contains("unknown_kind"), "{err}");
    assert_eq!(stored(&state, &id).graph.nodes.len(), 2);
}

/// Another's drone is not changed or deleted at once: the person is asked first, with whose it is and which nodes differ, and the
/// change is made when the countdown ends unstopped, recorded as the agent, if the drone is still as the agent read it.
#[tokio::test]
async fn a_drone_another_agent_or_a_person_made_is_changed_or_deleted_only_after_the_countdown() {
    let state = crate::server::tests::test_state();
    let open = |a: &Value| crate::backend::sensitive_requests::registry().get(a["request_id"].as_str().unwrap()).expect("open");
    let by_person = upsert_drone(&state, serde_json::from_value(json!({ "id": "", "name": "Theirs", "created_at": 0, "updated_at": 0, "graph": plain("x") })).unwrap()).unwrap();
    let rev = revision_of(&by_person);
    let me = ("uid-chg-1", "opaz");
    let asked = act(&state, me, "update", &json!({ "drone_id": by_person.id, "expected_revision": rev, "name": "Mine now" })).await.unwrap();
    assert_eq!(asked["asked"], true, "{asked}");
    assert_eq!(stored(&state, &by_person.id).name, "Theirs", "nothing changed yet");
    let request = open(&asked);
    assert!(request.facts["what"].starts_with("change of a drone"), "{:?}", request.facts);
    assert!(request.facts["can_do"].contains("made by a person"), "{:?}", request.facts);
    // The countdown ends unstopped: the change is made, as the agent, and the drone is still its first owner's.
    crate::server::drone_fire::run_after_countdown(state.clone(), request).await.unwrap();
    assert_eq!(stored(&state, &by_person.id).name, "Mine now");
    assert_eq!(state.id_store.version_list(&by_person.id, 1).unwrap()[0].saved_by, "agent:opaz");
    assert!(!state.id_store.access_get(&by_person.id).unwrap().allows("opaz"), "a change the person allowed is not a grant");
    // A change made over another one is not made: the revision the agent read is gone.
    let rev2 = revision_of(&DroneDefinition { name: "Mine now".into(), ..by_person.clone() });
    let stale = act(&state, ("uid-chg-2", "opaz"), "update", &json!({ "drone_id": by_person.id, "expected_revision": rev2, "description": "later" })).await.unwrap();
    let other = state.id_store.drone_get(&by_person.id).unwrap().unwrap();
    upsert_drone(&state, DroneDefinition { name: "Someone else's edit".into(), ..other }).unwrap();
    let err = crate::server::drone_fire::run_after_countdown(state.clone(), open(&stale)).await.unwrap_err();
    assert!(err.contains("changed while the request waited"), "{err}");
    assert_eq!(stored(&state, &by_person.id).description, by_person.description, "the stale change was not made");
    // A delete asks too, and removes the drone only when the countdown ends.
    let rev3 = revision_of(&stored(&state, &by_person.id));
    let del = act(&state, ("uid-chg-3", "opaz"), "delete", &json!({ "drone_id": by_person.id, "expected_revision": rev3 })).await.unwrap();
    assert_eq!(del["asked"], true, "{del}");
    assert!(state.id_store.drone_get(&by_person.id).unwrap().is_some());
    crate::server::drone_fire::run_after_countdown(state.clone(), open(&del)).await.unwrap();
    assert!(state.id_store.drone_get(&by_person.id).unwrap().is_none(), "deleted after the countdown");
    // Another agent's drone asks the same way.
    let made = call_as(&state, "loap", "create", json!({ "name": "Loap's", "graph": plain("y") })).await.unwrap();
    let asked = act(&state, ("uid-chg-4", "opaz"), "update", &json!({ "drone_id": made["drone_id"], "expected_revision": made["revision"], "name": "Opaz's" })).await.unwrap();
    assert_eq!(asked["asked"], true, "{asked}");
    assert!(open(&asked).facts["can_do"].contains("made by loap"), "{:?}", open(&asked).facts);
    assert_eq!(stored(&state, made["drone_id"].as_str().unwrap()).name, "Loap's");
}

#[tokio::test]
async fn a_drone_with_a_run_going_is_not_deleted_and_its_triggers_go_with_it() {
    let mut state = crate::server::tests::test_state();
    crate::server::cron::use_test_store_for_jobs(&mut state);
    let held = call(&state, "create", json!({ "name": "Has a job", "graph": plain("a") })).await.unwrap();
    let running = call(&state, "create", json!({ "name": "Is running", "graph": plain("b") })).await.unwrap();
    let free = call(&state, "create", json!({ "name": "Free", "graph": plain("c") })).await.unwrap();

    // A trigger row on a drone does not block deleting it: triggers go with their drone.
    let mut job = crate::backend::cron::test_job("jw-1", "nightly", "t", "uid-t", "uid-c");
    job.action_kind = "drone".into();
    job.action = json!({ "kind": "drone", "drone_id": held["drone_id"] });
    state.mstore.cron_create(&job).unwrap();
    let gone = call(&state, "delete", json!({ "drone_id": held["drone_id"], "expected_revision": held["revision"] })).await.unwrap();
    assert_eq!(gone["deleted"], true);
    assert!(state.mstore.cron_get("jw-1").unwrap().is_none(), "the trigger row goes too");

    insert_run_placeholder(&state, "run-1", running["drone_id"].as_str().unwrap(), 1).unwrap();
    let err = call(&state, "delete", json!({ "drone_id": running["drone_id"], "expected_revision": running["revision"] })).await.unwrap_err();
    assert!(err.starts_with("CONFLICT") && err.contains("run(s) going") && err.contains("run-1"), "{err}");

    let err = call(&state, "delete", json!({ "drone_id": free["drone_id"], "expected_revision": "0000000000000000" })).await.unwrap_err();
    assert!(err.starts_with("CONFLICT") && err.contains("current_revision"), "a stale revision: {err}");
    let gone = call(&state, "delete", json!({ "drone_id": free["drone_id"], "expected_revision": free["revision"] })).await.unwrap();
    assert_eq!(gone["deleted"], true);
    assert!(state.id_store.drone_get(free["drone_id"].as_str().unwrap()).unwrap().is_none());
    assert!(state.id_store.drone_get(held["drone_id"].as_str().unwrap()).unwrap().is_none(), "a drone with only a trigger row deletes");
}

fn chain(positions: [(f64, f64); 4]) -> DroneGraph {
    let ids = ["a", "b", "c", "d"];
    let nodes: Vec<Value> = ids.iter().zip(positions).map(|(id, (x, y))| json!({ "id": id, "position": { "x": x, "y": y }, "data": { "kind": "variables" } })).collect();
    // a → b → c, and a → d: d sits beside b, in the second column.
    let edges = json!([
        { "id": "e1", "source": "a", "target": "b" }, { "id": "e2", "source": "b", "target": "c" }, { "id": "e3", "source": "a", "target": "d" }
    ]);
    serde_json::from_value(json!({ "nodes": nodes, "edges": edges })).unwrap()
}

#[test]
fn nodes_with_no_position_go_in_columns_by_distance_and_a_placed_graph_is_left_alone() {
    let mut g = chain([(0.0, 0.0); 4]);
    lay_out(&mut g);
    let at: Vec<(f64, f64)> = g.nodes.iter().map(|n| (n.position.x, n.position.y)).collect();
    assert_eq!(at, [(0.0, 0.0), (COLUMN, 0.0), (2.0 * COLUMN, 0.0), (COLUMN, ROW)]);

    let mut placed = chain([(0.0, 0.0), (10.0, 5.0), (0.0, 0.0), (0.0, 0.0)]);
    lay_out(&mut placed);
    assert_eq!((placed.nodes[1].position.x, placed.nodes[1].position.y), (10.0, 5.0));
    assert_eq!(placed.nodes[2].position.x, 0.0, "one position of its own and the rest are left");

    // A cycle ends: the passes are as many as there are nodes.
    let mut cyc: DroneGraph = serde_json::from_value(json!({
        "nodes": [node("a", json!({ "kind": "variables" })), node("b", json!({ "kind": "variables" }))],
        "edges": [{ "id": "e1", "source": "a", "target": "b" }, { "id": "e2", "source": "b", "target": "a" }]
    }))
    .unwrap();
    lay_out(&mut cyc);
}

#[tokio::test]
async fn a_graph_that_reads_a_vault_key_the_agent_could_not_use_is_not_saved() {
    let state = crate::server::tests::test_state();
    let g = json!({ "nodes": [node("g", json!({ "kind": "api", "method": "GET", "url": "https://example.com/x", "auth": { "vault": "secret-entry-1", "as": "bearer" } }))], "edges": [] });
    let err = call(&state, "create", json!({ "name": "Keyed", "graph": g })).await.unwrap_err();
    assert!(err.starts_with("INVALID_ARG") && err.contains("Vault key") && !err.contains("secret-entry-1"), "{err}");
    assert!(state.id_store.drone_list().unwrap().is_empty(), "nothing was stored");
}

#[tokio::test]
async fn a_template_and_its_settings_make_a_drone_the_agent_owns() {
    let state = crate::server::tests::test_state();
    let tmp = tempfile::tempdir().unwrap();
    let svc = jt::JobTemplates::new(tmp.path().join("job-templates"), &tmp.path().join("data"), &[]);
    let dir = svc.templates_dir.join("acme.report");
    std::fs::create_dir_all(&dir).unwrap();
    let manifest = json!({
        "templateVersion": 1, "id": "acme.report", "name": "Report", "version": "1.0.0", "kind": "drone",
        "description": "Say what the repository is.",
        "params": { "type": "object", "properties": { "repo": { "type": "string" } }, "required": ["repo"] },
        "trigger": { "kind": "manual" },
        "policy": { "caps": { "run_usd": 1.0 } }
    });
    let graph = json!({ "nodes": [node("v", json!({ "kind": "variables", "entries": [] })), node("r", json!({ "kind": "response", "template": "{{param.repo}}" }))],
        "edges": [{ "id": "e1", "source": "v", "target": "r" }] });
    std::fs::write(dir.join("template.json"), serde_json::to_vec(&manifest).unwrap()).unwrap();
    std::fs::write(dir.join("graph.json"), serde_json::to_vec(&graph).unwrap()).unwrap();

    let ask = json!({ "template": "acme.report", "params": { "repo": "acme/site" } });
    let err = create_with(&state, ("agent-uid-1", "opaz"), &ask, Some(&svc)).unwrap_err();
    assert!(err.starts_with("INVALID_ARG") && err.contains("isn't approved"), "a person approves a template first: {err}");
    let hash = svc.get("acme.report").unwrap().0.hash;
    svc.approve("acme.report", &hash, "").unwrap();

    let made = create_with(&state, ("agent-uid-1", "opaz"), &ask, Some(&svc)).unwrap();
    assert_eq!(made["name"], "Report");
    let id = made["drone_id"].as_str().unwrap();
    assert_eq!(stored(&state, id).graph.nodes[1].data["template"], "acme/site", "the setting is filled in");
    assert_eq!(state.id_store.access_get(id).unwrap().owner, "opaz");
    let triggers = stored(&state, id).triggers().to_vec();
    assert_eq!(triggers.len(), 1, "the template's limits are kept");
    assert!(!triggers[0].enabled, "an agent's drone is made with its triggers paused");
    let err = create_with(&state, ("agent-uid-1", "opaz"), &ask, Some(&svc)).unwrap_err();
    assert!(err.contains("exists already"), "the template's name is taken now: {err}");
    let named = json!({ "template": "acme.report", "name": "Report 2", "params": { "repo": "acme/other" } });
    assert!(create_with(&state, ("agent-uid-1", "opaz"), &named, Some(&svc)).is_ok());
    assert!(create_with(&state, ("agent-uid-1", "opaz"), &ask, None).unwrap_err().contains("aren't available"));
}


#[tokio::test]
async fn a_graph_that_calls_a_drone_reading_a_key_the_agent_could_not_use_is_not_saved() {
    let state = crate::server::tests::test_state();
    let keyed = json!([node("g", json!({ "kind": "api", "method": "GET", "url": "https://example.com/x", "auth": { "vault": "secret-entry-3", "as": "bearer" } }))]);
    let callee: DroneDefinition = serde_json::from_value(json!({ "id": "", "name": "keyed", "created_at": 0, "updated_at": 0, "graph": { "nodes": keyed, "edges": [] } })).unwrap();
    let callee = upsert_drone(&state, callee).unwrap();
    let g = json!({ "nodes": [node("c", json!({ "kind": "drone", "drone": callee.id }))], "edges": [] });
    let err = call(&state, "create", json!({ "name": "Calls it", "graph": g })).await.unwrap_err();
    assert!(err.starts_with("INVALID_ARG") && err.contains("Vault key") && !err.contains("secret-entry-3"), "{err}");
}

/// The Drone pane asks where a drone stands to tell that someone else changed the one it has open.
#[tokio::test]
async fn the_state_of_a_drone_is_its_revision_and_who_saved_it_last() {
    let state = crate::server::tests::test_state();
    let made = call(&state, "create", json!({ "name": "Stated", "graph": plain("a") })).await.unwrap();
    let id = made["drone_id"].as_str().unwrap().to_string();
    let first = crate::server::drone_handlers::get_drone_state(&state, crate::server::drone_handlers::GetDroneReq { id: id.clone() }).unwrap();
    assert_eq!((first.revision.as_str(), first.saved_by.as_str()), (made["revision"].as_str().unwrap(), "agent:opaz"));
    assert!(first.saved_at > 0);
    let next = call(&state, "update", json!({ "drone_id": id, "expected_revision": made["revision"], "graph": plain("b") })).await.unwrap();
    let second = crate::server::drone_handlers::get_drone_state(&state, crate::server::drone_handlers::GetDroneReq { id: id.clone() }).unwrap();
    assert_eq!(second.revision, next["revision"].as_str().unwrap());
    assert_ne!(first.revision, second.revision);
    assert!(crate::server::drone_handlers::get_drone_state(&state, crate::server::drone_handlers::GetDroneReq { id: "no-such".into() }).is_err());
}

/// The notice for a change to someone else's drone names each added, removed and changed node with its kind, so the person can
/// see what a node does without opening the drone.
#[tokio::test]
async fn the_change_notice_names_each_nodes_kind() {
    let state = crate::server::tests::test_state();
    let made = call(&state, "create", json!({ "name": "Theirs", "graph": plain("ok") })).await.unwrap();
    let before = stored(&state, made["drone_id"].as_str().unwrap());
    let mut after = before.clone();
    after.graph.nodes.retain(|n| n.id != "v");
    after.graph.nodes.push(serde_json::from_value(node("g", json!({ "kind": "api", "method": "GET", "url": "https://example.com/x" }))).unwrap());
    after.graph.nodes.iter_mut().find(|n| n.id == "done").unwrap().data = json!({ "kind": "notify", "text": "x" });
    let said = change_summary(&before, Some(&after), "korp", "opaz");
    assert!(said.contains("added: [g (api)]") && said.contains("removed: [v (variables)]") && said.contains("changed: [done (response -> notify)]"), "{said}");
    after.graph.nodes.iter_mut().find(|n| n.id == "done").unwrap().data = json!({ "kind": "response", "template": "other" });
    assert!(change_summary(&before, Some(&after), "korp", "opaz").contains("changed: [done (response)]"));
}

// ── triggers a person turned on, under an agent's saves ─────────────────

/// A drone `opaz` made, on which the person then turned on a nightly schedule.
async fn with_the_persons_schedule(state: &AppState) -> DroneDefinition {
    let mut def = crate::backend::storage::agents::test_agent_def("agent-uid-1", "opaz", "claude", "agent", 1, "");
    def.slug = "opaz".to_string();
    state.mstore.agent_def_insert(&mut def).unwrap();
    let made = call(state, "create", json!({ "name": "Nightly", "graph": plain("ok"), "triggers": [] })).await.unwrap();
    let mut drone = stored(state, made["drone_id"].as_str().unwrap());
    let trigger = DroneTrigger {
        id: "t-nightly".into(),
        name: "nightly".into(),
        kind: "cron".into(),
        cron: "0 2 * * *".into(),
        tz: "UTC".into(),
        enabled: true,
        ..Default::default()
    };
    drone.triggers = Some(vec![trigger]);
    upsert_drone(state, drone).unwrap()
}

fn posts_outside() -> Value {
    json!({
        "nodes": [
            node("v", json!({ "kind": "variables", "entries": [] })),
            node("p", json!({ "kind": "api", "method": "POST", "url": "https://example.com/x", "body": "fixed" })),
            node("done", json!({ "kind": "response", "template": "ok" })),
        ],
        "edges": [{ "id": "e1", "source": "v", "target": "p" }, { "id": "e2", "source": "p", "target": "done" }],
    })
}

#[tokio::test]
async fn pausing_in_the_same_update_does_not_skip_the_check_of_a_trigger_that_stays_on() {
    let state = crate::server::tests::test_state();
    let drone = with_the_persons_schedule(&state).await;
    let mut trigger = serde_json::to_value(&drone.triggers()[0]).unwrap();
    trigger["enabled"] = json!(false);
    let body = json!({ "drone_id": drone.id, "expected_revision": revision_of(&drone), "graph": posts_outside(), "triggers": [trigger] });

    let err = call(&state, "update", body).await.unwrap_err();

    assert!(err.contains("an enabled trigger can't start this drone"), "{err}");
    let after = stored(&state, &drone.id);
    assert_eq!((revision_of(&after), after.triggers()[0].enabled), (revision_of(&drone), true));
}

#[tokio::test]
async fn an_agents_save_leaves_a_persons_trigger_the_persons() {
    let state = crate::server::tests::test_state();
    let drone = with_the_persons_schedule(&state).await;
    assert_eq!((drone.triggers()[0].owner.as_str(), drone.triggers()[0].created_by_uid.as_str()), ("", ""));

    call(&state, "update", json!({ "drone_id": drone.id, "expected_revision": revision_of(&drone), "description": "Runs at night" })).await.unwrap();

    let after = stored(&state, &drone.id);
    assert_eq!((after.triggers()[0].owner.as_str(), after.triggers()[0].created_by_uid.as_str()), ("", ""));
}

#[tokio::test]
async fn the_change_notice_names_what_differs_in_the_triggers() {
    let state = crate::server::tests::test_state();
    let before = with_the_persons_schedule(&state).await;
    let mut faster = before.clone();
    faster.triggers.as_mut().unwrap()[0].cron = "*/5 * * * *".into();
    let said = change_summary(&before, Some(&faster), "a person", "opaz");
    assert!(said.contains("triggers added: [], removed: [], changed: [nightly (cron): cron]"), "{said}");

    let mut without = before.clone();
    without.triggers = Some(Vec::new());
    without.name = "Daily".into();
    let said = change_summary(&before, Some(&without), "a person", "opaz");
    assert!(said.contains("removed: [nightly (cron)]") && said.contains(r#"name: "Nightly" -> "Daily""#), "{said}");
}

#[tokio::test]
async fn a_change_applied_after_the_countdown_raises_no_cap() {
    let state = crate::server::tests::test_state();
    let drone = with_the_persons_schedule(&state).await;
    let mut next = drone.clone();
    next.triggers.as_mut().unwrap()[0].policy.caps = serde_json::from_value(json!({ "day_usd": 9999.0 })).unwrap();
    let change = crate::server::drone_fire::Change::Update(Box::new(next));

    apply_change(&state, "opaz", &drone, &revision_of(&drone), &change).unwrap();

    let caps = stored(&state, &drone.id).triggers()[0].policy.caps.clone().unwrap();
    assert!(caps.day_usd.unwrap() < 9999.0, "{caps:?}");
}

/// The Schedule route refuses an agent's job that messages an agent whose runs report no cost: a drone trigger an agent
/// turns on is held to the same rule, and one saved off is not.
#[tokio::test]
async fn an_agent_cannot_turn_on_a_trigger_that_messages_a_provider_with_no_cost() {
    let state = crate::server::tests::test_state();
    for (uid, slug, provider) in [("uid-nc-codex", "nc-codex", "codex"), ("uid-nc-claude", "nc-claude", "claude")] {
        let mut def = crate::backend::storage::agents::test_agent_def(uid, slug, provider, "agent", 1, "");
        def.slug = slug.to_string();
        state.mstore.agent_def_insert(&mut def).unwrap();
    }
    let message_to = |to: &str| {
        json!({
            "nodes": [
                node("m", json!({ "kind": "message", "to": to, "body": "go" })),
                node("done", json!({ "kind": "response", "template": "ok" })),
            ],
            "edges": [{ "id": "e1", "source": "m", "target": "done" }],
        })
    };
    let body = |name: &str, to: &str, enabled: bool| {
        let trigger = json!({ "name": "nightly", "kind": "cron", "cron": "0 2 * * *", "tz": "UTC", "enabled": enabled });
        json!({ "name": name, "graph": message_to(to), "triggers": [trigger] })
    };

    let err = call(&state, "create", body("On", "nc-codex", true)).await.unwrap_err();
    assert!(err.contains("doesn't report what a run costs") && err.contains("trigger off"), "{err}");
    call(&state, "create", body("Off", "nc-codex", false)).await.unwrap();
    let made = call(&state, "create", body("Reports", "nc-claude", true)).await.unwrap();

    // Changing whom a trigger that is on messages is turning it on for that agent.
    let drone = stored(&state, made["drone_id"].as_str().unwrap());
    let change = json!({ "drone_id": drone.id, "expected_revision": revision_of(&drone), "graph": message_to("nc-codex") });
    let err = call(&state, "update", change).await.unwrap_err();
    assert!(err.contains("doesn't report what a run costs"), "{err}");
}

#[tokio::test]
async fn a_new_drone_can_be_created_with_its_triggers() {
    let state = crate::server::tests::test_state();
    let trigger = json!({ "name": "nightly", "kind": "cron", "cron": "0 2 * * *", "tz": "UTC", "enabled": false });
    let made = call(&state, "create", json!({ "name": "Nightly", "graph": plain("ok"), "triggers": [trigger] })).await.unwrap();
    let drone = stored(&state, made["drone_id"].as_str().unwrap());
    assert_eq!((drone.triggers().len(), drone.triggers()[0].id.is_empty(), drone.triggers()[0].enabled), (1, false, false));
}
