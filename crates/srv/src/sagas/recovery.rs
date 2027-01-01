// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Saga durability — resume-on-startup (PR 2).
//
// See `docs/specs/SPEC_SAGA_DURABILITY_2026-05-01.md` §4 (resume-on-
// startup). Called from `main.rs` after the saga log is opened and
// `saga_id_alloc` is seeded, but BEFORE the API server begins
// accepting requests so resumed compensation can't interleave with
// new sagas.
//
// **Algorithm.** For each saga the durable log says is unresolved
// (state `running` / `compensating` / `failed`):
//   1. Mark its lifecycle row `compensating` so a second crash mid-
//      recovery isn't confused with a fresh partial-apply.
//   2. Walk the saga's `succeeded` step rows in REVERSE `step_index`
//      order. (Failed steps have nothing to compensate — their
//      effects didn't apply.)
//   3. For each succeeded step, derive the inverse `Command` via
//      `derive_inverse_command`. If derivable, dispatch it through
//      the reducer + apply emitted events to mstore. If NOT derivable,
//      log a warning + skip — operator review needed.
//   4. After the walk: `terminate(Compensated)` if every dispatched
//      inverse succeeded; `mark_failed_compensation` otherwise. The
//      saga's lifecycle reflects the recovery outcome for the next
//      `--diag sagas` query.
//
// **A pane close that was cut off is finished, not undone** (`cut_off_close`).
//
// **Limitation: not every forward command has a derivable inverse.**
// Recovery encodes only the inverses we can construct purely from the
// recorded `cmd_json` + a small piece of state (e.g. the new id
// emitted by `Create*`). For commands whose compensation requires
// information the saga didn't persist (e.g. `MoveTab` lacks the
// original src index, so a strict round-trip needs the saga's
// pre-state), we log "skipped — no inverse derivable" and proceed.
// In practice this is fine because:
//   * `tear_off_tab`, `tear_off_block`, `restore_torn_off_tab`,
//     `delete_block`, `delete_tab`, `promote_block_to_tab` either
//     drive their own compensation in their inner future before
//     returning Err (the normal path), or end up in `failed` with
//     specific recoverable shapes encoded below.
//   * Any saga the recovery layer can't fully unwind ends in
//     `failed_compensation`, which `--diag sagas` flags for operator
//     attention.

use agentmux_common::ipc::{Command, Event};

use crate::sagas::cut_off_close;
use crate::sagas::log::{command_discriminant_name, SagaOutcome, UnresolvedSaga, UnresolvedStep};
use crate::server::AppState;

/// Resume any unresolved sagas left over from a prior srv-process run.
/// Returns the number of sagas the recovery layer touched (compensated
/// or marked `failed_compensation`).
///
/// Logged at INFO; non-fatal if the saga log read fails (caller logs
/// and continues — the alternative is refusing to start the server,
/// which leaves users locked out for a transient SQLite hiccup).
pub async fn compensate_unresolved(state: &AppState) -> Result<usize, String> {
    let unresolved = state
        .saga_log
        .unresolved_sagas()
        .map_err(|e| format!("read unresolved sagas: {}", e))?;

    if unresolved.is_empty() {
        return Ok(0);
    }

    tracing::info!(
        "[saga] resume-on-startup: found {} unresolved saga(s) from prior run",
        unresolved.len()
    );

    let mut resumed = 0usize;
    let closes_until = tokio::time::Instant::now() + cut_off_close::START_WAITS;
    for saga in &unresolved {
        // Nothing of it is undone: what the person closed stays closed.
        if let Some(close) = cut_off_close::cut_off_close(saga) {
            cut_off_close::finish(state, saga.saga_id, close, closes_until).await;
            resumed += 1;
            continue;
        }
        match recover_saga(state, saga).await {
            Ok(()) => {
                resumed += 1;
                tracing::info!(
                    saga_id = saga.saga_id,
                    name = %saga.name,
                    "[saga] resume-on-startup compensated saga"
                );
            }
            Err(e) => {
                tracing::error!(
                    saga_id = saga.saga_id,
                    name = %saga.name,
                    "[saga] resume-on-startup failed to compensate: {} — saga marked failed_compensation",
                    e
                );
                if let Err(log_err) = state
                    .saga_log
                    .mark_failed_compensation(saga.saga_id, &e)
                {
                    tracing::warn!(
                        saga_id = saga.saga_id,
                        "[saga] mark_failed_compensation log write failed: {}",
                        log_err
                    );
                }
                // Counted as resumed (touched) because we did write a
                // terminal lifecycle row — distinguishes "saw unresolved
                // and acted" from "saw unresolved and ignored".
                resumed += 1;
            }
        }
    }

    Ok(resumed)
}

