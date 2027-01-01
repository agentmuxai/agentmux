// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::backend::turn_gate;
use crate::server::tests::test_state;

fn agent(state: &AppState, name: &str) -> (String, String) {
    let (uid, block) = (format!("{name}-uid"), format!("{name}-block"));
    state.reactive_handler.register_agent_full(name, &block, None, 0, None, Some(&uid), "test").unwrap();
    (uid, block)
}

fn caller(uid: &str) -> Caller {
    Caller::Agent { uid: uid.to_string() }
}

fn marked(block: &str) {
    turn_gate::mark(block, "the-origin", "network-claimed", "m-1", agentmux_common::time::now_ms_u64());
}

#[tokio::test]
async fn a_task_a_marked_agent_filed_marks_the_agent_that_claims_it_with_the_same_root() {
    let state = test_state();
    let (filer, filer_block) = agent(&state, "tasks-gate-filer");
    let (claimer_uid, claimer_block) = agent(&state, "tasks-gate-claimer");
    marked(&filer_block);
    TaskFiler::of_caller(&state, Some(&caller(&filer))).remember("task-gate-1");
    claimed(&state, Some(&caller(&claimer_uid)), "task-gate-1");
    let mark = turn_gate::mark_of(&claimer_block).expect("the claimer waits for the person too");
    assert_eq!(mark.roots, [filer_block.clone()]);
    // One answer at the root lifts both.
    assert!(turn_gate::clear(&filer_block));
    assert!(turn_gate::mark_of(&claimer_block).is_none());
}

#[tokio::test]
async fn a_task_an_agent_that_is_not_marked_filed_carries_nothing_and_neither_does_one_whose_root_was_answered() {
    let state = test_state();
    let (plain, _) = agent(&state, "tasks-gate-plain");
    let (marked_uid, marked_block) = agent(&state, "tasks-gate-late");
    let (claimer_uid, claimer_block) = agent(&state, "tasks-gate-other");
    TaskFiler::of_caller(&state, Some(&caller(&plain))).remember("task-gate-2");
    claimed(&state, Some(&caller(&claimer_uid)), "task-gate-2");
    assert!(turn_gate::mark_of(&claimer_block).is_none(), "filed by an agent that is not marked");
    marked(&marked_block);
    TaskFiler::of_caller(&state, Some(&caller(&marked_uid))).remember("task-gate-3");
    turn_gate::clear(&marked_block);
    claimed(&state, Some(&caller(&claimer_uid)), "task-gate-3");
    assert!(turn_gate::mark_of(&claimer_block).is_none(), "the person had answered the root by then");
}

#[tokio::test]
async fn a_task_started_by_the_person_carries_nothing_and_one_started_by_a_marked_agent_marks_the_assignee() {
    let state = test_state();
    let (starter, starter_block) = agent(&state, "tasks-gate-starter");
    let (_, assignee_block) = agent(&state, "tasks-gate-assignee");
    marked(&starter_block);
    TaskFiler::of_caller(&state, Some(&caller(&starter))).remember("task-gate-4");
    started(&state, "task-gate-4", &Who { is_operator: true, uid: "", name: "operator" }, &assignee_block);
    assert!(turn_gate::mark_of(&assignee_block).is_none(), "the person starting it in the Kanban is the person speaking");
    // A marked agent starting a task of its own making, named by its token or by its name.
    started(&state, "task-gate-5", &Who { is_operator: false, uid: &starter, name: "tasks-gate-starter" }, &assignee_block);
    assert_eq!(turn_gate::mark_of(&assignee_block).expect("marked").roots, [starter_block.clone()]);
    turn_gate::clear(&assignee_block);
    started(&state, "task-gate-6", &Who { is_operator: false, uid: "", name: "tasks-gate-starter" }, &assignee_block);
    assert_eq!(turn_gate::mark_of(&assignee_block).expect("by its name").roots, [starter_block.clone()]);
}

#[tokio::test]
async fn a_filing_answer_names_the_tasks_to_remember_a_spec_and_its_build() {
    let state = test_state();
    let (filer, filer_block) = agent(&state, "tasks-gate-pair");
    let (claimer_uid, claimer_block) = agent(&state, "tasks-gate-pair-claimer");
    marked(&filer_block);
    TaskFiler::of_caller(&state, Some(&caller(&filer))).remember_filed(&serde_json::json!({ "id": "task-gate-spec", "build_id": "task-gate-build", "num": 3 }));
    claimed(&state, Some(&caller(&claimer_uid)), "task-gate-build");
    assert!(turn_gate::mark_of(&claimer_block).is_some());
}
