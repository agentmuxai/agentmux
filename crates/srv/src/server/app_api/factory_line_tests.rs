// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The line and the bottlenecks: `line` agrees with the stage counts, stays small, and `bottlenecks` orders by age and
// says why from the fixed set.

use serde_json::{json, Value};

use super::{bottlenecks, bottlenecks_json, boards, line, line_json, View};
use crate::backend::storage::work_board::{BoardTask, WorkCard};
use crate::backend::storage::work_board_stages as stages;
use crate::backend::storage::work_card_prs::WorkCardPr;
use crate::backend::storage::work_deps::AfterTask;
use crate::backend::storage::work_queue::WorkItem;
use crate::server::app_api::kanban::Actor;
use crate::server::app_api::kanban_counts::{aggregate, graph_json};
use crate::server::tests::test_state;

const NOW: i64 = 1_000_000_000;

fn task(num: i64, state: &str, holder: &str, age_s: i64) -> BoardTask {
    BoardTask {
        item: WorkItem {
            id: format!("t{num}"),
            title: format!("task {num}"),
            payload: "a payload that must never be shown".into(),
            kind: String::new(),
            target_agent: String::new(),
            target_group: String::new(),
            priority: 0,
            state: state.into(),
            claimed_by: holder.into(),
            target_agent_uid: String::new(),
            claimed_by_uid: String::new(),
            claim_expires: None,
            attempts: 0,
            max_attempts: 3,
            created_by: String::new(),
            created_by_uid: String::new(),
            created_at: 0,
            updated_at: NOW - age_s * 1000,
            not_before: None,
            result: "a result that must never be shown".into(),
        },
        card: WorkCard { num, ..Default::default() },
    }
}

fn pr(state: &str, checks: &str, waits_on: &str) -> WorkCardPr {
    WorkCardPr { state: state.into(), checks: checks.into(), waits_on: waits_on.into(), ..Default::default() }
}

fn view<'a>(set: &'a stages::StageSet, limits: &'a Value, tasks: &'a [BoardTask], holders: &'a [Option<&'static str>]) -> View<'a> {
    View { set, limits, tasks, holders, now: NOW }
}

/// A board with held tasks, a spec/build pair and claimed work in several stages.
fn fixture() -> Vec<BoardTask> {
    let mut specd = task(4, "open", "", 50);
    specd.card.after = vec![AfterTask { kind: "spec".into(), state: "done".into(), ..Default::default() }];
    let mut review = task(5, "claimed", "bo", 70);
    review.card.pr_url = "https://example.test/pr/1".into();
    vec![
        task(1, "open", "", 10),
        task(2, "held", "", 20),
        task(3, "claimed", "ann", 30),
        specd,
        review,
        task(6, "claimed", "ann", 40),
        task(7, "blocked", "", 80),
        task(8, "done", "", 5),
    ]
}

#[tokio::test]
async fn line_agrees_with_the_stage_counts_on_a_board_with_held_tasks_and_a_spec_build_pair() {
    let tasks = fixture();
    let holders: Vec<Option<&'static str>> = tasks.iter().map(|t| (t.item.state == "claimed").then_some("working")).collect();
    let set = stages::default_set();
    let out = line_json("main", None, &view(&set, &Value::Null, &tasks, &holders), &graph_json(), &[]);
    for (source, c) in aggregate(&tasks, &holders) {
        let stage = out["stages"].as_array().unwrap().iter().find(|s| s["id"] == source).unwrap();
        assert_eq!(stage["count"], c.count, "{source} count");
        assert_eq!(stage["held"], c.held, "{source} held");
    }
    let backlog = &out["stages"][0];
    assert_eq!((backlog["count"].clone(), backlog["held"].clone()), (json!(2), json!(1)), "an open and a held task");
    assert_eq!(out["stages"][2]["count"], 1, "the spec/build pair's build is spec'd");
    assert!(out["template"].is_null(), "a board with no record has no template");
}

#[tokio::test]
async fn a_stage_is_over_near_or_ok_by_its_limits_and_a_record_names_the_seat() {
    let tasks: Vec<BoardTask> = (1..=5).map(|n| task(n, "claimed", if n < 4 { "ann" } else { "bo" }, 100)).collect();
    let holders = vec![Some("working"); 5];
    let set = stages::default_set();
    let limits = json!([{ "id": "progress", "seat": "builder", "wip": 4, "age_limit_s": 1000 }]);
    let out = line_json("main", None, &view(&set, &limits, &tasks, &holders), &graph_json(), &[]);
    let progress = out["stages"].as_array().unwrap().iter().find(|s| s["id"] == "progress").unwrap();
    assert_eq!((progress["count"].clone(), progress["state"].clone(), progress["seat"].clone()), (json!(5), json!("over"), json!("builder")));
    assert_eq!(progress["holders"], json!([{ "agent": "ann", "count": 3 }, { "agent": "bo", "count": 2 }]));
    assert_eq!(out["over"], json!(["progress"]));
    // Four of four is near, and an old oldest task is over by age.
    let four = &tasks[..4];
    let near = line_json("main", None, &view(&set, &limits, four, &holders[..4]), &graph_json(), &[]);
    assert_eq!(near["stages"][3]["state"], "near");
    let aged = json!([{ "id": "progress", "wip": 9, "age_limit_s": 99 }]);
    let old = line_json("main", None, &view(&set, &aged, four, &holders[..4]), &graph_json(), &[]);
    assert_eq!(old["stages"][3]["state"], "over");
}

