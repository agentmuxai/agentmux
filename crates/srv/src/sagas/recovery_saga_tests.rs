// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Characterisation of `recover_saga`: what each kind of unresolved saga ends as.

use std::sync::Arc;

use super::*;
use crate::sagas::log::{SagaLog, SagaSnapshot};

fn state_over(log: &Arc<SagaLog>) -> AppState {
    let mut state = crate::server::tests::test_state();
    state.saga_log = Arc::clone(log);
    state
}

fn new_log() -> (tempfile::NamedTempFile, Arc<SagaLog>) {
    let file = tempfile::NamedTempFile::new().unwrap();
    let log = Arc::new(SagaLog::open(file.path()).unwrap());
    (file, log)
}

/// A forward step that ran and succeeded, with the events it emitted.
fn succeeded(log: &SagaLog, saga: u64, index: u32, cmd: &Command, events: &[Event]) {
    log.start_step(saga, index, "forward", cmd).unwrap();
    log.finish_step(saga, index, events).unwrap();
}

/// A workspace created through the real reducer, so its inverse has something to delete.
async fn created_workspace(state: &AppState, name: &str) -> (Command, Vec<Event>) {
    let cmd = Command::CreateWorkspace { name: name.into() };
    let events = crate::server::service::dispatch_to_reducer(state, cmd.clone()).await;
    assert!(events.iter().any(|e| matches!(e, Event::WorkspaceCreated { .. })), "{events:?}");
    (cmd, events)
}

fn delete_tab() -> Command {
    Command::DeleteTab { workspace_id: "ws".into(), tab_id: "tab".into(), force: false }
}

fn snapshot(state: &AppState, saga: u64) -> SagaSnapshot {
    state.saga_log.snapshot_recent(50).unwrap().into_iter().find(|s| s.saga_id == saga).expect("saga in the log")
}

fn reason(s: &SagaSnapshot) -> String {
    s.failure_reason.clone().unwrap_or_default()
}

#[tokio::test]
async fn a_pending_step_sends_the_saga_to_failed_compensation_and_adds_nothing() {
    let (_f, log) = new_log();
    log.start_saga(10, "pending", &serde_json::json!({})).unwrap();
    log.start_step(10, 0, "CreateBlock", &Command::CreateBlock { tab_id: "t".into(), meta: serde_json::Value::Null }).unwrap();
    let state = state_over(&log);

    assert_eq!(compensate_unresolved(&state).await.unwrap(), 1);

    let s = snapshot(&state, 10);
    assert_eq!(s.state, "failed_compensation");
    assert!(reason(&s).contains("1 pending step(s)") && reason(&s).contains("operator review needed"), "{}", reason(&s));
    assert_eq!(s.step_count, 0, "nothing succeeded");
    assert_eq!(log.next_step_index(10).unwrap(), 1, "no recovery row is written");
    assert_eq!(compensate_unresolved(&state).await.unwrap(), 0, "it is not unresolved again");
}

#[tokio::test]
async fn a_step_with_no_inverse_fails_the_saga_and_leaves_a_recovery_row() {
    let (_f, log) = new_log();
    log.start_saga(11, "no_inverse", &serde_json::json!({})).unwrap();
    succeeded(&log, 11, 0, &delete_tab(), &[]);
    let state = state_over(&log);

    assert_eq!(compensate_unresolved(&state).await.unwrap(), 1);

    let s = snapshot(&state, 11);
    assert_eq!(s.state, "failed_compensation");
    assert!(reason(&s).contains("step 0 (forward): no inverse derivable"), "{}", reason(&s));
    assert_eq!(s.step_count, 1, "the recovery row is a failed one, which the count leaves out");
    assert_eq!(log.next_step_index(11).unwrap(), 2);
}

#[tokio::test]
async fn an_inverse_for_something_already_gone_still_compensates() {
    let (_f, log) = new_log();
    log.start_saga(12, "gone", &serde_json::json!({})).unwrap();
    let cmd = Command::CreateTab { workspace_id: "ws-missing".into(), name: "tab".into() };
    let events = [Event::TabCreated {
        workspace_id: "ws-missing".into(),
        tab_id: "tab-gone".into(),
        name: "tab".into(),
        version: 1,
    }];
    succeeded(&log, 12, 0, &cmd, &events);
    let state = state_over(&log);

    assert_eq!(compensate_unresolved(&state).await.unwrap(), 1);

    let s = snapshot(&state, 12);
    assert_eq!(s.state, "compensated", "the reducer does not reject the delete of a missing tab");
    assert_eq!(s.step_count, 2);
}

