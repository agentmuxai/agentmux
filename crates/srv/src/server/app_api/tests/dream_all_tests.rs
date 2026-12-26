// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::server::app_api::memory_write_impl;

const NOW: i64 = 1_800_000_000_000;

fn add_agent(state: &AppState, id: &str, dir: &std::path::Path) {
    let mut def = crate::backend::storage::AgentDefinition {
        working_directory: dir.to_string_lossy().to_string(),
        ..crate::backend::storage::agents::test_agent_def(id, id, "claude", "host", 0, "")
    };
    state.mstore.agent_def_insert(&mut def).unwrap();
    state
        .mstore
        .agent_content_set(&crate::backend::storage::AgentContent {
            agent_id: id.to_string(),
            content_type: "env".to_string(),
            content: format!("CLAUDE_CONFIG_DIR={}\n", dir.display()),
            updated_at: 0,
        })
        .unwrap();
}

/// A server with `with_notes` agents that have a note, and one (`bare`) that has none.
fn seeded(with_notes: &[&str]) -> (Vec<tempfile::TempDir>, AppState) {
    let state = crate::server::tests::test_state();
    let mut dirs = Vec::new();
    for id in with_notes {
        let dir = tempfile::tempdir().unwrap();
        add_agent(&state, id, dir.path());
        memory_write_impl(&state, *id, "MEMORY.md", "- Run cargo tests one at a time.", None).unwrap();
        dirs.push(dir);
    }
    let dir = tempfile::tempdir().unwrap();
    add_agent(&state, "bare", dir.path());
    dirs.push(dir);
    (dirs, state)
}

fn dreams_of(state: &AppState, agent: &str) -> Vec<Dream> {
    state.id_store.dream_list(Some(memory_kind::PERSONAL), Some(agent), None, 50).unwrap()
}

fn left(plan: &DreamAllPlan, reason: DreamLeftOutReason) -> u32 {
    plan.left_out.iter().find(|l| l.reason == reason).map_or(0, |l| l.count)
}

/// The queued pass of `agent` ends as held for `reason`.
fn hold_queued(state: &AppState, agent: &str, reason: &str) {
    let d = dreams_of(state, agent).into_iter().find(|d| d.state == dstate::QUEUED).unwrap();
    assert!(state.id_store.dream_move(&d.id, dstate::QUEUED, dstate::HELD, reason, "", NOW).unwrap());
}

#[tokio::test]
async fn all_agents_queues_only_agents_with_something_new_and_says_why_the_rest_are_left_out() {
    let (_dirs, state) = seeded(&["a1", "a2", "never"]);
    state.config_watcher.update_settings(serde_json::from_value(serde_json::json!({ "dreams:never": ["never"] })).unwrap());

    let before = plan(&state, NOW).unwrap();
    assert_eq!(before.will_dream, 2, "a1 and a2");
    assert_eq!((left(&before, DreamLeftOutReason::Empty), left(&before, DreamLeftOutReason::Never)), (1, 1));
    assert!(before.batch.is_none() && !before.assistant_takes);

    assert_eq!(queue_all(&state, "person", NOW).unwrap(), 2);
    assert!(dreams_of(&state, "a1").iter().all(|d| d.requested_by == format!("all:person@{NOW}") && d.trigger_kind == trigger::PERSON));
    assert!(dreams_of(&state, "never").is_empty() && dreams_of(&state, "bare").is_empty());
    assert_eq!(queue_all(&state, "person", NOW + 1).unwrap(), 0, "their passes are still open");

    let after = plan(&state, NOW).unwrap();
    assert_eq!((after.will_dream, left(&after, DreamLeftOutReason::Open)), (0, 2));
    let batch = after.batch.unwrap();
    assert_eq!((batch.total, batch.open, batch.queued, batch.stopped), (2, 2, 2, 0));
}

/// A paid model listed after a harness can still be called, so a cost is said; a group of harnesses alone has none.
#[tokio::test]
async fn a_group_with_a_harness_and_a_paid_proposer_says_what_it_can_cost() {
    let (_dirs, state) = seeded(&["a1"]);
    let model = crate::backend::model_gateway::catalog::route("openrouter").unwrap().default_model;
    let harness = serde_json::json!({ "id": "own", "kind": "harness", "harness": "claude", "model": "claude-sonnet-5-5" });
    let route = serde_json::json!({ "id": "paid", "kind": "route", "route": "openrouter", "model": model, "credential": { "kind": "vault" } });
    for (proposers, costs) in [(vec![harness.clone()], false), (vec![harness, route], true)] {
        let groups = serde_json::json!([{ "id": "all", "selector": { "include": [{ "all": true }] }, "proposers": proposers }]);
        state.config_watcher.update_settings(serde_json::from_value(serde_json::json!({ "dreams:groups": groups })).unwrap());
        let plan = plan(&state, NOW).unwrap();
        assert_eq!((plan.will_dream, plan.max_cost_usd.is_some(), plan.paid_proposals), (1, costs, costs), "{plan:?}");
    }
}