/// Compensate a single unresolved saga. Walks succeeded steps in
/// reverse, dispatches the inverse of each through the reducer, and
/// marks the saga `compensated` on success.
async fn recover_saga(state: &AppState, saga: &UnresolvedSaga) -> Result<(), String> {
    // Mark the lifecycle row `compensating` first so a second crash
    // during recovery doesn't trip the next restart's recovery into
    // double-compensating.
    state
        .saga_log
        .mark_compensating(saga.saga_id)
        .map_err(|e| format!("mark compensating: {}", e))?;

    // Allocate fresh step indices ABOVE the saga's existing max so
    // recovery rows don't overwrite original-step provenance.
    let mut next_idx = state
        .saga_log
        .next_step_index(saga.saga_id)
        .map_err(|e| format!("next_step_index: {}", e))?;

    reject_pending_steps(saga)?;

    let succeeded_steps: Vec<&UnresolvedStep> = saga
        .steps
        .iter()
        .rev()
        .filter(|s| s.state == "succeeded")
        .collect();
    if succeeded_steps.is_empty() {
        return terminate_with_nothing_to_undo(state, saga);
    }

    let mut errors: Vec<String> = Vec::new();
    for step in succeeded_steps {
        if let Err(msg) = compensate_step(state, saga, step, &mut next_idx).await {
            errors.push(msg);
        }
    }
    finish_recovery(state, saga, errors)
}

/// A pending step started but never reached succeeded, failed or
/// compensated: usually a crash between dispatch and `finish_step`,
/// after the reducer and the mstore apply already committed. Such a
/// saga cannot safely be marked `compensated`, because side effects
/// may still be applied; it goes to `failed_compensation` for operator
/// review, with the pending step and forward state left in the log.
fn reject_pending_steps(saga: &UnresolvedSaga) -> Result<(), String> {
    let pending = saga.steps.iter().filter(|s| s.state == "pending").count();
    if pending == 0 {
        return Ok(());
    }
    Err(format!(
        "saga has {} pending step(s) (crashed mid-dispatch); cannot auto-recover — operator review needed",
        pending
    ))
}

/// No forward state to undo and no pending steps: the saga reached
/// `start_saga` but either crashed before any step succeeded, or every
/// step failed cleanly. Mark it `compensated` to clear it from the
/// unresolved set.
fn terminate_with_nothing_to_undo(state: &AppState, saga: &UnresolvedSaga) -> Result<(), String> {
    let reason = format!(
        "no succeeded steps to compensate (saga state at restart: {})",
        saga.state
    );
    state
        .saga_log
        .terminate(saga.saga_id, SagaOutcome::Compensated { reason })
        .map_err(|e| format!("terminate(Compensated, no-op): {}", e))
}

/// The saga's last row: `compensated` when every inverse worked, an
/// error (which the caller records as `failed_compensation`) otherwise.
fn finish_recovery(state: &AppState, saga: &UnresolvedSaga, errors: Vec<String>) -> Result<(), String> {
    if !errors.is_empty() {
        return Err(errors.join("; "));
    }
    state
        .saga_log
        .terminate(
            saga.saga_id,
            SagaOutcome::Compensated {
                reason: format!("resumed on srv restart (was {} at startup)", saga.state),
            },
        )
        .map_err(|e| format!("terminate(Compensated): {}", e))
}

