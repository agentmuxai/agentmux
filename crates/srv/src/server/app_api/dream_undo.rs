// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! One operation of a dream at a time (SPEC_DREAMS_V2 §2.3, §2.6): undo it, restore it over later edits, or apply it
//! although a check refused it. `dream_exec` decides whole dreams; the rules are the same: a plan first (`dream_apply`), each
//! file checked again just before it is touched, versions labelled by srv, and every change an ordinary new version, so each
//! of these is itself in the history.
//!
//! - **Undo** puts the file an operation changed back as the pass read it, while the file is still what the dream left. A
//!   file edited since is `Stale`, and nothing changes.
//! - **Restore as a new version** puts the pass's earlier text back as the newest version whatever the file is now, without
//!   touching another operation's files. The person has seen the difference first (the pane shows it as a panel).
//! - **Apply anyway** applies an operation a check refused, recorded as the person who chose it.
//!
//! When every operation a dream applied has been undone the dream is `reverted`.

use serde_json::json;

use super::dream_exec::{decision_lock, guard, load, move_to, note_for, ran_before, read_heads, run_steps, standing, Ran};
use super::dream_offers;
use super::dream_target::{target_of, Target};
use super::AppState;
use crate::backend::memory::dream_apply::{plan_apply, plan_restore, plan_revert, Change, Plan};
use crate::backend::rpc_types::DreamRestoreFile;
use crate::backend::storage::agent_native_memory_versions::UNDONE_OP;
use crate::backend::storage::dreams::{state as dstate, trigger, DreamOp, APPLYING};

fn find(ops: &[DreamOp], op_id: &str, label: &str) -> Result<DreamOp, String> {
    ops.iter().find(|o| o.id == op_id).cloned().ok_or_else(|| format!("{label}: the dream has no operation {op_id}"))
}

/// Undo one applied operation of an applied or partly applied dream, or with `restore` write its earlier text over whatever
/// the file is now. `Stale` (undo only) names a file that was edited since: nothing is changed.
pub(crate) fn dream_undo_op_impl(state: &AppState, dream_id: &str, op_id: &str, restore: bool, by: &str, now_ms: i64) -> Result<Ran, String> {
    let lock = decision_lock(dream_id);
    let _one = guard(&lock);
    let ran = undo_op_locked(state, dream_id, op_id, restore, by, now_ms)?;
    // A person undoing one operation of a pass tells the same of its proposer as reverting the whole pass (a restore does
    // not). So does an undo stopped because the file changed since: the person wanted the change gone either way.
    if !restore && by == trigger::PERSON && !super::dream_trust_wire::only_srv_wrote(&state.id_store, dream_id, Some(op_id)) {
        super::dream_trust_wire::record_revert(state, dream_id, now_ms);
    }
    Ok(ran)
}

/// The files an undo (or a restore) of one operation would find edited since, without changing anything: none when it would run,
/// or when the operation is not applied.
pub(super) fn undo_would_find_stale(state: &AppState, dream_id: &str, op_id: &str, restore: bool) -> Result<Vec<String>, String> {
    let label = if restore { "dream.restore" } else { "dream.undo" };
    let (dream, ops) = load(state, dream_id, label)?;
    if !dstate::is_applied(&dream.state) {
        return Ok(Vec::new());
    }
    let op = find(&ops, op_id, label)?;
    if !standing(state, dream_id, &ops, label)?.iter().any(|o| o.id == op.id) {
        return Ok(Vec::new());
    }
    let target = target_of(state, &dream, label)?;
    let one = [op];
    let heads = read_heads(&*target, &one).map_err(|e| format!("{label}: {e}"))?;
    let head = |f: &str| heads.get(f).cloned().flatten();
    let plan = if restore { plan_restore(&one, &head) } else { plan_revert(&one, &head) };
    match plan {
        Plan::Stale(files) => Ok(files),
        Plan::Ready(_) => Ok(Vec::new()),
        Plan::Malformed(why) => Err(format!("{label}: {why}")),
    }
}

/// What a restore of one operation would change, file by file (a merge has the files it took from too), with each file's
/// text as it is now: what a person is shown before choosing to restore.
pub(crate) fn restore_preview(state: &AppState, dream_id: &str, op_id: &str) -> Result<Vec<DreamRestoreFile>, String> {
    const L: &str = "dream.restore";
    let (dream, ops) = load(state, dream_id, L)?;
    let one = [find(&ops, op_id, L)?];
    let target = target_of(state, &dream, L)?;
    let heads = read_heads(&*target, &one).map_err(|e| format!("{L}: {e}"))?;
    let steps = match plan_restore(&one, &|f| heads.get(f).cloned().flatten()) {
        Plan::Ready(s) => s,
        Plan::Stale(_) => return Ok(Vec::new()),
        Plan::Malformed(why) => return Err(format!("{L}: {why}")),
    };
    steps
        .into_iter()
        .map(|s| {
            let restored = match s.change {
                Change::Write(text) => Some(text),
                Change::Delete => None,
            };
            Ok(DreamRestoreFile { current: target.content(&s.file)?, restored, file: s.file })
        })
        .collect()
}