/// With no assistant connected, a pass only an assistant may propose can't run: it is said so, not blamed on the limits,
/// and its paid check promises no cost.
#[tokio::test]
async fn a_pass_with_no_assistant_to_take_it_is_counted_apart_from_the_limits() {
    let (_dirs, state) = seeded(&["a1"]);
    let model = crate::backend::model_gateway::catalog::route("openrouter").unwrap().default_model;
    let assistant = serde_json::json!({ "id": "asst", "kind": "assistant", "connection": "conn_gone", "model": "assistant" });
    let route = serde_json::json!({ "id": "paid", "kind": "route", "route": "openrouter", "model": model, "credential": { "kind": "vault" } });
    let groups = serde_json::json!([{ "id": "all", "selector": { "include": [{ "all": true }] }, "proposers": [assistant], "checkers": [route] }]);
    state.config_watcher.update_settings(serde_json::from_value(serde_json::json!({ "dreams:groups": groups })).unwrap());
    let plan = plan(&state, NOW).unwrap();
    assert_eq!((plan.will_dream, plan.no_assistant, plan.likely_reach, plan.max_cost_usd), (1, 1, None, None), "{plan:?}");
}

/// A pass a connected assistant is offered first costs nothing while its cap lasts, paid fallback or not; a paid check,
/// or no connection, leaves it to the money limits.
#[test]
fn a_pass_the_assistant_takes_first_is_free_of_the_money_limits() {
    let of = |paid_check: bool| {
        let proposer = Proposer::Assistant { then_paid: true };
        let asst = Some("c1".to_string());
        How { proposer, paid_proposer: true, needs_money: true, paid_check, assistant_first: asst, assistants: vec!["c1".to_string()] }
    };
    let up: HashSet<&str> = ["c1"].into();
    let hows = [of(false), of(false), of(false), of(true)];
    assert_eq!(free_passes(&hows, &up, None), 3);
    assert_eq!(free_passes(&hows, &up, Some(2)), 2);
    assert_eq!(free_passes(&hows, &HashSet::new(), None), 0);
}

/// A pass that can't run for want of an assistant does not change who takes the others.
#[test]
fn a_pass_with_no_assistant_does_not_change_who_takes_the_rest() {
    let of = |connection: &str, then_paid: bool| {
        let proposer = Proposer::Assistant { then_paid };
        let asst = Some(connection.to_string());
        How { proposer, paid_proposer: then_paid, needs_money: then_paid, paid_check: false, assistant_first: asst, assistants: vec![connection.to_string()] }
    };
    let up: HashSet<&str> = ["c1"].into();
    assert!(assistant_takes_all(&[of("c1", false), of("gone", false)], &up));
    assert!(!assistant_takes_all(&[of("c1", false), of("gone", true)], &up), "the second runs on its paid runner");
    assert!(!assistant_takes_all(&[of("gone", false)], &up));
    assert!(!assistant_takes_all(&[], &up));
}

/// A second start adds to what is running: the passes of the first stay counted and can still be stopped.
#[tokio::test]
async fn a_second_start_keeps_the_earlier_passes_in_progress_and_stop() {
    let (_dirs, state) = seeded(&["a1"]);
    assert_eq!(queue_all(&state, "person", NOW).unwrap(), 1);
    let dir = tempfile::tempdir().unwrap();
    add_agent(&state, "a2", dir.path());
    memory_write_impl(&state, "a2", "MEMORY.md", "- Push once.", None).unwrap();
    assert_eq!(queue_all(&state, "person", NOW + 1).unwrap(), 1);
    let batch = plan(&state, NOW + 1).unwrap().batch.unwrap();
    assert_eq!((batch.total, batch.open, batch.queued), (2, 2, 2));
    // One of the first start ends: it stays in the count, which only goes up.
    hold_queued(&state, "a1", "skipped: cap_reached");
    let batch = plan(&state, NOW + 2).unwrap().batch.unwrap();
    assert_eq!((batch.total, batch.open, batch.left_at_limit), (2, 1, 1));
    assert_eq!(stop_all(&state, NOW + 3).unwrap(), 1);
}