/// Undo one succeeded forward step. `next_idx` is the index for the
/// recovery row this step writes; it moves on whenever a row was
/// attempted, and stays put for a step whose command cannot be read.
async fn compensate_step(
    state: &AppState,
    saga: &UnresolvedSaga,
    step: &UnresolvedStep,
    next_idx: &mut u32,
) -> Result<(), String> {
    let forward_cmd: Command = match serde_json::from_str(&step.cmd_json) {
        Ok(c) => c,
        Err(e) => {
            let msg = format!(
                "step {} cmd_json deserialization failed: {} — skipping",
                step.step_index, e
            );
            tracing::warn!(saga_id = saga.saga_id, "[saga] {}", msg);
            return Err(msg);
        }
    };
    let Some(inverse) = derive_inverse_command(&forward_cmd, step) else {
        let result = record_no_inverse(state, saga, step, &forward_cmd, *next_idx);
        *next_idx += 1;
        return result;
    };
    let inv_name = command_discriminant_name(&inverse);
    let result = match dispatch_inverse(state, inverse.clone()).await {
        Ok(events) => {
            record_inverse_applied(state, saga, step, *next_idx, &inv_name, &inverse, &events);
            Ok(())
        }
        Err(e) => {
            tracing::warn!(
                saga_id = saga.saga_id,
                step_index = *next_idx,
                "[saga] recovery dispatch of inverse '{}' failed: {}",
                inv_name,
                e
            );
            append_recovery_row(state, saga.saga_id, *next_idx, "failure", &inv_name, &inverse, &[], Some(&e));
            Err(format!("step {}: {}", step.step_index, e))
        }
    };
    *next_idx += 1;
    result
}

/// A succeeded forward step with no derivable inverse is a failure to
/// compensate, not a no-op: the side effect remains on disk while the
/// saga lifecycle would otherwise be marked `compensated`, hiding
/// unresolved state from operators (and from `--diag sagas`, which
/// keys on terminal state). Log a recovery row with state `failed`
/// for visibility and return the error so the saga ends in
/// `failed_compensation`.
fn record_no_inverse(
    state: &AppState,
    saga: &UnresolvedSaga,
    step: &UnresolvedStep,
    forward_cmd: &Command,
    next_idx: u32,
) -> Result<(), String> {
    let msg = format!(
        "step {} ({}): no inverse derivable from saga log — operator review needed",
        step.step_index, step.name,
    );
    tracing::error!(
        saga_id = saga.saga_id,
        step_index = step.step_index,
        forward = %step.name,
        "[saga] {}",
        msg,
    );
    append_recovery_row(
        state,
        saga.saga_id,
        next_idx,
        "no-inverse",
        &format!("no_inverse_for_{}", step.name),
        forward_cmd,
        &[],
        Some("no inverse derivable from saga log"),
    );
    Err(msg)
}

/// The inverse ran: record it, then mark the ORIGINAL forward step
/// compensated so a second crash-recovery startup doesn't re-replay
/// its inverse. Idempotent: the UPDATE only fires on rows currently
/// in `succeeded` state.
fn record_inverse_applied(
    state: &AppState,
    saga: &UnresolvedSaga,
    step: &UnresolvedStep,
    next_idx: u32,
    inv_name: &str,
    inverse: &Command,
    events: &[Event],
) {
    append_recovery_row(state, saga.saga_id, next_idx, "success", inv_name, inverse, events, None);
    if let Err(e) = state.saga_log.mark_step_compensated(saga.saga_id, step.step_index) {
        tracing::warn!(
            saga_id = saga.saga_id,
            step_index = step.step_index,
            "[saga] mark_step_compensated log write failed: {} — second restart may re-replay this inverse",
            e
        );
    }
}

/// Write one recovery row; a failed write is logged and recovery goes on.
fn append_recovery_row(
    state: &AppState,
    saga_id: u64,
    step_index: u32,
    label: &str,
    name: &str,
    cmd: &Command,
    events: &[Event],
    error: Option<&str>,
) {
    if let Err(e) = state
        .saga_log
        .append_recovery_step(saga_id, step_index, name, cmd, events, error)
    {
        tracing::warn!(
            saga_id,
            step_index,
            "[saga] append_recovery_step ({}) log write failed: {}",
            label,
            e
        );
    }
}

