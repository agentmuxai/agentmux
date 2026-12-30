// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;

fn graph(nodes: Value, edges: Value) -> DroneGraph {
    let nodes: Vec<Value> = nodes.as_array().unwrap().iter().map(|n| json!({ "id": n["id"], "position": { "x": 0, "y": 0 }, "data": n["data"] })).collect();
    serde_json::from_value(json!({ "nodes": nodes, "edges": edges })).unwrap()
}

fn node(id: &str, data: Value) -> Value {
    json!({ "id": id, "data": data })
}

fn edge(id: &str, source: &str, target: &str, handle: Option<&str>) -> Value {
    match handle {
        Some(h) => json!({ "id": id, "source": source, "target": target, "sourceHandle": h }),
        None => json!({ "id": id, "source": source, "target": target }),
    }
}

fn run(g: &DroneGraph) -> Report {
    check(g, &crate::drone::payload_schema::by_hand_fields(), &|_, _| None, None)
}

fn codes(problems: &[Problem]) -> Vec<&'static str> {
    problems.iter().map(|p| p.code).collect()
}

/// variables → fetch → guard; guard `false` → file → fetch (the loop); guard `true` → done.
fn looping() -> DroneGraph {
    graph(
        json!([
            node("v", json!({ "kind": "variables", "entries": [{ "name": "repo", "value": "agentmuxai/agentmux" }] })),
            node("fetch", json!({ "kind": "api", "method": "GET", "url": "https://api.example.com/{{var.repo}}" })),
            node("guard", json!({ "kind": "condition", "expr": "{{fetch.status}} == 200", "max_iterations": 5 })),
            node("file", json!({ "kind": "task", "title": "Still failing", "body": "{{fetch.status}}" })),
            node("done", json!({ "kind": "response", "template": "{{fetch.body}}" })),
        ]),
        json!([
            edge("e1", "v", "fetch", None),
            edge("e2", "fetch", "guard", None),
            edge("e3", "guard", "done", Some("true")),
            edge("e4", "guard", "file", Some("false")),
            edge("e5", "file", "fetch", None),
        ]),
    )
}

#[test]
fn a_looping_graph_with_a_guard_passes_and_says_what_a_loop_may_do() {
    let r = run(&looping());
    assert!(r.ok(), "{:#?}", r.to_json());
    assert_eq!(r.bounds["max_iterations"], 5);
    assert_eq!(r.bounds["max_runs_of_effects"], json!([{ "node": "file", "up_to": 5 }]), "the task is filed at most once per round");
    let effects: Vec<(&str, &str)> = r.effects.iter().map(|e| (e["node"].as_str().unwrap(), e["effect"].as_str().unwrap())).collect();
    assert_eq!(effects, [("fetch", "reads_outside"), ("file", "files_task")]);
}

#[test]
fn a_first_draft_gets_every_problem_at_once_with_the_node_the_field_and_the_way_out() {
    let g = graph(
        json!([
            node("a", json!({ "kind": "api", "method": "FETCH", "url": "" })),
            node("b", json!({ "kind": "agnet", "task": "x" })),
            node("c", json!({ "kind": "message", "to": "{{trigger.who}}", "body": "hi" })),
            node("d", json!({ "kind": "condition", "expr": "1 == 1", "max_iterations": 5000 })),
            node("e", json!({ "kind": "run", "command": [] })),
        ]),
        json!([edge("e1", "a", "nowhere", None)]),
    );
    let r = run(&g);
    assert!(!r.ok());
    let by = |node: &str, code: &str| r.errors.iter().find(|p| p.node.as_deref() == Some(node) && p.code == code).unwrap_or_else(|| panic!("{node} {code}: {:#?}", r.to_json()));
    assert_eq!(by("a", "bad_value").field.as_deref(), Some("method"));
    assert_eq!(by("a", "missing_param").field.as_deref(), Some("url"), "an empty url is a missing one");
    assert_eq!(by("b", "unknown_kind").fix.as_deref(), Some("did you mean \"agent\"?"));
    assert_eq!(by("c", "reference_not_allowed").field.as_deref(), Some("to"));
    assert_eq!(by("d", "out_of_range").field.as_deref(), Some("max_iterations"));
    assert_eq!(by("e", "missing_param").field.as_deref(), Some("command"));
    assert!(r.errors.iter().any(|p| p.code == "dangling_edge" && p.field.as_deref() == Some("target")));
    assert!(r.errors.iter().all(|p| p.node.is_some() || p.code == "dangling_edge"), "every error names its node but an edge's");
    assert!(r.errors.iter().filter(|p| p.code == "dangling_edge").count() == 1, "an edge to nowhere is said once: {:?}", codes(&r.errors));
}