#[tokio::test]
async fn a_pass_still_waiting_after_a_day_is_still_counted_and_stopped() {
    let (_dirs, state) = seeded(&["a1"]);
    queue_all(&state, "person", NOW).unwrap();
    let later = NOW + 2 * dream_budget::WINDOW_MS;
    assert_eq!(plan(&state, later).unwrap().batch.map(|b| (b.total, b.queued)), Some((1, 1)));
    assert_eq!(stop_all(&state, later).unwrap(), 1);
    let batch = plan(&state, later).unwrap().batch.map(|b| (b.total, b.open, b.stopped));
    assert_eq!(batch, Some((1, 0, 1)), "a batch that just ended is shown, however long ago it began");
    let next_day = later + dream_budget::WINDOW_MS + 1;
    assert!(plan(&state, next_day).unwrap().batch.is_none(), "a batch that ended more than a day ago is history");
}

#[tokio::test]
async fn an_agent_starts_all_agents_only_under_its_own_name() {
    use tower::ServiceExt;
    let _counters = crate::server::tests::M4_ACTOR_COUNTERS.lock().await;
    let (_dirs, state) = seeded(&["a1"]);
    let token = crate::server::tests::token_for(&state, "caller");
    crate::server::tests::token_for(&state, "other");
    let post = |claimed: &str| {
        axum::http::Request::builder()
            .method("POST")
            .uri("/api/v1/agent/memory/dream-all")
            .header("X-AuthKey", "test-secret-key")
            .header("X-Agent-Token", &token)
            .header("Content-Type", "application/json")
            .body(axum::body::Body::from(serde_json::json!({ "agent_id": claimed }).to_string()))
            .unwrap()
    };
    for claimed in ["other", "person"] {
        let answer = crate::server::build_router(state.clone()).oneshot(post(claimed)).await.unwrap();
        assert_eq!(answer.status(), axum::http::StatusCode::FORBIDDEN, "{claimed}");
    }
    assert!(dreams_of(&state, "a1").is_empty(), "nothing was queued under a name not proven");
    let answer = crate::server::build_router(state.clone()).oneshot(post("caller")).await.unwrap();
    assert_eq!(answer.status(), axum::http::StatusCode::OK);
    assert!(dreams_of(&state, "a1").iter().all(|d| d.requested_by.starts_with("all:caller@")) && !dreams_of(&state, "a1").is_empty());
}

#[tokio::test]
async fn a_retired_agent_gets_no_pass() {
    let (_dirs, state) = seeded(&["a1", "gone"]);
    assert!(state.mstore.instance_set_hidden("gone", true).unwrap());
    assert_eq!(plan(&state, NOW).unwrap().will_dream, 1);
}

#[tokio::test]
async fn stop_holds_the_passes_that_have_not_started() {
    let (_dirs, state) = seeded(&["a1", "a2"]);
    queue_all(&state, "person", NOW).unwrap();
    assert_eq!(stop_all(&state, NOW).unwrap(), 2);
    let batch = plan(&state, NOW).unwrap().batch.unwrap();
    assert_eq!((batch.total, batch.open, batch.queued, batch.stopped, batch.left_at_limit), (2, 0, 0, 2, 0));
    assert_eq!(stop_all(&state, NOW).unwrap(), 0);
}

#[tokio::test]
async fn an_agent_whose_pass_was_left_at_a_limit_has_something_new_in_the_next_plan() {
    let (_dirs, state) = seeded(&["a1"]);
    queue_all(&state, "person", NOW).unwrap();
    hold_queued(&state, "a1", "skipped: cap_reached");
    let plan = plan(&state, NOW).unwrap();
    assert_eq!(plan.will_dream, 1, "a held pass read nothing, so the memory still has something new");
    let batch = plan.batch.unwrap();
    assert_eq!((batch.left_at_limit, batch.open, batch.stopped), (1, 0, 0));
}

#[test]
fn a_pass_stopped_while_it_waited_is_counted_as_stopped_not_as_at_a_limit() {
    assert!(was_stopped("stopped") && was_stopped("skipped: stopped"));
    assert!(!was_stopped("skipped: cap_reached"));
    assert!(held_at_limit("skipped: cap_reached") && held_at_limit(hold::DAILY_CAP));
    assert!(held_at_limit("skipped: Claude has had its 3 memory passes for the last 24 hours"));
    assert!(!held_at_limit("nothing to read") && !held_at_limit("skipped: stopped"));
}