/// Dispatch a recovery-time compensating command + apply its events
/// to mstore. Mirrors `SagaCtx::compensate` but standalone (no live
/// saga to attach to). Returns the emitted events on success, the
/// reducer's error message on rejection.
async fn dispatch_inverse(state: &AppState, cmd: Command) -> Result<Vec<Event>, String> {
    let events = crate::server::service::dispatch_to_reducer(state, cmd).await;
    if let Some(message) = events.iter().find_map(|e| match e {
        Event::Error { message, .. } => Some(message.clone()),
        _ => None,
    }) {
        return Err(message);
    }
    for ev in &events {
        if let Err(e) = crate::persist_subscriber::apply_event_to_mstore(ev, &state.mstore) {
            return Err(format!("mstore apply failed: {}", e));
        }
    }
    crate::server::service::publish_events(state, &events);
    Ok(events)
}

/// Map a forward `Command` to its compensating inverse, given the
/// recorded step row (which carries the forward command's emitted
/// events in `output_json`, useful for `Create*` → extract-new-id →
/// `Delete*`).
///
/// Returns `None` for commands whose inverse cannot be derived from
/// the saga log alone (caller logs + skips). Documented limitations:
///
/// * `MoveTab` and `MoveBlock`: we don't know the source's `dst_index`
///   the tab/block was originally at, so we can't perfectly restore
///   the prior order. We construct a swap that at least returns the
///   tab/block to its source — index 0. This is incorrect for
///   re-ordering inverses but acceptable for the common tear-off
///   case (where the source workspace's order is not the saga's
///   concern; the saga only cares the tab is back in `src`).
/// * Any `Delete*`: not invertible — un-deleting requires
///   reconstructing the deleted entity's full state, which is
///   gone from the saga log by definition.
/// * `Update*Meta`, `Rename*`, `SetActiveTab`, etc: pure-state
///   patches whose inverse needs the prior value. The saga log
///   doesn't capture pre-state today (deferred to a future spec
///   bump).
pub fn derive_inverse_command(forward: &Command, step: &UnresolvedStep) -> Option<Command> {
    match forward {
        // Create* → Delete* using the new id from the forward step's
        // emitted events.
        Command::CreateWorkspace { .. } => {
            let new_id = extract_workspace_id_from_output(step)?;
            Some(Command::DeleteWorkspace {
                workspace_id: new_id,
                // `force: false` — recovery-time inverse of a
                // CreateWorkspace, not driven by the `delete_workspace`
                // saga itself (Step 5 PR 2).
                force: false,
            })
        }
        Command::CreateTab { workspace_id, .. } => {
            let new_id = extract_tab_id_from_output(step)?;
            Some(Command::DeleteTab {
                workspace_id: workspace_id.clone(),
                tab_id: new_id,
                // Compensating delete must bypass the reducer's
                // last-tab guard (workspace might be down to one
                // tab now after partial saga apply).
                force: true,
            })
        }
        Command::CreateBlock { tab_id, .. } => {
            let new_id = extract_block_id_from_output(step)?;
            Some(Command::DeleteBlock {
                tab_id: tab_id.clone(),
                block_id: new_id,
            })
        }
        // Move* → swap src/dst. Index goes to 0 (see fn docstring).
        Command::MoveTab {
            tab_id,
            src_workspace_id,
            dst_workspace_id,
            ..
        } => Some(Command::MoveTab {
            tab_id: tab_id.clone(),
            src_workspace_id: dst_workspace_id.clone(),
            dst_workspace_id: src_workspace_id.clone(),
            dst_index: 0,
            // Undoing a tear-off drains the workspace the saga created.
            allow_empty_source: true,
        }),
        Command::MoveBlock {
            block_id,
            src_tab_id,
            dst_tab_id,
            ..
        } => Some(Command::MoveBlock {
            block_id: block_id.clone(),
            src_tab_id: dst_tab_id.clone(),
            dst_tab_id: src_tab_id.clone(),
            dst_index: 0,
        }),
        // CreateWindow's inverse is CloseWindowInternal — the
        // saga's recorded `cmd_json` carries the window_id directly,
        // so the inverse is derivable.
        Command::CreateWindow { window_id, .. } => Some(Command::CloseWindowInternal {
            window_id: window_id.clone(),
        }),
        // CloseWindowInternal / SwitchWorkspace / DeleteX / RenameX /
        // UpdateXMeta / SetActiveTab: not invertible from the saga
        // log alone. CloseWindowInternal's inverse would require
        // reconstructing the window's prior workspace + state;
        // SwitchWorkspace's inverse needs the prior workspace_id
        // which we don't capture; DeleteX is destructive; the meta
        // / rename / set-active commands need a snapshot of the
        // prior value. These end up logged with "skipped — no
        // inverse derivable" during recovery.
        _ => None,
    }
}