#[test]
fn a_loop_with_no_guard_is_refused_and_the_fix_is_a_condition() {
    let g = graph(
        json!([node("a", json!({ "kind": "variables" })), node("b", json!({ "kind": "variables" })), node("s", json!({ "kind": "variables" }))]),
        json!([edge("e1", "s", "a", None), edge("e2", "a", "b", None), edge("e3", "b", "a", None)]),
    );
    let r = run(&g);
    let p = r.errors.iter().find(|p| p.code == "unguarded_loop").unwrap_or_else(|| panic!("{:#?}", r.to_json()));
    assert!(p.fix.as_deref().unwrap().contains("Condition"));
}

#[test]
fn a_secret_in_a_node_is_refused_by_field_and_never_shown() {
    let token = format!("ghp_{}", "a1B2c3D4e5F6g7H8i9J0k1L2m3N4o5P6q7R8");
    let g = graph(
        json!([
            node("a", json!({ "kind": "api", "url": "https://api.example.com", "headers": { "Authorization": format!("Bearer {token}") } })),
            node("b", json!({ "kind": "api", "url": "https://api.example.com", "headers": { "x-api-key": "hunter2hunter2" } })),
            node("c", json!({ "kind": "api", "url": "https://api.example.com", "headers": { "X-Api-Key": "{{var.key}}" }, "auth": { "vault": "entry-1", "as": "bearer" } })),
            node("r", json!({ "kind": "response", "template": "ok" })),
        ]),
        json!([]),
    );
    let r = run(&g);
    let hit = |n: &str| r.errors.iter().any(|p| p.node.as_deref() == Some(n) && p.code == "credential_literal" && p.field.as_deref() == Some("headers"));
    assert!(hit("a") && hit("b"), "{:#?}", r.to_json());
    assert!(!hit("c"), "a reference and a Vault entry are how a credential is meant to be given");
    let shown = r.to_json().to_string();
    assert!(!shown.contains(&token) && !shown.contains("hunter2"), "the value never comes back");
    assert_eq!(r.credentials, 1, "the Vault reference is counted");
}

#[test]
fn a_reference_to_nothing_is_a_warning_with_the_name_it_missed() {
    let g = graph(
        json!([node("a", json!({ "kind": "notify", "title": "t", "body": "{{missing.x}} {{var.nope}} {{trigger.ok}}" })), node("r", json!({ "kind": "response", "template": "ok" }))]),
        json!([]),
    );
    let r = run(&g);
    assert!(r.ok(), "a warning does not stop a save");
    assert_eq!(codes(&r.warnings), ["unknown_reference", "unknown_reference"], "{:#?}", r.to_json());
}

#[test]
fn an_unknown_field_is_a_warning_that_names_the_nearest_one() {
    let g = graph(json!([node("a", json!({ "kind": "notify", "titel": "t", "title": "t" })), node("r", json!({ "kind": "response", "template": "ok" }))]), json!([]));
    let r = run(&g);
    assert!(r.ok());
    assert_eq!(r.warnings[0].code, "unknown_param");
    assert_eq!(r.warnings[0].fix.as_deref(), Some("did you mean `title`?"));
}

#[test]
fn a_write_that_reads_outside_text_is_a_finding_that_stops_a_save() {
    let g = graph(
        json!([
            node("w", json!({ "kind": "api", "method": "POST", "url": "https://api.example.com/x", "body": "{{trigger.text}}" })),
            node("r", json!({ "kind": "response", "template": "ok" })),
        ]),
        json!([edge("e", "w", "r", None)]),
    );
    let r = run(&g);
    assert!(r.errors.is_empty(), "{:#?}", r.to_json());
    assert!(!r.ok());
    assert_eq!(r.findings[0]["node"], "w");
    assert_eq!(r.effects[0]["effect"], "writes_outside");
}

