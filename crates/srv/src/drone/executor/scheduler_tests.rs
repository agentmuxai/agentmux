// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use serde_json::{json, Value};

use super::*;
use crate::drone::executor::run_drone;
use crate::drone::types::NodePosition;

fn node(id: &str, data: Value) -> FlowNode {
    FlowNode { id: id.to_string(), position: NodePosition::default(), data, node_type: None }
}

fn edge(id: &str, source: &str, target: &str, handle: Option<&str>) -> FlowEdge {
    FlowEdge {
        id: id.to_string(),
        source: source.to_string(),
        target: target.to_string(),
        source_handle: handle.map(str::to_string),
        target_handle: None,
    }
}

fn vars(id: &str, name: &str, value: &str) -> FlowNode {
    node(id, json!({ "kind": "variables", "entries": [{ "name": name, "value": value }] }))
}

fn response(id: &str, template: &str) -> FlowNode {
    node(id, json!({ "kind": "response", "template": template }))
}

/// start sets n to "x"; step adds an "x"; the guard asks whether n is `want`.
/// True goes on to `done`, false goes round to step. `guard` adds to the
/// guard's own settings.
fn counting_loop(want: &str, guard: Value, done_template: &str) -> DroneGraph {
    let mut cond = json!({ "kind": "condition", "expr": format!("{{{{var.n}}}} == {want}") });
    cond.as_object_mut().unwrap().extend(guard.as_object().cloned().unwrap_or_default());
    DroneGraph {
        nodes: vec![vars("start", "n", "x"), vars("step", "n", "{{var.n}}x"), node("guard", cond), response("done", done_template)],
        edges: vec![
            edge("e1", "start", "step", None),
            edge("e2", "step", "guard", None),
            edge("e3", "guard", "done", Some("true")),
            edge("e4", "guard", "step", Some("false")),
        ],
    }
}

struct Outcome {
    result: Result<Value, String>,
    /// Each block's finished outputs, in the order they came.
    done: Vec<(String, Value)>,
    states: HashMap<String, BlockState>,
}

impl Outcome {
    fn times(&self, id: &str) -> usize {
        self.done.iter().filter(|(b, _)| b == id).count()
    }
}

async fn run(graph: DroneGraph) -> Outcome {
    run_with(graph, Value::Null).await
}

async fn run_with(graph: DroneGraph, trigger: Value) -> Outcome {
    let mut handle = run_drone("d".to_string(), graph, trigger, (None, None)).await.unwrap();
    let mut done = Vec::new();
    let mut result = Err("no end".to_string());
    while let Some(ev) = handle.events.recv().await {
        match ev {
            RunEvent::BlockDone { block_id, output, .. } => done.push((block_id, output)),
            RunEvent::RunDone { output, .. } => result = Ok(output),
            RunEvent::RunFailed { error, .. } => result = Err(error),
            _ => {}
        }
    }
    let states = handle.final_states.lock().await.clone();
    Outcome { result, done, states }
}

#[tokio::test]
async fn a_guarded_loop_goes_round_until_its_guard_lets_the_run_out() {
    let out = run(counting_loop("xxxx", json!({}), "{{var.n}}")).await;
    assert_eq!(out.result, Ok(json!("xxxx")));
    assert_eq!(out.times("start"), 1);
    assert_eq!(out.times("step"), 3, "x, then three more to reach xxxx");
    assert_eq!(out.times("guard"), 3);
    assert_eq!(out.times("done"), 1, "the block after the loop runs once, when the loop is over");
    assert_eq!(out.states["done"].status, "done");
}

#[tokio::test]
async fn a_loop_that_hits_its_limit_ends_the_run_and_says_why() {
    let out = run(counting_loop("never", json!({ "max_iterations": 3 }), "unreached")).await;
    let why = out.result.clone().unwrap_err();
    assert!(why.contains("stopped after 3 of at most 3 iterations") && why.contains("guard"), "{why}");
    assert_eq!(out.times("step"), 3, "three passes, no more");
    assert_eq!(out.times("done"), 0);
}

#[tokio::test]
async fn a_loop_may_be_left_at_its_limit_and_the_run_goes_on() {
    let g = counting_loop("never", json!({ "max_iterations": 3, "on_cap": "exit_loop" }), "capped={{guard.capped}} n={{var.n}}");
    let out = run(g).await;
    assert_eq!(out.result, Ok(json!("capped=true n=xxxx")));
    assert_eq!(out.times("step"), 3, "three passes, then out");
}

#[tokio::test]
async fn leaving_a_loop_at_its_limit_does_not_take_the_guards_error_edge() {
    let mut g = counting_loop("never", json!({ "max_iterations": 3, "on_cap": "exit_loop" }), "capped={{guard.capped}}");
    g.nodes.push(response("handler", "caught"));
    g.edges.push(edge("e5", "guard", "handler", Some("error")));
    let out = run(g).await;
    assert_eq!(out.result, Ok(json!("capped=true")));
    assert_eq!(out.states["done"].status, "done");
    assert_eq!(out.states["handler"].status, "skipped", "the guard did not fail");
}