#[tokio::test]
async fn the_answer_stays_small_with_eight_stages_and_fifty_tasks_and_shows_no_task_text() {
    let names = ["ann", "bo", "cy", "di", "ed", "flo", "gus"];
    let tasks: Vec<BoardTask> = (1..=50).map(|n| task(n, "claimed", names[(n % 7) as usize], n * 60)).collect();
    let holders = vec![Some("working"); 50];
    let set = stages::default_set();
    let out = line_json("main", None, &view(&set, &Value::Null, &tasks, &holders), &graph_json(), &[]);
    let text = out.to_string();
    assert!(text.len() < 2800, "the line is {} bytes", text.len());
    assert_eq!(out["stages"].as_array().unwrap().len(), 8);
    assert!(!text.contains("must never be shown") && !text.contains("task 1"), "counts, ids and ages only");
    let holders = out["stages"][3]["holders"].as_array().unwrap();
    assert_eq!(holders.len(), 5, "five named, the rest summed");
    assert_eq!(out["stages"][3]["others"], 50 - holders.iter().map(|h| h["count"].as_i64().unwrap()).sum::<i64>());
}

#[tokio::test]
async fn the_checks_gate_counts_what_waits_and_what_fails() {
    let mut waiting = task(1, "claimed", "ann", 10);
    waiting.card.prs = vec![pr("open", "pending", "ci")];
    let mut failing = task(2, "claimed", "bo", 10);
    failing.card.prs = vec![pr("open", "failing", "author")];
    let tasks = vec![waiting, failing];
    let holders = vec![Some("working"); 2];
    let set = stages::default_set();
    let out = line_json("main", None, &view(&set, &Value::Null, &tasks, &holders), &graph_json(), &[]);
    let checks = out["gates"].as_array().unwrap().iter().find(|g| g["id"] == "checks").unwrap();
    assert_eq!((checks["waiting"].clone(), checks["failing"].clone()), (json!(1), json!(1)));
    assert_eq!(out["failing_gates"], json!(["checks"]));
}

#[tokio::test]
async fn bottlenecks_order_by_age_and_say_why_from_the_fixed_set() {
    let held = task(1, "held", "", 900);
    let mut lapsed = task(2, "claimed", "ann", 800);
    lapsed.item.claim_expires = Some(NOW - 5 * 60_000);
    let mut gate = task(3, "claimed", "bo", 700);
    gate.card.prs = vec![pr("open", "pending", "ci")];
    let mut specd = task(4, "open", "", 600);
    specd.card.after = vec![AfterTask { kind: "spec".into(), state: "done".into(), ..Default::default() }];
    let blocked = task(5, "blocked", "", 500);
    let mut waiting_on = task(6, "claimed", "dee", 450);
    waiting_on.card.after = vec![AfterTask { num: 9, state: "claimed".into(), ..Default::default() }];
    let plain = task(7, "claimed", "cy", 400);
    let backlog = task(8, "open", "", 9999);
    let done = task(9, "done", "", 9999);
    let tasks = vec![backlog, plain, held, lapsed, gate, specd, blocked, waiting_on, done];
    let holders: Vec<Option<&'static str>> = tasks.iter().map(|t| (t.item.state == "claimed").then_some("working")).collect();
    let set = stages::default_set();
    let out = bottlenecks_json(&view(&set, &Value::Null, &tasks, &holders), 10);
    let stuck = out["stuck"].as_array().unwrap();
    let why: Vec<(String, String)> = stuck.iter().map(|s| (s["task"].as_str().unwrap().to_string(), s["why"].as_str().unwrap().to_string())).collect();
    // The not-started backlog task and the done one are not on the line; the rest are oldest first.
    assert_eq!(
        why,
        vec![
            ("#2".to_string(), "claimed, no heartbeat for 5 min".to_string()),
            ("#3".to_string(), "waiting on gate checks (waiting)".to_string()),
            ("#4".to_string(), "no holder (unassigned)".to_string()),
            ("#5".to_string(), "waiting on an answer from a person".to_string()),
            ("#6".to_string(), "blocked by task #9".to_string()),
            ("#7".to_string(), "in progress".to_string()),
        ],
        "oldest first, from the fixed set: {why:?}"
    );
    assert_eq!(stuck[0]["holder"], "ann");
    assert_eq!(stuck[0]["stage"], "progress");
    let two = bottlenecks_json(&view(&set, &Value::Null, &tasks, &holders), 2);
    assert_eq!(two["stuck"].as_array().unwrap().len(), 2, "the limit cuts the list");
}