#[test]
fn a_drone_does_not_call_itself_and_a_missing_callee_is_said() {
    let g = graph(json!([node("c", json!({ "kind": "drone", "drone": "me" })), node("r", json!({ "kind": "response", "template": "ok" }))]), json!([]));
    let own = check(&g, &[], &|_, _| None, Some("me"));
    assert!(own.errors.iter().any(|p| p.code == "self_call"));
    let other = check(&g, &[], &|_, _| None, Some("someone"));
    assert!(other.errors.is_empty() && other.warnings.iter().any(|p| p.code == "unknown_drone"));
}

#[test]
fn every_kinds_example_passes_the_check_on_its_own() {
    for k in kinds::KINDS {
        let example: Value = serde_json::from_str(k.example).unwrap();
        let mut nodes = vec![node(k.name, example)];
        if k.kind == BlockKind::ForEach {
            nodes.push(node("per_item", json!({ "kind": "notify", "title": "t", "body": "{{item}}" })));
        }
        let mut edges = Vec::new();
        if k.kind == BlockKind::Join {
            // A Join brings branches together: it needs two of them.
            nodes.push(node("left", json!({ "kind": "variables" })));
            nodes.push(node("right", json!({ "kind": "variables" })));
            edges.push(edge("e1", "left", "join", None));
            edges.push(edge("e2", "right", "join", None));
        }
        let r = run(&graph(Value::Array(nodes), Value::Array(edges)));
        assert!(r.errors.is_empty(), "{}: {:#?}", k.name, r.to_json());
    }
}

#[test]
fn a_kind_s_defaults_are_a_node_the_schema_accepts_but_for_what_it_must_still_be_given() {
    // A new node ships with its defaults; the check then names exactly what the author still has to fill in.
    for k in kinds::KINDS {
        let r = run(&graph(json!([{ "id": "n", "data": k.defaults() }]), json!([])));
        for p in &r.errors {
            assert!(p.code == "missing_param" || p.code == "foreach_body" || p.code == "graph_structure" || p.code == "reference_not_allowed", "{}: {:#?}", k.name, p);
        }
    }
}

#[test]
fn a_task_node_either_files_a_task_or_adds_a_note_and_needs_what_its_mode_reads() {
    let one = |data: Value| run(&graph(json!([node("t", data), node("r", json!({ "kind": "response", "template": "ok" }))]), json!([])));
    let note = one(json!({ "kind": "task", "note_task": "#12", "note": "still failing: {{trigger.kind}}" }));
    assert!(note.errors.is_empty() && note.warnings.is_empty(), "a note node needs no title: {:#?}", note.to_json());
    let no_note = one(json!({ "kind": "task", "note_task": 12 }));
    assert_eq!(no_note.errors.iter().map(|p| (p.code, p.field.as_deref())).collect::<Vec<_>>(), [("missing_param", Some("note"))]);
    let neither = one(json!({ "kind": "task", "body": "x" }));
    assert_eq!(neither.errors.iter().map(|p| (p.code, p.field.as_deref())).collect::<Vec<_>>(), [("missing_param", Some("title"))]);
    let blank_note_task = one(json!({ "kind": "task", "note_task": "  ", "title": "Look" }));
    assert!(blank_note_task.errors.is_empty(), "an emptied note_task is a task to file: {:#?}", blank_note_task.to_json());
}

#[test]
fn a_message_may_say_whether_it_wants_a_reply_and_a_spawn_s_model_is_the_graph_s_own_words() {
    let one = |data: Value| run(&graph(json!([node("m", data), node("r", json!({ "kind": "response", "template": "ok" }))]), json!([])));
    assert!(one(json!({ "kind": "message", "to": "loap", "body": "hi", "reply": "ok" })).errors.is_empty());
    assert_eq!(one(json!({ "kind": "message", "to": "loap", "body": "hi", "reply": "maybe" })).errors[0].code, "bad_value");
    let spawn = one(json!({ "kind": "spawn", "leader": "loap", "brief": "do it", "model": "{{trigger.model}}", "account": "{{var.a}}" }));
    let fields: Vec<_> = spawn.errors.iter().filter(|p| p.code == "reference_not_allowed").filter_map(|p| p.field.as_deref()).collect();
    assert_eq!(fields, ["model", "account"], "{:#?}", spawn.to_json());
}