#[tokio::test]
async fn a_block_that_runs_again_can_read_its_earlier_outputs() {
    let out = run(counting_loop("xxxx", json!({}), "{{var.n}}")).await;
    let steps: Vec<&Value> = out.done.iter().filter(|(b, _)| b == "step").map(|(_, o)| o).collect();
    assert!(steps[0].get("history").is_none(), "the first run has none");
    assert_eq!(steps[1]["history"].as_array().unwrap().len(), 1);
    let last = steps[2]["history"].as_array().unwrap();
    assert_eq!(last.len(), 2);
    assert_eq!(last[1]["vars"]["n"], "xxx", "newest last");
    assert!(last[1].get("history").is_none(), "a history does not nest");
}

#[tokio::test]
async fn a_loop_with_no_condition_in_it_fails_before_any_block_runs() {
    let g = DroneGraph {
        nodes: vec![vars("start", "n", "x"), vars("a", "n", "{{var.n}}x"), vars("b", "n", "{{var.n}}y")],
        edges: vec![edge("e1", "start", "a", None), edge("e2", "a", "b", None), edge("e3", "b", "a", None)],
    };
    let out = run(g).await;
    assert!(out.result.unwrap_err().contains("no Condition"));
    assert!(out.done.is_empty(), "nothing ran");
}

#[tokio::test]
async fn a_block_after_two_branches_runs_once_when_either_is_taken() {
    // c (true) → t → d; c (false) → f → d. Only t runs, so d runs after it.
    let g = DroneGraph {
        nodes: vec![
            node("c", json!({ "kind": "condition", "expr": "1 < 2" })),
            vars("t", "v", "t"),
            vars("f", "v", "f"),
            response("d", "{{var.v}}"),
        ],
        edges: vec![
            edge("e1", "c", "t", Some("true")),
            edge("e2", "c", "f", Some("false")),
            edge("e3", "t", "d", None),
            edge("e4", "f", "d", None),
        ],
    };
    let out = run(g).await;
    assert_eq!(out.result, Ok(json!("t")));
    assert_eq!(out.states["f"].status, "skipped");
    assert_eq!(out.times("d"), 1);
}

#[tokio::test]
async fn a_block_outside_a_loop_runs_once_however_many_times_the_loop_goes_round() {
    // The guard's false branch also leads to `side`, which is not part of the loop.
    let mut g = counting_loop("xxxx", json!({}), "{{var.n}}");
    g.nodes.push(response("side", "side"));
    g.edges.push(edge("e5", "guard", "side", Some("false")));
    let out = run(g).await;
    assert_eq!(out.result, Ok(json!("xxxx")));
    assert_eq!(out.times("step"), 3);
    assert_eq!(out.times("side"), 1);
}

#[test]
fn a_loops_cost_and_time_limits_end_it_with_their_reason() {
    let (tx, _rx) = mpsc::unbounded_channel();
    let states: States = Arc::new(tokio::sync::Mutex::new(HashMap::new()));
    let graph = counting_loop("never", json!({ "max_cost_usd": 1.0, "max_minutes": 5 }), "unreached");
    let plan = schedule::analyze(&graph).unwrap();
    let guard = plan.guards["guard"].clone();
    let mut s = Scheduler::new("r", &graph, plan, ExecutionScope::new(), Limits::default(), &tx, &states);
    assert_eq!(s.loop_cap("guard", &guard), None, "nothing spent, nothing elapsed");
    s.spent_by.insert("step", 0.6);
    s.spent_by.insert("guard", 0.5);
    s.spent_by.insert("done", 9.0); // outside the loop: not the loop's spend
    let why = s.loop_cap("guard", &guard).unwrap();
    assert!(why.contains("the loop at guard spent $1.10, its cap of $1.00"), "{why}");
    s.spent_by.clear();
    s.loop_started.insert("guard".to_string(), Instant::now() - std::time::Duration::from_secs(6 * 60));
    let why = s.loop_cap("guard", &guard).unwrap();
    assert!(why.contains("ran 6.0 minutes, its cap of 5 minutes"), "{why}");
}

#[tokio::test]
async fn a_loops_clock_starts_with_the_first_block_of_its_cycle() {
    let (tx, _rx) = mpsc::unbounded_channel();
    let states: States = Arc::new(tokio::sync::Mutex::new(HashMap::new()));
    let graph = counting_loop("never", json!({ "max_minutes": 5 }), "unreached");
    let plan = schedule::analyze(&graph).unwrap();
    let mut s = Scheduler::new("r", &graph, plan, ExecutionScope::new(), Limits::default(), &tx, &states);
    s.enqueue("start", false);
    s.step("start", false).await.unwrap();
    assert!(s.loop_started.is_empty(), "the start block is not in the cycle");
    s.step("step", false).await.unwrap();
    assert!(s.loop_started.contains_key("guard"), "the first pass counts toward the loop's time, before the guard has gone round");
}