#[tokio::test]
async fn the_line_of_a_real_board_is_read_for_its_slug_and_a_hidden_board_is_refused_to_an_agent() {
    let state = test_state();
    let out = line(&state, &Actor::operator(), "").unwrap();
    assert_eq!(out["stages"].as_array().unwrap().len(), 8);
    assert!(out["gates"].as_array().unwrap().len() >= 4, "the built-in flow's gates");
    let made = crate::server::app_api::factory_setup::create(
        &state,
        &Actor::agent("tess"),
        crate::server::app_api::factory_setup::CreateRequest { template: Some("software".into()), name: Some("Mine".into()), agents: Some(vec!["tess".into()]), ..Default::default() },
    )
    .unwrap();
    let slug = made["board"]["slug"].as_str().unwrap().to_string();
    let mine = line(&state, &Actor::agent("tess"), &slug).unwrap();
    assert_eq!((mine["template"].clone(), mine["board"].clone()), (json!("software@1"), json!(slug)));
    let stuck = bottlenecks(&state, &Actor::agent("tess"), &slug, Some(500)).unwrap();
    assert!(stuck["stuck"].as_array().unwrap().is_empty());
    let err = line(&state, &Actor::agent("other"), &slug).unwrap_err().text();
    assert!(err.contains("no board named"), "{err}");
}

#[tokio::test]
async fn a_gate_with_marks_counts_what_waits_and_fails_and_shows_no_mark_text() {
    let tasks = vec![task(1, "claimed", "ann", 10), task(2, "claimed", "bo", 10)];
    let holders = vec![Some("working"); 2];
    let set = stages::default_set();
    let marked = vec![json!({
        "id": "look-check", "count": 3, "tracked": true, "source": "marked", "waiting": 2, "failing": 1, "passed_recent": 0,
        "recent": [{ "task": "#1", "state": "failed", "by": "ann", "note": "a note that stays out of the line" }],
    })];
    let out = line_json("main", None, &view(&set, &Value::Null, &tasks, &holders), &graph_json(), &marked);
    let gate = out["gates"].as_array().unwrap().iter().find(|g| g["id"] == "look-check").unwrap();
    assert_eq!((gate["waiting"].clone(), gate["failing"].clone(), gate["tracked"].clone()), (json!(2), json!(1), json!(true)));
    assert_eq!(out["failing_gates"], json!(["look-check"]));
    assert!(!out.to_string().contains("a note that stays out"), "counts only, never a mark's text");
    // A gate with no marks keeps what the graph says of it.
    let rule_only = out["gates"].as_array().unwrap().iter().find(|g| g["id"] == "operator-word").unwrap();
    assert_eq!((rule_only["waiting"].clone(), rule_only["failing"].clone()), (json!(0), json!(0)));
}

#[tokio::test]
async fn a_later_open_pull_request_that_is_failing_is_not_hidden_by_an_earlier_one() {
    let mut two = task(1, "claimed", "ann", 100);
    two.card.prs = vec![pr("open", "passing", ""), pr("open", "failing", "author")];
    let mut reviewing = task(2, "claimed", "bo", 90);
    reviewing.card.prs = vec![pr("merged", "passing", ""), pr("open", "passing", "reviewer"), pr("open", "pending", "ci")];
    let tasks = vec![two, reviewing];
    let holders = vec![Some("working"); 2];
    let set = stages::default_set();
    let out = bottlenecks_json(&view(&set, &Value::Null, &tasks, &holders), 10);
    let why: Vec<&str> = out["stuck"].as_array().unwrap().iter().map(|s| s["why"].as_str().unwrap()).collect();
    assert_eq!(why, vec!["waiting on gate checks (failing)", "waiting on gate checks (waiting)"]);
}