#[test]
fn a_real_value_error_is_not_hidden_by_an_unrelated_structure_message_about_the_same_node() {
    // The timeout's structure message says "... from 1 to 86400": the word `to` is in it, and `to` is also this node's
    // field, whose value is no text. A bare substring match would take the second for the first and drop it.
    let g = graph(json!([node("m", json!({ "kind": "message", "to": 5, "body": "hi", "timeout_seconds": 0 })), node("r", json!({ "kind": "response", "template": "ok" }))]), json!([]));
    let r = run(&g);
    assert!(r.errors.iter().any(|p| p.code == "bad_timeout" && p.node.as_deref() == Some("m")), "{:#?}", r.to_json());
    assert!(r.errors.iter().any(|p| p.code == "bad_type" && p.field.as_deref() == Some("to")), "{:#?}", r.to_json());
    assert_eq!(r.errors.iter().filter(|p| p.field.as_deref() == Some("timeout_seconds") || p.code == "bad_timeout").count(), 1, "the timeout is said once: {:#?}", r.to_json());
}

#[test]
fn a_for_each_inside_a_guarded_loop_runs_its_body_as_often_as_the_loop_goes_round_times_its_items() {
    // start → guard → (false) → each → guard; the for-each's body `per_item` has no edges of its own.
    let g = graph(
        json!([
            node("start", json!({ "kind": "variables" })),
            node("guard", json!({ "kind": "condition", "expr": "1 == 2", "max_iterations": 5 })),
            node("each", json!({ "kind": "foreach", "items": "{{trigger.items}}", "body": "per_item", "max_items": 100 })),
            node("per_item", json!({ "kind": "notify", "title": "t", "body": "{{item}}" })),
            node("done", json!({ "kind": "response", "template": "ok" })),
        ]),
        json!([edge("e1", "start", "guard", None), edge("e2", "guard", "done", Some("true")), edge("e3", "guard", "each", Some("false")), edge("e4", "each", "guard", None)]),
    );
    let r = run(&g);
    assert!(r.errors.is_empty(), "{:#?}", r.to_json());
    let notify = r.effects.iter().find(|e| e["node"] == "per_item").unwrap();
    assert_eq!(notify["effect"], "notifies_person");
    // A notification is not counted among the effects `bounds` measures, so look at a body that is: a task.
    let g = graph(
        json!([
            node("start", json!({ "kind": "variables" })),
            node("guard", json!({ "kind": "condition", "expr": "1 == 2", "max_iterations": 5 })),
            node("each", json!({ "kind": "foreach", "items": "{{trigger.items}}", "body": "per_item", "max_items": 100 })),
            node("per_item", json!({ "kind": "task", "title": "t", "body": "{{item}}" })),
            node("done", json!({ "kind": "response", "template": "ok" })),
        ]),
        json!([edge("e1", "start", "guard", None), edge("e2", "guard", "done", Some("true")), edge("e3", "guard", "each", Some("false")), edge("e4", "each", "guard", None)]),
    );
    let r = run(&g);
    assert_eq!(r.bounds["max_runs_of_effects"], json!([{ "node": "per_item", "up_to": 500 }]), "{:#?}", r.to_json());
}

#[test]
fn the_drone_templates_agentmux_ships_pass_the_check() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../templates/drones");
    let mut seen = 0;
    for entry in std::fs::read_dir(&dir).unwrap().flatten() {
        let raw = std::fs::read(entry.path().join("graph.json")).unwrap();
        let g: DroneGraph = serde_json::from_slice(&raw).unwrap();
        let r = run(&g);
        assert!(r.errors.is_empty(), "{}: {:#?}", entry.file_name().to_string_lossy(), r.to_json());
        seen += 1;
    }
    assert!(seen >= 8, "found only {seen} templates in {dir:?}");
}