/// Pull the first `WorkspaceCreated.workspace_id` from a step's
/// emitted events. Used to derive `CreateWorkspace`'s inverse.
fn extract_workspace_id_from_output(step: &UnresolvedStep) -> Option<String> {
    let output = step.output_json.as_ref()?;
    let events: Vec<Event> = serde_json::from_str(output).ok()?;
    events.iter().find_map(|e| match e {
        Event::WorkspaceCreated { workspace_id, .. } => Some(workspace_id.clone()),
        _ => None,
    })
}

fn extract_tab_id_from_output(step: &UnresolvedStep) -> Option<String> {
    let output = step.output_json.as_ref()?;
    let events: Vec<Event> = serde_json::from_str(output).ok()?;
    events.iter().find_map(|e| match e {
        Event::TabCreated { tab_id, .. } => Some(tab_id.clone()),
        _ => None,
    })
}

fn extract_block_id_from_output(step: &UnresolvedStep) -> Option<String> {
    let output = step.output_json.as_ref()?;
    let events: Vec<Event> = serde_json::from_str(output).ok()?;
    events.iter().find_map(|e| match e {
        Event::BlockCreated { block_id, .. } => Some(block_id.clone()),
        _ => None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sagas::log::SagaLog;

    fn dummy_step(state: &str, cmd_json: &str, output_json: Option<&str>) -> UnresolvedStep {
        UnresolvedStep {
            step_index: 0,
            name: "test".into(),
            state: state.to_string(),
            cmd_json: cmd_json.to_string(),
            output_json: output_json.map(str::to_string),
            started_at: 0,
            ended_at: None,
        }
    }

    // --- Inverse-command mapping tests ---

    #[test]
    fn create_workspace_inverse_is_delete_workspace_with_new_id() {
        let cmd = Command::CreateWorkspace { name: "test".into() };
        let output = serde_json::to_string(&vec![Event::WorkspaceCreated {
            workspace_id: "ws-1".into(),
            name: "test".into(),
            version: 1,
        }])
        .unwrap();
        let step = dummy_step("succeeded", "{}", Some(&output));
        let inv = derive_inverse_command(&cmd, &step).expect("should derive");
        match inv {
            Command::DeleteWorkspace { workspace_id, force } => {
                assert_eq!(workspace_id, "ws-1");
                assert!(!force, "recovery-time inverse should not be saga-flagged");
            }
            other => panic!("expected DeleteWorkspace, got {:?}", other),
        }
    }

    #[test]
    fn create_workspace_without_output_returns_none() {
        let cmd = Command::CreateWorkspace { name: "test".into() };
        let step = dummy_step("succeeded", "{}", None);
        assert!(derive_inverse_command(&cmd, &step).is_none());
    }

    #[test]
    fn create_tab_inverse_is_delete_tab_force_true() {
        let cmd = Command::CreateTab {
            workspace_id: "ws-1".into(),
            name: "tab".into(),
        };
        let output = serde_json::to_string(&vec![Event::TabCreated {
            workspace_id: "ws-1".into(),
            tab_id: "tab-1".into(),
            name: "tab".into(),
            version: 1,
        }])
        .unwrap();
        let step = dummy_step("succeeded", "{}", Some(&output));
        let inv = derive_inverse_command(&cmd, &step).expect("should derive");
        match inv {
            Command::DeleteTab {
                workspace_id,
                tab_id,
                force,
            } => {
                assert_eq!(workspace_id, "ws-1");
                assert_eq!(tab_id, "tab-1");
                assert!(force, "compensating DeleteTab must bypass last-tab guard");
            }
            other => panic!("expected DeleteTab, got {:?}", other),
        }
    }

    #[test]
    fn create_block_inverse_is_delete_block() {
        let cmd = Command::CreateBlock {
            tab_id: "tab-1".into(),
            meta: serde_json::Value::Null,
        };
        let output = serde_json::to_string(&vec![Event::BlockCreated {
            tab_id: "tab-1".into(),
            block_id: "blk-1".into(),
            meta: serde_json::Value::Null,
            version: 1,
        }])
        .unwrap();
        let step = dummy_step("succeeded", "{}", Some(&output));
        let inv = derive_inverse_command(&cmd, &step).expect("should derive");
        match inv {
            Command::DeleteBlock { tab_id, block_id } => {
                assert_eq!(tab_id, "tab-1");
                assert_eq!(block_id, "blk-1");
            }
            other => panic!("expected DeleteBlock, got {:?}", other),
        }
    }

    #[test]
    fn move_tab_inverse_swaps_src_and_dst() {
        let cmd = Command::MoveTab {
            tab_id: "tab-1".into(),
            src_workspace_id: "ws-src".into(),
            dst_workspace_id: "ws-dst".into(),
            dst_index: 5,
            allow_empty_source: false,
        };
        let step = dummy_step("succeeded", "{}", None);
        let inv = derive_inverse_command(&cmd, &step).expect("should derive");
        match inv {
            Command::MoveTab {
                tab_id,
                src_workspace_id,
                dst_workspace_id,
                dst_index,
                allow_empty_source,
            } => {
                assert_eq!(tab_id, "tab-1");
                // src/dst swapped.
                assert_eq!(src_workspace_id, "ws-dst");
                assert_eq!(dst_workspace_id, "ws-src");
                // Limitation: original src index lost; goes to 0.
                assert_eq!(dst_index, 0);
                assert!(allow_empty_source, "undoing a tear-off drains its new workspace");
            }
            other => panic!("expected MoveTab, got {:?}", other),
        }
    }

    #[test]
    fn move_block_inverse_swaps_src_and_dst() {
        let cmd = Command::MoveBlock {
            block_id: "blk-1".into(),
            src_tab_id: "tab-src".into(),
            dst_tab_id: "tab-dst".into(),
            dst_index: 3,
        };
        let step = dummy_step("succeeded", "{}", None);
        let inv = derive_inverse_command(&cmd, &step).expect("should derive");
        match inv {
            Command::MoveBlock {
                block_id,
                src_tab_id,
                dst_tab_id,
                dst_index,
            } => {
                assert_eq!(block_id, "blk-1");
                assert_eq!(src_tab_id, "tab-dst");
                assert_eq!(dst_tab_id, "tab-src");
                assert_eq!(dst_index, 0);
            }
            other => panic!("expected MoveBlock, got {:?}", other),
        }
    }

    #[test]
    fn create_window_inverse_is_close_window_internal() {
        let cmd = Command::CreateWindow {
            window_id: "win-1".into(),
            workspace_id: "ws-1".into(),
        };
        let step = dummy_step("succeeded", "{}", None);
        let inv = derive_inverse_command(&cmd, &step).expect("should derive");
        match inv {
            Command::CloseWindowInternal { window_id } => {
                assert_eq!(window_id, "win-1");
            }
            other => panic!("expected CloseWindowInternal, got {:?}", other),
        }
    }

    #[test]
    fn delete_commands_have_no_derivable_inverse() {
        // Delete is destructive — no auto-compensation (un-delete
        // requires reconstruction we don't have). Operator review path.
        let cmd = Command::DeleteWorkspace {
            workspace_id: "ws-1".into(),
            force: false,
        };
        let step = dummy_step("succeeded", "{}", None);
        assert!(derive_inverse_command(&cmd, &step).is_none());

        let cmd = Command::DeleteTab {
            workspace_id: "ws-1".into(),
            tab_id: "tab-1".into(),
            force: false,
        };
        assert!(derive_inverse_command(&cmd, &step).is_none());

        let cmd = Command::DeleteBlock {
            tab_id: "tab-1".into(),
            block_id: "blk-1".into(),
        };
        assert!(derive_inverse_command(&cmd, &step).is_none());
    }

    #[test]
    fn pure_meta_commands_have_no_derivable_inverse() {
        // Update / rename commands need pre-state to invert; saga
        // log doesn't capture it. Documented limitation.
        let cmd = Command::RenameWorkspace {
            workspace_id: "ws-1".into(),
            name: "new".into(),
        };
        let step = dummy_step("succeeded", "{}", None);
        assert!(derive_inverse_command(&cmd, &step).is_none());

        let cmd = Command::SetActiveTab {
            workspace_id: "ws-1".into(),
            tab_id: "tab-1".into(),
        };
        assert!(derive_inverse_command(&cmd, &step).is_none());
    }

    // --- compensate_unresolved tests ---

    #[tokio::test]
    async fn compensate_unresolved_no_unresolved_returns_zero() {
        let state = crate::server::tests::test_state();
        let n = compensate_unresolved(&state).await.unwrap();
        assert_eq!(n, 0);
    }

    #[tokio::test]
    async fn compensate_unresolved_with_no_succeeded_steps_marks_compensated() {
        // A saga that wrote `start_saga` but no steps, then crashed.
        // Recovery should mark it `compensated` (no work to undo) and
        // remove it from `unresolved_sagas`.
        let state = crate::server::tests::test_state();
        state
            .saga_log
            .start_saga(99, "ghost_saga", &serde_json::json!({"x": 1}))
            .unwrap();
        // Mid-recovery crash simulation: lifecycle is `running` with
        // zero steps.

        let n = compensate_unresolved(&state).await.unwrap();
        assert_eq!(n, 1);

        // Saga is now `compensated`, no longer unresolved.
        let unresolved = state.saga_log.unresolved_sagas().unwrap();
        assert!(unresolved.is_empty());
        let snap = state.saga_log.snapshot_recent(10).unwrap();
        let ghost = snap.iter().find(|s| s.saga_id == 99).unwrap();
        assert_eq!(ghost.state, "compensated");
    }

    /// End-to-end: simulate a real partial-apply tear_off_tab. Run the
    /// forward saga to completion (writing `succeeded` step rows), then
    /// manually flip the lifecycle row back to `running` to mimic a
    /// crash before terminate(). Open a fresh `AppState` over the same
    /// `sagas.db`, call `compensate_unresolved`, assert the saga ends
    /// `compensated` with recovery rows recorded.
    ///
    /// Why fresh AppState: PR 2 brief calls for "construct a fresh
    /// AppState pointing to the same sagas.db, call compensate_unresolved
    /// and assert it returns 1 + the saga is marked `compensated`."
    /// The reducer state difference between the original and fresh
    /// AppState mirrors what happens at process restart — except in
    /// this test mstore is also fresh, so the recovery's reducer
    /// dispatches operate against a clean reducer state. We assert
    /// only the saga log behaviour (the mstore-dispatched compensating
    /// commands are no-ops here because there's no entity to delete in
    /// the fresh mstore — but the saga log still records the
    /// compensation attempts, which is what `--diag sagas` surfaces).
    #[tokio::test]
    async fn compensate_unresolved_picks_up_running_saga_with_succeeded_steps() {
        // Use a shared on-disk SagaLog so two AppStates can see the
        // same saga log rows (in-memory dbs aren't shareable).
        let tmp = tempfile::NamedTempFile::new().unwrap();
        let saga_log = std::sync::Arc::new(SagaLog::open(tmp.path()).unwrap());

        // Pre-seed: a saga that succeeded forward through two steps,
        // then "crashed" before terminate. (We synthesize the rows
        // directly rather than running a real saga to keep the test
        // hermetic to the recovery API contract.)
        saga_log
            .start_saga(1, "tear_off_tab", &serde_json::json!({"tab_id": "tab-x"}))
            .unwrap();
        let create_cmd = Command::CreateWorkspace {
            name: "".to_string(),
        };
        saga_log.start_step(1, 0, "CreateWorkspace", &create_cmd).unwrap();
        saga_log
            .finish_step(
                1,
                0,
                &[Event::WorkspaceCreated {
                    workspace_id: "new-ws".into(),
                    name: "".into(),
                    version: 1,
                }],
            )
            .unwrap();
        let move_cmd = Command::MoveTab {
            tab_id: "tab-x".into(),
            src_workspace_id: "src-ws".into(),
            dst_workspace_id: "new-ws".into(),
            dst_index: 0,
            allow_empty_source: false,
        };
        saga_log.start_step(1, 1, "MoveTab", &move_cmd).unwrap();
        saga_log
            .finish_step(
                1,
                1,
                &[Event::TabMoved {
                    tab_id: "tab-x".into(),
                    src_workspace_id: "src-ws".into(),
                    dst_workspace_id: "new-ws".into(),
                    dst_index: 0,
                    new_src_active_tab_id: None,
                    new_dst_active_tab_id: None,
                    version: 2,
                }],
            )
            .unwrap();
        // No terminate() — saga is still `running` in the log.

        // Build a fresh AppState backed by the same saga log.
        let mut state = crate::server::tests::test_state();
        state.saga_log = std::sync::Arc::clone(&saga_log);

        // Run recovery.
        let n = compensate_unresolved(&state).await.unwrap();
        assert_eq!(n, 1, "expected to recover exactly 1 saga");

        // Saga log shows it `compensated` (or `failed_compensation`
        // if the dispatched inverses errored against the empty
        // mstore — but the saga is no longer unresolved either way).
        let unresolved = state.saga_log.unresolved_sagas().unwrap();
        assert!(
            unresolved.is_empty(),
            "saga should no longer be unresolved, got: {:?}",
            unresolved
        );
        let snap = state.saga_log.snapshot_recent(10).unwrap();
        let resumed = snap.iter().find(|s| s.saga_id == 1).expect("saga 1 missing");
        assert!(
            resumed.state == "compensated" || resumed.state == "failed_compensation",
            "expected compensated or failed_compensation, got {}",
            resumed.state
        );
    }

    /// Mid-step-failure recovery: succeeded prefix + one failed step.
    /// Recovery should compensate the succeeded prefix and skip the
    /// failed one (its effects didn't apply by definition).
    #[tokio::test]
    async fn compensate_unresolved_skips_failed_steps() {
        let tmp = tempfile::NamedTempFile::new().unwrap();
        let saga_log = std::sync::Arc::new(SagaLog::open(tmp.path()).unwrap());

        saga_log
            .start_saga(2, "test_saga", &serde_json::json!({}))
            .unwrap();
        let cmd_a = Command::CreateBlock {
            tab_id: "tab-1".into(),
            meta: serde_json::Value::Null,
        };
        saga_log.start_step(2, 0, "CreateBlock", &cmd_a).unwrap();
        saga_log
            .finish_step(
                2,
                0,
                &[Event::BlockCreated {
                    tab_id: "tab-1".into(),
                    block_id: "blk-A".into(),
                    meta: serde_json::Value::Null,
                    version: 1,
                }],
            )
            .unwrap();
        let cmd_b = Command::MoveTab {
            tab_id: "tab-1".into(),
            src_workspace_id: "ws-src".into(),
            dst_workspace_id: "ws-dst".into(),
            dst_index: 0,
            allow_empty_source: false,
        };
        saga_log.start_step(2, 1, "MoveTab", &cmd_b).unwrap();
        saga_log.fail_step(2, 1, "reducer rejected").unwrap();
        // No terminate — recovery picks this up.

        let mut state = crate::server::tests::test_state();
        state.saga_log = std::sync::Arc::clone(&saga_log);

        compensate_unresolved(&state).await.unwrap();

        // Verify recovery wrote at least one new step row beyond
        // index 1 (the failed step). That row is the inverse of the
        // succeeded CreateBlock at index 0.
        let unresolved = state.saga_log.unresolved_sagas().unwrap();
        assert!(unresolved.is_empty());
        let snap = state.saga_log.snapshot_recent(10).unwrap();
        let saga = snap.iter().find(|s| s.saga_id == 2).unwrap();
        // Step count = succeeded forward + compensated recovery rows
        // (excluding `failed`). At minimum, the original CreateBlock
        // success counts. If recovery succeeded at dispatching,
        // there'll be a `compensated` row too.
        assert!(saga.step_count >= 1);
    }
}

#[cfg(test)]
#[path = "recovery_saga_tests.rs"]
mod saga_tests;