#[tokio::test]
async fn a_failed_mark_in_the_store_counts_the_same_in_line_and_the_stage_counts() {
    use crate::backend::storage::work_factory_gates::NewMark;
    use crate::server::app_api::kanban_counts::{column_of, counted};

    let state = test_state();
    // A done task sits at the merged column, the stage the look-check gate waits after. Enqueue stores a
    // task open or held whatever its state says, so the task gets there through the real transitions:
    // claimed by tess, then completed by her, at the real clock (a stale updated_at would fall outside
    // the finished window the counts read).
    let now = agentmux_common::time::now_ms();
    state
        .work_store
        .work_queue_enqueue(&WorkItem {
            id: "marked-task".into(),
            title: "looked at".into(),
            payload: "do it".into(),
            kind: "build".into(),
            target_agent: "tess".into(),
            target_group: String::new(),
            priority: 0,
            state: String::new(),
            claimed_by: String::new(),
            target_agent_uid: String::new(),
            claimed_by_uid: String::new(),
            claim_expires: None,
            attempts: 0,
            max_attempts: 3,
            created_by: "tess".into(),
            created_by_uid: String::new(),
            created_at: now,
            updated_at: now,
            not_before: None,
            result: String::new(),
        })
        .unwrap();
    state.work_store.work_card_ensure("marked-task", 1).unwrap();
    let filter = crate::backend::storage::work_queue::ClaimFilter { kind: None, agent_id: "tess".into(), agent_uid: String::new(), groups: vec![] };
    let claimed = state.work_store.work_queue_claim(&filter, now, 60_000).unwrap().expect("the enqueued task is claimable");
    assert_eq!(claimed.id, "marked-task");
    state.work_store.work_queue_complete("marked-task", "tess", "", claimed.attempts, "looked at", now).unwrap().expect("the holder completes it");
    let task = state.work_store.work_board_get("marked-task").unwrap().unwrap();
    let board_id = task.card.board_id.clone();
    state
        .work_store
        .factory_gate_mark(
            &NewMark {
                board: board_id.clone(),
                gate: "look-check".into(),
                work_id: "marked-task".into(),
                state: "failed".into(),
                by: "tess".into(),
                note: "a note that stays out of the line".into(),
                evidence: String::new(),
                head_key: String::new(),
                quote_person: String::new(),
                quote_text: String::new(),
                quote_at: None,
                hash: String::new(),
                drone: String::new(),
            },
            now,
        )
        .unwrap();

    // The line reads the recorded failure: in its gates, in failing_gates, tracked, and without the mark's text.
    let out = line(&state, &Actor::operator(), "").unwrap();
    let gate = out["gates"].as_array().unwrap().iter().find(|g| g["id"] == "look-check").unwrap();
    assert_eq!((gate["waiting"].clone(), gate["failing"].clone(), gate["tracked"].clone()), (json!(0), json!(1), json!(true)));
    assert_eq!(out["failing_gates"], json!(["look-check"]));
    assert!(!out.to_string().contains("a note that stays out"), "counts only, never a mark's text");

    // The stage counts merge the same marked entries over their computed gates; the two answers cannot disagree.
    let board = state.work_store.work_board_resolve(Some(&board_id), now).unwrap();
    let c = counted(&state, Some(board.slug.as_str())).unwrap();
    let placed: Vec<(&BoardTask, &'static str)> = c.tasks.iter().zip(&c.holders).map(|(t, h)| (t, column_of(t, *h))).collect();
    let marks = state.work_store.factory_gate_marks(Some(&board_id), None).unwrap();
    let graph = crate::server::app_api::kanban_counts::graph_for_board(&board);
    let marked = crate::server::app_api::factory_gates::marked_gate_entries(&crate::server::app_api::factory_gates::rules_of(&graph), &marks, &placed, c.now);
    let entry = marked.iter().find(|m| m["id"] == "look-check").unwrap();
    assert_eq!((entry["waiting"].clone(), entry["failing"].clone()), (gate["waiting"].clone(), gate["failing"].clone()), "line and stage-counts count the mark alike");
}

#[tokio::test]
async fn boards_lists_what_the_caller_sees_and_which_boards_are_factories() {
    let state = test_state();
    let made = crate::server::app_api::factory_setup::create(
        &state,
        &Actor::agent("tess"),
        crate::server::app_api::factory_setup::CreateRequest { template: Some("research".into()), name: Some("Reports".into()), agents: Some(vec!["tess".into()]), staff: Some("none".into()), ..Default::default() },
    )
    .unwrap();
    let slug = made["board"]["slug"].as_str().unwrap().to_string();
    let mine = boards(&state, &Actor::agent("tess")).unwrap();
    let row = mine["boards"].as_array().unwrap().iter().find(|b| b["slug"] == slug.as_str()).unwrap();
    assert_eq!((row["factory"].clone(), row["template"].clone()), (json!(true), json!("research@1")));
    let main = mine["boards"].as_array().unwrap().iter().find(|b| b["default"] == true).unwrap();
    assert_eq!(main["factory"], false);
    let other = boards(&state, &Actor::agent("other")).unwrap();
    assert!(other["boards"].as_array().unwrap().iter().all(|b| b["slug"] != slug.as_str()), "a board it is not named on is left out");
    assert!(boards(&state, &Actor::operator()).unwrap()["boards"].as_array().unwrap().iter().any(|b| b["slug"] == slug.as_str()));
}