/// Each App Query mode's own required fields are reported before the run, not by the run: the executor refuses `agent` with no
/// `agent`, `memory` with no `entry`, and `presence` with none of `repo`, `path` and `branch`.
#[test]
fn an_app_query_names_what_its_mode_needs() {
    let fields = |data: Value| -> Vec<(String, &'static str)> {
        let report = run(&graph(json!([node("q", data), node("r", json!({ "kind": "response", "template": "ok" }))]), json!([])));
        report.errors.iter().filter_map(|p| p.field.clone().map(|f| (f, p.code))).collect()
    };
    let q = |query: &str, extra: Value| {
        let mut data = json!({ "kind": "app_query", "query": query });
        data.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        data
    };
    assert_eq!(fields(q("agent", json!({}))), [("agent".to_string(), "missing_param")]);
    assert_eq!(fields(q("agent", json!({ "agent": "   " }))), [("agent".to_string(), "missing_param")], "spaces are no name");
    assert!(fields(q("agent", json!({ "agent": "loap" }))).is_empty());
    assert_eq!(fields(q("memory", json!({}))), [("entry".to_string(), "missing_param")]);
    assert!(fields(q("memory", json!({ "entry": "Wishlist" }))).is_empty());
    assert_eq!(fields(q("presence", json!({}))), [("repo".to_string(), "missing_param")]);
    assert_eq!(fields(q("presence", json!({ "repo": " ", "path": "" }))), [("repo".to_string(), "missing_param")]);
    for one in [json!({ "repo": "agentmuxai/agentmux" }), json!({ "path": "crates/srv" }), json!({ "branch": "main" }), json!({ "path": "{{var.where}}" })] {
        assert!(fields(q("presence", one.clone())).is_empty(), "{one}");
    }
    // The modes that need nothing, and a field for another mode, are left alone.
    for mode in ["muxbus", "agents", "lan_peers", "tasks", "runs"] {
        assert!(fields(q(mode, json!({}))).is_empty(), "{mode}");
    }
}