#[tokio::test]
async fn an_inverse_the_reducer_rejects_is_recorded_and_fails_the_saga() {
    let (_f, log) = new_log();
    log.start_saga(18, "rejected", &serde_json::json!({})).unwrap();
    // The tab was moved, then the whole layout was lost: undoing the move names a tab nobody has.
    let cmd = Command::MoveTab {
        tab_id: "tab-x".into(),
        src_workspace_id: "ws-a".into(),
        dst_workspace_id: "ws-b".into(),
        dst_index: 0,
        allow_empty_source: false,
    };
    succeeded(&log, 18, 0, &cmd, &[]);
    let state = state_over(&log);

    assert_eq!(compensate_unresolved(&state).await.unwrap(), 1);

    let s = snapshot(&state, 18);
    assert_eq!(s.state, "failed_compensation");
    assert!(reason(&s).starts_with("step 0: "), "{}", reason(&s));
    assert_eq!(log.next_step_index(18).unwrap(), 2, "the failed inverse is recorded");
}

#[tokio::test]
async fn a_working_inverse_is_recorded_and_the_saga_is_compensated_once() {
    let (_f, log) = new_log();
    let state = state_over(&log);
    log.start_saga(13, "works", &serde_json::json!({})).unwrap();
    let (cmd, events) = created_workspace(&state, "w").await;
    succeeded(&log, 13, 0, &cmd, &events);

    assert_eq!(compensate_unresolved(&state).await.unwrap(), 1);

    let s = snapshot(&state, 13);
    assert_eq!(s.state, "compensated");
    assert!(reason(&s).contains("resumed on srv restart (was running at startup)"), "{}", reason(&s));
    assert_eq!(s.step_count, 2);
    assert_eq!(compensate_unresolved(&state).await.unwrap(), 0);
}

#[tokio::test]
async fn recovery_rows_start_above_the_original_steps() {
    let (_f, log) = new_log();
    let state = state_over(&log);
    log.start_saga(14, "two", &serde_json::json!({})).unwrap();
    let (cmd_a, events_a) = created_workspace(&state, "a").await;
    succeeded(&log, 14, 0, &cmd_a, &events_a);
    let (cmd_b, events_b) = created_workspace(&state, "b").await;
    succeeded(&log, 14, 1, &cmd_b, &events_b);

    assert_eq!(compensate_unresolved(&state).await.unwrap(), 1);

    assert_eq!(snapshot(&state, 14).state, "compensated");
    assert_eq!(log.next_step_index(14).unwrap(), 4, "rows 0 and 1 forward, 2 and 3 recovery");
}

#[tokio::test]
async fn one_step_that_cannot_be_undone_does_not_stop_the_others() {
    let (_f, log) = new_log();
    let state = state_over(&log);
    log.start_saga(15, "mixed", &serde_json::json!({})).unwrap();
    let (cmd, events) = created_workspace(&state, "w").await;
    succeeded(&log, 15, 0, &cmd, &events);
    succeeded(&log, 15, 1, &delete_tab(), &[]);

    assert_eq!(compensate_unresolved(&state).await.unwrap(), 1);

    let s = snapshot(&state, 15);
    assert_eq!(s.state, "failed_compensation");
    assert!(reason(&s).contains("step 1 (forward): no inverse derivable"), "{}", reason(&s));
    assert_eq!(s.step_count, 3, "both forward steps and the earlier step's inverse");
    assert_eq!(log.next_step_index(15).unwrap(), 4, "the later step's failed row, then the earlier step's inverse");
}

#[tokio::test]
async fn a_saga_left_compensating_by_an_earlier_recovery_is_picked_up_again() {
    let (_f, log) = new_log();
    log.start_saga(16, "again", &serde_json::json!({})).unwrap();
    log.mark_compensating(16).unwrap();
    let state = state_over(&log);

    assert_eq!(compensate_unresolved(&state).await.unwrap(), 1);

    let s = snapshot(&state, 16);
    assert_eq!(s.state, "compensated");
    assert!(reason(&s).contains("saga state at restart: compensating"), "{}", reason(&s));
}

#[tokio::test]
async fn a_failed_saga_with_nothing_to_undo_is_compensated() {
    let (_f, log) = new_log();
    log.start_saga(17, "failed", &serde_json::json!({})).unwrap();
    log.terminate(17, crate::sagas::log::SagaOutcome::Failed { reason: "timeout".into() }).unwrap();
    let state = state_over(&log);

    assert_eq!(compensate_unresolved(&state).await.unwrap(), 1);

    let s = snapshot(&state, 17);
    assert_eq!(s.state, "compensated");
    assert!(reason(&s).contains("saga state at restart: failed"), "{}", reason(&s));
}