/// `dream_undo_op_impl` with the dream's decision lock already held by the caller.
pub(super) fn undo_op_locked(state: &AppState, dream_id: &str, op_id: &str, restore: bool, by: &str, now_ms: i64) -> Result<Ran, String> {
    let label = if restore { "dream.restore" } else { "dream.undo" };
    let (dream, ops) = load(state, dream_id, label)?;
    if !dstate::is_applied(&dream.state) {
        return Err(format!("{label}: the dream is {}, not applied", dream.state));
    }
    let op = find(&ops, op_id, label)?;
    let standing = standing(state, dream_id, &ops, label)?;
    if !standing.iter().any(|o| o.id == op.id) {
        return Err(format!("{label}: the operation is not applied, or was undone already"));
    }
    let target = target_of(state, &dream, label)?;
    let one = [op];
    let heads = read_heads(&*target, &one).map_err(|e| format!("{label}: {e}"))?;
    let head = |f: &str| heads.get(f).cloned().flatten();
    let plan = if restore { plan_restore(&one, &head) } else { plan_revert(&one, &head) };
    let steps = match plan {
        Plan::Ready(s) => s,
        Plan::Stale(files) => return Ok(Ran::Stale(files)),
        Plan::Malformed(why) => return Err(format!("{label}: {why}")),
    };
    // The note a receiver kept is going: the pointer its source wrote for it goes first, so the source holds its fact again
    // (Pollination §6.5). Only now that this undo is known to run, and every pointer to be undone is known to run too.
    if let Some(stale) = dream_offers::undo_pointers(state, dream_id, &one, restore, by, now_ms)? {
        return Ok(Ran::Stale(stale));
    }
    let n = steps.len();
    let source = if restore { "restore" } else { "revert" };
    let result = run_steps(&*target, &steps, source, &|_| json!({ UNDONE_OP: one[0].id, "dream_id": dream.id }).to_string(), |_| Ok(()));
    target.publish();
    result.map_err(|e| format!("{label}: stopped part way ({e}); try again to finish"))?;
    state.id_store.dream_op_set_undone(&one[0].id, &dream.id, by, restore, now_ms).map_err(|e| format!("{label}: store: {e}"))?;
    dream_offers::undone(state, dream_id, &one, now_ms);
    if standing.len() == 1 {
        move_to(state, &dream, &dream.state, dstate::REVERTED, by, now_ms, label)?;
    }
    Ok(Ran::Done { steps: n })
}

/// Apply one operation of a dream although a check refused it (or it was never applied): the person chose it, and the dream
/// says so. A dream a check refused as a whole, or one still waiting for a decision, becomes `partly_applied`.
pub(crate) fn dream_apply_op_impl(state: &AppState, dream_id: &str, op_id: &str, by: &str, now_ms: i64) -> Result<Ran, String> {
    const L: &str = "dream.apply_op";
    let lock = decision_lock(dream_id);
    let _one = guard(&lock);
    let (dream, ops) = load(state, dream_id, L)?;
    if !matches!(dream.state.as_str(), dstate::READY | dstate::REFUSED | dstate::PARTLY | dstate::APPLIED) {
        return Err(format!("{L}: the dream is {}, not decided", dream.state));
    }
    let op = find(&ops, op_id, L)?;
    if !op.applied_version_id.is_empty() {
        return Err(format!("{L}: the operation is applied already"));
    }
    let target = target_of(state, &dream, L)?;
    let one = [op];
    let heads = read_heads(&*target, &one).map_err(|e| format!("{L}: {e}"))?;
    let ran = ran_before(&*target, &dream.id, &one, dream.hold_reason == APPLYING);
    let steps = match plan_apply(&one, &|f| heads.get(f).cloned().flatten(), &ran) {
        Plan::Ready(s) => s,
        Plan::Stale(files) => return Ok(Ran::Stale(files)),
        Plan::Malformed(why) => return Err(format!("{L}: {why}")),
    };
    let n = steps.len();
    let result = run_steps(
        &*target,
        &steps,
        "dream",
        &|op_id| json!({ "dream_id": dream.id, "op_id": op_id, "applied_anyway_by": by }).to_string(),
        |op_id| state.id_store.dream_op_set_applied(op_id, &note_for(&*target, &one[0])).map(|_| ()).map_err(|e| format!("store: {e}")),
    );
    target.publish();
    result.map_err(|e| format!("{L}: stopped part way ({e}); try again to finish"))?;
    // An operation whose steps were all done already has none left to run: note it now.
    state.id_store.dream_op_set_applied(&one[0].id, &note_for(&*target, &one[0])).map_err(|e| format!("{L}: store: {e}"))?;
    let _ = state.id_store.dream_note(&dream.id, &format!("{} applied anyway by {by}", one[0].filename));
    dream_offers::applied(state, dream_id, &one, now_ms);
    // A dream with one operation applied by hand is partly applied, so that operation can be undone like any other.
    if dream.state == dstate::REFUSED || dream.state == dstate::READY {
        move_to(state, &dream, &dream.state, dstate::PARTLY, by, now_ms, L)?;
    }
    Ok(Ran::Done { steps: n })
}

#[cfg(test)]
#[path = "tests/dream_undo_tests.rs"]
mod tests;