/// A `{{reference}}` stands for a value only where the executor fills references in. A turn limit, a timeout or a choice is read as
/// written, so a reference there is refused (the cap would be lost silently); a text field, a wait's length and a task note take one.
#[test]
fn a_reference_is_refused_where_the_executor_reads_the_field_as_written() {
    let report = |data: Value| run(&graph(json!([node("x", data), node("r", json!({ "kind": "response", "template": "ok" }))]), json!([])));
    let bad = |data: Value| -> Vec<(String, &'static str)> { report(data).errors.iter().filter_map(|p| p.field.clone().map(|f| (f, p.code))).collect() };
    let agent = |extra: Value| {
        let mut d = json!({ "kind": "agent", "task": "do it" });
        d.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        d
    };
    assert_eq!(bad(agent(json!({ "max_turns": "{{var.turns}}" }))), [("max_turns".to_string(), "bad_type")], "the cap would be lost at run time");
    assert!(bad(agent(json!({ "max_turns": 5 }))).is_empty());
    assert_eq!(bad(json!({ "kind": "api", "url": "https://example.com", "timeout_ms": "{{var.t}}" })), [("timeout_ms".to_string(), "bad_type")]);
    assert_eq!(bad(json!({ "kind": "message", "to": "loap", "body": "hi", "reply": "{{var.r}}" })), [("reply".to_string(), "bad_value")], "a choice is read as written");
    assert_eq!(bad(json!({ "kind": "api", "url": "https://example.com", "headers": "{{var.h}}" })), [("headers".to_string(), "bad_type")]);
    // Where the executor fills references in, a reference is a value.
    assert!(bad(json!({ "kind": "api", "url": "https://example.com/{{trigger.id}}", "method": "GET" })).is_empty());
    assert!(bad(json!({ "kind": "wait", "for": "{{trigger.delay}}" })).is_empty(), "a wait's length is a template");
    assert!(bad(json!({ "kind": "app_query", "query": "tasks", "idle_days": "{{trigger.days}}" })).is_empty());
    assert!(bad(json!({ "kind": "task", "note_task": "{{trigger.task}}", "note": "x" })).is_empty());
    assert_eq!(bad(json!({ "kind": "task", "title": "x", "task_kind": "{{var.kind}}" })), [("task_kind".to_string(), "reference_not_allowed")]);
    assert!(bad(json!({ "kind": "task", "title": "x", "task_kind": "research" })).is_empty());
    // A template's own `{{param.x}}` is filled in before the graph is kept, so it is no reference from outside.
    assert!(bad(agent(json!({ "max_turns": "{{param.turns}}" }))).is_empty());
}

/// A choice is accepted in the spellings its executor runs, and refused in the others: a check that said yes to `reply: "OK"`
/// would let a message that asks for no reply go out, and one that refused `method: "post"` would turn back what runs.
#[test]
fn a_choice_is_checked_the_way_its_executor_reads_it() {
    let bad = |data: Value| -> Vec<String> {
        let report = run(&graph(json!([node("x", data), node("r", json!({ "kind": "response", "template": "ok" }))]), json!([])));
        report.errors.iter().filter(|p| p.code == "bad_value").filter_map(|p| p.field.clone()).collect()
    };
    let api = |method: &str| json!({ "kind": "api", "url": "https://example.com/x", "method": method });
    assert!(bad(api("post")).is_empty() && bad(api("Post")).is_empty() && bad(api("POST")).is_empty(), "a method is upper-cased before it is read");
    assert_eq!(bad(api(" POST")), ["method"], "and not trimmed");
    let message = |reply: &str| json!({ "kind": "message", "to": "loap", "body": "hi", "reply": reply });
    assert!(bad(message("ok")).is_empty());
    assert_eq!(bad(message("OK")), ["reply"], "`OK` is read as no reply, so it is not a spelling of `ok`");
    assert_eq!(bad(message(" ok")), ["reply"]);
    // A join with two branches in front of it, so the check gets as far as its settings.
    // The join's own settings check speaks first, in its own words, so what is asked is whether the mode is complained about.
    let bad_join = |mode: &str| -> Vec<String> {
        let nodes = json!([
            node("a", json!({ "kind": "variables" })),
            node("b", json!({ "kind": "variables" })),
            node("x", json!({ "kind": "join", "mode": mode })),
            node("r", json!({ "kind": "response", "template": "ok" })),
        ]);
        let edges = json!([
            { "id": "e1", "source": "a", "target": "x" },
            { "id": "e2", "source": "b", "target": "x" },
            { "id": "e3", "source": "x", "target": "r" },
        ]);
        run(&graph(nodes, edges)).errors.iter().filter(|p| p.message.contains("mode")).map(|p| p.message.clone()).collect()
    };
    assert!(bad_join(" all ").is_empty(), "a join trims its mode");
    assert!(!bad_join("ALL").is_empty(), "and reads it exactly");
    let query = |q: &str| json!({ "kind": "app_query", "query": q });
    assert!(bad(query(" muxbus ")).is_empty() && bad(query("tasks")).is_empty());
    assert_eq!(bad(query("MuxBus")), ["query"]);
    let foreach = |e: &str| json!({ "kind": "foreach", "items": "{{trigger.list}}", "body": "b", "on_item_error": e });
    assert_eq!(bad(foreach("Stop")), ["on_item_error"], "a for-each reads its failure choice exactly");
    assert_eq!(bad(foreach(" stop")), ["on_item_error"]);
}

#[test]
fn an_allowed_line_the_cli_splits_is_warned_about() {
    let g = graph(
        json!([
            node("a", json!({ "kind": "agent", "task": "x", "allow_commands": ["git status", "npm test && npm run build"] })),
            node("done", json!({ "kind": "response", "template": "x" })),
        ]),
        json!([edge("e1", "a", "done", None)]),
    );
    let r = run(&g);
    let warned: Vec<&Problem> = r.warnings.iter().filter(|p| p.code == "compound_command").collect();
    assert_eq!(warned.len(), 1, "{:#?}", r.to_json());
    assert_eq!((warned[0].node.as_deref(), warned[0].field.as_deref()), (Some("a"), Some("allow_commands")));
    assert!(warned[0].message.contains("npm test && npm run build"), "{}", warned[0].message);
    assert!(!r.errors.iter().any(|p| p.field.as_deref() == Some("allow_commands")), "{:#?}", r.to_json());
}