#[tokio::test]
async fn a_block_with_a_forward_edge_and_a_back_edge_keeps_its_forward_edge() {
    // b leads on to c inside the cycle and also back to the guard a; c leads back too.
    let g = DroneGraph {
        nodes: vec![
            vars("start", "n", "x"),
            node("a", json!({ "kind": "condition", "expr": "{{var.n}} == xxxx" })),
            vars("b", "n", "{{var.n}}x"),
            vars("c", "m", "y"),
            response("done", "{{var.n}}"),
        ],
        edges: vec![
            edge("e1", "start", "a", None),
            edge("e2", "a", "b", Some("false")),
            edge("e3", "a", "done", Some("true")),
            edge("e4", "b", "c", None),
            edge("e5", "b", "a", None),
            edge("e6", "c", "a", None),
        ],
    };
    // Two ways back into one guard is not a loop with a clear count, so only
    // the edge's own fate is asserted: c is not skipped by the trip back.
    let out = run(g).await;
    assert!(out.times("c") >= 1, "c ran: its edge from b was not erased by the trip back");
}

#[tokio::test]
async fn a_loop_collects_into_a_list_and_adds_up_a_number_with_reducers() {
    let mut g = counting_loop("xxxx", json!({}), "{{var.log}} total={{var.total}}");
    g.nodes[1] = node(
        "step",
        json!({ "kind": "variables", "entries": [
            { "name": "n", "value": "{{var.n}}x" },
            { "name": "log", "value": "{{var.n}}", "reducer": "append" },
            { "name": "total", "value": 10, "reducer": "add" },
        ]}),
    );
    let out = run(g).await;
    assert_eq!(out.result, Ok(json!(r#"["xx","xxx","xxxx"] total=30"#)));
}

#[tokio::test]
async fn the_run_marks_what_came_from_outside_as_tainted_for_the_state() {
    let (tx, _rx) = mpsc::unbounded_channel();
    let states: States = Arc::new(tokio::sync::Mutex::new(HashMap::new()));
    let graph = DroneGraph {
        nodes: vec![
            vars("a", "x", "{{trigger.title}}"),
            node("c", json!({ "kind": "condition", "expr": "{{var.x}} == hi" })),
            response("r", "{{c.result}} {{var.x}}"),
        ],
        edges: vec![edge("e1", "a", "c", None), edge("e2", "c", "r", None)],
    };
    let plan = schedule::analyze(&graph).unwrap();
    let scope = ExecutionScope::with_trigger(json!({ "title": "hi" }));
    let mut s = Scheduler::new("r", &graph, plan, scope, Limits::default(), &tx, &states);
    s.seed_roots();
    s.drive().await.unwrap();
    assert!(s.scope.state.get("x").unwrap().tainted);
    assert_eq!(s.scope.bits["c"], (false, true), "a boolean made from tainted text is derived, not tainted");
    assert_eq!(s.scope.bits["r"], (true, false), "a response reading the tainted variable is tainted");
}


fn each(extra: Value, items: Value) -> (DroneGraph, Value) {
    let mut data = json!({ "kind": "foreach", "items": "{{trigger.list}}", "body": "work" });
    data.as_object_mut().unwrap().extend(extra.as_object().cloned().unwrap_or_default());
    let g = DroneGraph {
        nodes: vec![
            vars("start", "init", "begin"),
            node("each", data),
            // The body adds the item to a list; the response reads the list.
            node("work", json!({ "kind": "variables", "entries": [{ "name": "seen", "value": "{{item.name}}#{{index}}", "reducer": "append" }] })),
            response("done", "{{each.count}} {{var.seen}}"),
        ],
        edges: vec![edge("e1", "start", "each", None), edge("e2", "each", "done", None)],
    };
    (g, json!({ "list": items }))
}


#[tokio::test]
async fn runs_the_body_once_per_item_with_item_and_index() {
    let (g, trigger) = each(json!({}), json!([{ "name": "a" }, { "name": "b" }, { "name": "c" }]));
    let out = run_with(g, trigger).await;
    assert_eq!(out.result, Ok(json!(r#"3 ["a#0","b#1","c#2"]"#)));
    assert_eq!(out.times("work"), 3);
    let each = &out.done.iter().find(|(b, _)| b == "each").unwrap().1;
    assert_eq!(each["results"].as_array().unwrap().len(), 3);
    assert_eq!(each["capped"], false);
}

#[tokio::test]
async fn an_empty_list_runs_nothing_and_the_run_goes_on() {
    let (g, trigger) = each(json!({}), json!([]));
    let out = run_with(g, trigger).await;
    assert_eq!(out.times("work"), 0);
    assert_eq!(out.times("done"), 1);
}

#[tokio::test]
async fn more_items_than_max_items_stop_the_run_naming_both_numbers() {
    let items: Vec<Value> = (0..150).map(|i| json!({ "name": format!("n{i}") })).collect();
    let (g, trigger) = each(json!({}), json!(items));
    let out = run_with(g, trigger).await;
    let why = out.result.clone().unwrap_err();
    assert!(why.contains("stopped after 100 of 150 items"), "{why}");
    assert_eq!(out.times("work"), 100, "the first hundred ran, no more");
}

#[tokio::test]
async fn exit_loop_goes_on_after_max_items_with_capped_set() {
    let items: Vec<Value> = (0..5).map(|i| json!({ "name": format!("n{i}") })).collect();
    let (g, trigger) = each(json!({ "max_items": 2, "on_cap": "exit_loop" }), json!(items));
    let out = run_with(g, trigger).await;
    assert_eq!(out.times("work"), 2);
    let each = &out.done.iter().find(|(b, _)| b == "each").unwrap().1;
    assert_eq!((each["capped"].clone(), each["count"].clone()), (json!(true), json!(2)));
    assert!(each["capped_reason"].as_str().unwrap().contains("2 of 5"));
    assert_eq!(out.times("done"), 1);
}

#[tokio::test]
async fn a_failed_item_stops_the_run_or_is_recorded_as_chosen() {
    // `add` of text onto a number fails on the second item.
    let body = json!({ "kind": "variables", "entries": [{ "name": "n", "value": "{{item}}", "reducer": "add" }] });
    let build = |extra: Value| {
        let mut data = json!({ "kind": "foreach", "items": "{{trigger.list}}", "body": "work" });
        data.as_object_mut().unwrap().extend(extra.as_object().cloned().unwrap());
        DroneGraph {
            nodes: vec![vars("start", "x", "1"), node("each", data), node("work", body.clone()), response("done", "ok")],
            edges: vec![edge("e1", "start", "each", None), edge("e2", "each", "done", None)],
        }
    };
    let trigger = json!({ "list": [1, "two", 3] });
    let out = run_with(build(json!({})), trigger.clone()).await;
    assert!(out.result.clone().unwrap_err().contains("item 1"), "{:?}", out.result);
    let kept = run_with(build(json!({ "on_item_error": "continue" })), trigger).await;
    assert_eq!(kept.result, Ok(json!("ok")));
    let each = &kept.done.iter().find(|(b, _)| b == "each").unwrap().1;
    assert_eq!(each["errors"].as_array().unwrap().len(), 1);
    assert_eq!(each["errors"][0]["index"], 1);
    assert_eq!(each["count"], 3, "the failed item is counted");
}

#[tokio::test]
async fn items_that_are_not_a_list_fail_the_block_and_say_what_they_were() {
    let (g, trigger) = each(json!({}), json!("nope"));
    let out = run_with(g, trigger).await;
    let why = out.result.unwrap_err();
    assert!(why.contains("items must be a list") && why.contains("text"), "{why}");
}

/// The run's events until it ends: how it ended, and the blocks that finished.
async fn end_of(mut handle: crate::drone::executor::engine::RunHandle) -> (String, Vec<String>) {
    let (mut ended, mut done) = (String::new(), Vec::new());
    while let Some(ev) = handle.events.recv().await {
        match ev {
            RunEvent::BlockDone { block_id, .. } => done.push(block_id),
            RunEvent::RunDone { .. } => ended = "done".to_string(),
            RunEvent::RunFailed { error, .. } => ended = format!("failed: {error}"),
            RunEvent::RunCancelled { reason, .. } => ended = format!("cancelled: {reason}"),
            _ => {}
        }
    }
    (ended, done)
}

#[tokio::test]
async fn a_cancelled_run_runs_no_more_blocks_and_ends_with_the_reason() {
    // The run is spawned but cannot start until this test awaits.
    let handle = run_drone("d".to_string(), counting_loop("never", json!({ "max_iterations": 1000 }), "unreached"), Value::Null, (None, None)).await.unwrap();
    assert!(crate::drone::executor::cancel_run(&handle.run_id, "stopped by a person"));
    assert!(!crate::drone::executor::cancel_run(&handle.run_id, "again"), "a stopped run is stopped once");
    let states = handle.final_states.clone();
    let (ended, done) = end_of(handle).await;
    assert_eq!(ended, "cancelled: stopped by a person", "the first reason stays");
    assert!(done.is_empty(), "{done:?}");
    assert!(states.lock().await.values().all(|s| s.status != "done"));
}

#[tokio::test]
async fn a_run_that_is_not_going_cannot_be_cancelled() {
    assert!(!crate::drone::executor::cancel_run("no-such-run", "x"));
    let handle = run_drone("d".to_string(), counting_loop("xx", json!({}), "{{var.n}}"), Value::Null, (None, None)).await.unwrap();
    let run_id = handle.run_id.clone();
    let (ended, _) = end_of(handle).await;
    assert_eq!(ended, "done");
    assert!(!crate::drone::executor::cancel_run(&run_id, "too late"), "a finished run is not kept");
}

#[tokio::test(start_paused = true)]
async fn a_block_that_takes_longer_than_its_timeout_fails_and_says_how_long() {
    let slow = |secs| async move {
        tokio::time::sleep(Duration::from_secs(secs)).await;
        Ok::<_, String>(1)
    };
    assert_eq!(within(Some(Duration::from_secs(2)), slow(60)).await, Err("timed out after 2 seconds".to_string()));
    assert_eq!(within(Some(Duration::from_secs(90)), slow(600)).await, Err("timed out after 90 seconds".to_string()));
    assert_eq!(within(Some(Duration::from_secs(900)), slow(1000)).await, Err("timed out after 15 minutes".to_string()));
    assert_eq!(within(Some(Duration::from_secs(7200)), slow(8000)).await, Err("timed out after 2 hours".to_string()));
    assert_eq!(within(Some(Duration::from_secs(5)), slow(1)).await, Ok(1));
    assert_eq!(within(None, slow(100_000)).await, Ok(1), "no limit, no timeout");
}

#[test]
fn a_blocks_own_timeout_is_a_whole_number_of_seconds_up_to_a_day() {
    let with_timeout = |t: Value| DroneGraph { nodes: vec![node("a", json!({ "kind": "variables", "entries": [], "timeout_seconds": t }))], edges: vec![] };
    for ok in [json!(1), json!(900), json!(86_400)] {
        assert!(schedule::analyze(&with_timeout(ok.clone())).is_ok(), "{ok}");
    }
    for bad in [json!(0), json!(86_401), json!(-5), json!(1.5), json!("30")] {
        let issues = schedule::analyze(&with_timeout(bad.clone())).unwrap_err();
        assert!(issues.iter().any(|i| i.message.contains("timeout_seconds must be a whole number from 1 to 86400")), "{bad}: {issues:?}");
    }
    assert_eq!(default_timeout(BlockKind::Agent), Some(Duration::from_secs(900)));
    assert_eq!(default_timeout(BlockKind::Variables), None);
}

/// A block that always fails: its reducer is not one.
fn failing(id: &str) -> FlowNode {
    node(id, json!({ "kind": "variables", "entries": [{ "name": "x", "value": "1", "reducer": "bogus" }] }))
}

fn with_handler(risky: FlowNode) -> DroneGraph {
    DroneGraph {
        nodes: vec![risky, response("handler", "caught: {{risky.error}}"), response("fine", "all good")],
        edges: vec![edge("e1", "risky", "fine", None), edge("e2", "risky", "handler", Some("error"))],
    }
}

#[tokio::test]
async fn a_failed_block_goes_to_its_error_edge_and_the_run_goes_on() {
    let out = run(with_handler(failing("risky"))).await;
    let said = out.result.clone().unwrap();
    assert!(said.as_str().unwrap().starts_with("caught: block risky failed:"), "{said}");
    assert_eq!(out.states["risky"].status, "error", "the block still shows as failed");
    assert_eq!(out.states["handler"].status, "done");
    assert_eq!(out.states["fine"].status, "skipped", "a block that failed takes no other edge");
}

#[tokio::test]
async fn a_block_that_works_leaves_its_error_edge_alone() {
    let out = run(with_handler(vars("risky", "n", "x"))).await;
    assert_eq!(out.result, Ok(json!("all good")));
    assert_eq!(out.states["handler"].status, "skipped");
}

#[tokio::test]
async fn a_failed_block_with_no_error_edge_fails_the_run() {
    let g = DroneGraph { nodes: vec![failing("risky"), response("fine", "all good")], edges: vec![edge("e1", "risky", "fine", None)] };
    let out = run(g).await;
    assert!(out.result.unwrap_err().starts_with("block risky failed:"));
    assert!(!out.states.contains_key("fine"), "never reached");
}

async fn events_of(graph: DroneGraph) -> Vec<RunEvent> {
    let mut handle = run_drone("d".to_string(), graph, Value::Null, (None, None)).await.unwrap();
    let mut events = Vec::new();
    while let Some(ev) = handle.events.recv().await {
        events.push(ev);
    }
    events
}

#[tokio::test]
async fn each_pass_of_a_loop_after_the_first_is_announced() {
    let events = events_of(counting_loop("xxxx", json!({}), "{{var.n}}")).await;
    let passes: Vec<u32> = events.iter().filter_map(|e| if let RunEvent::LoopIteration { block_id, iteration, .. } = e { assert_eq!(block_id, "guard"); Some(*iteration) } else { None }).collect();
    assert_eq!(passes, [2, 3]);
    assert!(!events.iter().any(|e| matches!(e, RunEvent::CapReached { .. })));
}

#[tokio::test]
async fn a_limit_that_is_met_is_announced_whether_the_run_ends_or_goes_on() {
    for (on_cap, ends) in [("end_run", true), ("exit_loop", false)] {
        let events = events_of(counting_loop("never", json!({ "max_iterations": 3, "on_cap": on_cap }), "out")).await;
        let caps: Vec<(&String, &String)> = events.iter().filter_map(|e| if let RunEvent::CapReached { block_id, reason, .. } = e { Some((block_id, reason)) } else { None }).collect();
        assert_eq!(caps.len(), 1, "{on_cap}: {caps:?}");
        assert_eq!(caps[0].0, "guard");
        assert!(caps[0].1.contains("3 of at most 3 iterations"), "{}", caps[0].1);
        assert_eq!(events.iter().any(|e| matches!(e, RunEvent::RunFailed { .. })), ends, "{on_cap}");
    }
}

#[tokio::test]
async fn an_inner_loops_second_pass_still_joins_the_branch_beside_it() {
    // start > head > (draft > check, notes) > merge > gate > done; check goes back to draft once, gate would go back to head.
    let graph = DroneGraph {
        nodes: vec![
            vars("start", "n", ""),
            vars("head", "h", "1"),
            vars("draft", "n", "{{var.n}}x"),
            vars("notes", "m", "1"),
            node("check", json!({ "kind": "condition", "expr": "{{var.n}} == xx" })),
            vars("merge", "k", "1"),
            node("gate", json!({ "kind": "condition", "expr": "1 == 1" })),
            response("done", "{{var.n}}"),
        ],
        edges: vec![
            edge("e1", "start", "head", None),
            edge("e2", "head", "draft", None),
            edge("e3", "head", "notes", None),
            edge("e4", "draft", "check", None),
            edge("e5", "check", "draft", Some("false")),
            edge("e6", "check", "merge", Some("true")),
            edge("e7", "notes", "merge", None),
            edge("e8", "merge", "gate", None),
            edge("e9", "gate", "head", Some("false")),
            edge("e10", "gate", "done", Some("true")),
        ],
    };
    let out = run(graph).await;
    assert_eq!(out.result, Ok(json!("xx")));
    for id in ["draft", "check"] {
        assert_eq!(out.times(id), 2, "{id}");
    }
    for id in ["head", "notes", "merge", "gate", "done"] {
        assert_eq!(out.times(id), 1, "{id}");
    }
}

#[tokio::test]
async fn an_if_else_inside_a_loop_is_not_counted_as_its_limit() {
    // poll > branch (parse or note) > gate, which goes round until the thirtieth pass, its limit 40.
    let done = "x".repeat(30);
    let graph = DroneGraph {
        nodes: vec![
            vars("start", "n", ""),
            vars("poll", "n", "{{var.n}}x"),
            node("branch", json!({ "kind": "condition", "expr": "{{var.n}} == x" })),
            vars("parse", "p", "1"),
            vars("note", "m", "1"),
            node("gate", json!({ "kind": "condition", "expr": format!("{{{{var.n}}}} == {done}"), "max_iterations": 40 })),
            response("done", "{{var.n}}"),
        ],
        edges: vec![
            edge("e1", "start", "poll", None),
            edge("e2", "poll", "branch", None),
            edge("e3", "branch", "parse", Some("true")),
            edge("e4", "branch", "note", Some("false")),
            edge("e5", "parse", "gate", None),
            edge("e6", "note", "gate", None),
            edge("e7", "gate", "poll", Some("false")),
            edge("e8", "gate", "done", Some("true")),
        ],
    };
    let plan = schedule::analyze(&graph).unwrap();
    assert_eq!(plan.guards.keys().map(String::as_str).collect::<Vec<_>>(), ["gate"]);
    let out = run(graph).await;
    assert_eq!(out.result, Ok(json!(done)));
    assert_eq!((out.times("poll"), out.times("parse"), out.times("note")), (30, 1, 29));
}

/// A result line as the CLI writes it (2.1.301, its ids blanked): the cost is `total_cost_usd`.
const RESULT_LINE: &str = include_str!("../../../../srv-core/src/agents/translator/claude_result_line.json");
const COST: &str = "\"total_cost_usd\":0.0006554000000000001,";

/// An Agent block then a Response, under a $1 run limit, the CLI answering `line`: how it ended, what it spent, its states.
async fn one_agent_run(agent: Value, line: String) -> (Result<Value, RunEnd>, f64, HashMap<String, BlockState>) {
    let graph = DroneGraph { nodes: vec![node("ask", agent), response("done", "over")], edges: vec![edge("e1", "ask", "done", None)] };
    let (tx, _rx) = mpsc::unbounded_channel();
    let states: States = Arc::new(tokio::sync::Mutex::new(HashMap::new()));
    let limits = Limits { run_cap_usd: Some(1.0), ..Limits::default() };
    let run = execute_costed("r", (&graph, Value::Null, limits, "d"), &tx, &states);
    let (ended, spent) = crate::drone::executor::blocks::agent::FAKE_CLI.scope(line, run).await;
    let states = states.lock().await.clone();
    (ended, spent, states)
}

fn two_dollars() -> String {
    assert!(RESULT_LINE.contains(COST), "the fixture names its cost");
    RESULT_LINE.replace(COST, "\"total_cost_usd\":2.0,")
}

fn why(ended: Result<Value, RunEnd>) -> String {
    match ended {
        Err(RunEnd::Failed(why)) => why,
        Ok(value) => panic!("the run finished: {value}"),
        Err(RunEnd::Cancelled(why)) => panic!("cancelled: {why}"),
    }
}

fn cost_of(states: &HashMap<String, BlockState>) -> Option<Value> {
    states["ask"].output.as_ref().and_then(|o| o.get("cost_usd")).cloned()
}

#[tokio::test]
async fn a_run_limit_stops_a_drone_after_a_step_that_cost_more() {
    let (ended, spent, states) = one_agent_run(json!({ "kind": "agent", "task": "hi" }), two_dollars()).await;
    assert!(why(ended).contains("the run spent $2.00, its cap of $1.00"));
    assert_eq!(spent, 2.0);
    assert_eq!(cost_of(&states), Some(json!(2.0)));
    assert!(!states.contains_key("done"), "the next block does not run");
}

#[tokio::test]
async fn a_step_that_does_not_say_what_it_cost_is_not_a_step_that_cost_nothing() {
    let (ended, spent, states) = one_agent_run(json!({ "kind": "agent", "task": "hi" }), RESULT_LINE.replace(COST, "")).await;
    assert!(ended.is_ok(), "the time and iteration limits are what stop such a run");
    assert_eq!(spent, 0.0);
    assert_eq!(cost_of(&states), Some(Value::Null));
    assert!(!crate::backend::jobs::drone_cost(&states).cost_known);
}

#[tokio::test]
async fn a_step_that_ran_and_then_failed_still_counts_what_it_cost() {
    // The reply does not fit the schema.
    let agent = json!({ "kind": "agent", "task": "hi", "output_schema": { "verdict": "string" } });
    let (ended, spent, states) = one_agent_run(agent, two_dollars()).await;
    assert!(why(ended).contains("did not fit `output_schema`"));
    assert_eq!((spent, cost_of(&states)), (2.0, Some(json!(2.0))));

    // The CLI reports an error, as it does at its turn limit.
    let line = two_dollars().replace("\"is_error\":false", "\"is_error\":true");
    let (ended, spent, states) = one_agent_run(json!({ "kind": "agent", "task": "hi" }), line).await;
    assert!(why(ended).contains("agent run failed"));
    assert_eq!((spent, cost_of(&states)), (2.0, Some(json!(2.0))));
    assert!(crate::backend::jobs::drone_cost(&states).cost_known);
}

#[tokio::test]
async fn every_pass_of_a_looped_step_is_in_the_runs_cost() {
    // `ask` runs twice: the guard sends the run round once.
    let graph = DroneGraph {
        nodes: vec![
            vars("start", "n", "x"),
            node("ask", json!({ "kind": "agent", "task": "hi" })),
            vars("step", "n", "{{var.n}}x"),
            node("guard", json!({ "kind": "condition", "expr": "{{var.n}} == xxx" })),
            response("done", "over"),
        ],
        edges: vec![
            edge("e1", "start", "ask", None),
            edge("e2", "ask", "step", None),
            edge("e3", "step", "guard", None),
            edge("e4", "guard", "done", Some("true")),
            edge("e5", "guard", "ask", Some("false")),
        ],
    };
    let (tx, _rx) = mpsc::unbounded_channel();
    let states: States = Arc::new(tokio::sync::Mutex::new(HashMap::new()));
    let run = execute_costed("r", (&graph, Value::Null, Limits::default(), "d"), &tx, &states);
    let (ended, spent) = crate::drone::executor::blocks::agent::FAKE_CLI.scope(two_dollars(), run).await;
    assert!(ended.is_ok());
    let states = states.lock().await.clone();
    assert_eq!((spent, crate::backend::jobs::drone_cost(&states).cost_usd), (4.0, 4.0));
}

#[tokio::test]
async fn a_step_stopped_by_its_time_limit_leaves_the_runs_cost_unknown() {
    // The first step says what it cost; the second one's CLI never answers.
    let graph = DroneGraph {
        nodes: vec![
            node("ask", json!({ "kind": "agent", "task": "hi" })),
            node("slow", json!({ "kind": "agent", "task": "never answers", "timeout_seconds": 1 })),
        ],
        edges: vec![edge("e1", "ask", "slow", None)],
    };
    let (tx, _rx) = mpsc::unbounded_channel();
    let states: States = Arc::new(tokio::sync::Mutex::new(HashMap::new()));
    let run = execute_costed("r", (&graph, Value::Null, Limits::default(), "d"), &tx, &states);
    let (ended, spent) = crate::drone::executor::blocks::agent::FAKE_CLI.scope(two_dollars(), run).await;
    assert!(why(ended).contains("timed out"));
    let cost = crate::backend::jobs::drone_cost(&*states.lock().await);
    assert_eq!((spent, cost.cost_usd, cost.cost_known), (2.0, 2.0, false));
}

#[tokio::test]
async fn a_step_with_a_try_that_did_not_say_its_cost_leaves_the_runs_cost_unknown() {
    // The first try is turned away by a rate limit and says no cost; the second answers and says $2.
    let agent = json!({ "kind": "agent", "task": "hi", "retry": { "max": 1, "backoff_seconds": 1 } });
    let graph = DroneGraph { nodes: vec![node("ask", agent)], edges: vec![] };
    let (tx, _rx) = mpsc::unbounded_channel();
    let states: States = Arc::new(tokio::sync::Mutex::new(HashMap::new()));
    let run = execute_costed("r", (&graph, Value::Null, Limits::default(), "d"), &tx, &states);
    let errors = std::cell::RefCell::new(vec!["agent block: rate limit".to_string()]);
    let answering = crate::drone::executor::blocks::agent::FAKE_CLI.scope(two_dollars(), run);
    let (ended, spent) = crate::drone::executor::blocks::agent::FAKE_ERRORS.scope(errors, answering).await;
    assert!(ended.is_ok());
    let states = states.lock().await;
    let cost = crate::backend::jobs::drone_cost(&states);
    assert_eq!((spent, cost.cost_usd, cost.cost_known), (2.0, 2.0, false));
    assert_eq!(cost_of(&states), Some(Value::Null), "a later step does not read part of the cost as all of it");
}

#[tokio::test]
async fn a_looped_steps_unsaid_pass_stays_unsaid_when_a_later_pass_says_its_cost() {
    // `ask` runs twice, and only the second pass says what it cost.
    let graph = DroneGraph {
        nodes: vec![
            vars("mark", "mark", "(unsaid)"),
            vars("start", "n", "x"),
            node("ask", json!({ "kind": "agent", "task": "hi {{var.mark}}" })),
            vars("said", "mark", "said"),
            vars("step", "n", "{{var.n}}x"),
            node("guard", json!({ "kind": "condition", "expr": "{{var.n}} == xxx" })),
            response("done", "over"),
        ],
        edges: vec![
            edge("e0", "mark", "start", None),
            edge("e1", "start", "ask", None),
            edge("e2", "ask", "said", None),
            edge("e3", "said", "step", None),
            edge("e4", "step", "guard", None),
            edge("e5", "guard", "done", Some("true")),
            edge("e6", "guard", "ask", Some("false")),
        ],
    };
    let (tx, _rx) = mpsc::unbounded_channel();
    let states: States = Arc::new(tokio::sync::Mutex::new(HashMap::new()));
    let run = execute_costed("r", (&graph, Value::Null, Limits::default(), "d"), &tx, &states);
    let (ended, spent) = crate::drone::executor::blocks::agent::FAKE_CLI.scope(two_dollars(), run).await;
    assert!(ended.is_ok());
    let cost = crate::backend::jobs::drone_cost(&*states.lock().await);
    assert_eq!((spent, cost.cost_usd, cost.cost_known), (2.0, 2.0, false));
}

#[tokio::test]
async fn a_for_each_cut_off_while_its_body_runs_leaves_the_runs_cost_unknown() {
    // The first item's agent says $2; the second's never answers. The for-each runs out of time, then is stopped.
    for timeout in [true, false] {
        let mut data = json!({ "kind": "foreach", "items": "{{trigger.list}}", "body": "work" });
        if timeout {
            data["timeout_seconds"] = json!(1);
        }
        let graph = DroneGraph {
            nodes: vec![vars("start", "x", "y"), node("each", data), node("work", json!({ "kind": "agent", "task": "{{item}}" }))],
            edges: vec![edge("e1", "start", "each", None)],
        };
        let (tx, _rx) = mpsc::unbounded_channel();
        let states: States = Arc::new(tokio::sync::Mutex::new(HashMap::new()));
        let cancel = Cancel::default();
        let limits = Limits { cancel: cancel.clone(), ..Limits::default() };
        let trigger = json!({ "list": ["hi", "never answers"] });
        let run = execute_costed("r", (&graph, trigger, limits, "d"), &tx, &states);
        let stop = async {
            if !timeout {
                tokio::time::sleep(Duration::from_millis(500)).await;
                cancel.cancel("stopped by the test");
            }
        };
        let ((ended, spent), ()) = tokio::join!(crate::drone::executor::blocks::agent::FAKE_CLI.scope(two_dollars(), run), stop);
        assert!(ended.is_err(), "timeout={timeout}");
        let cost = crate::backend::jobs::drone_cost(&*states.lock().await);
        assert_eq!((spent, cost.cost_usd, cost.cost_known), (2.0, 2.0, false), "timeout={timeout}");
    }
}
