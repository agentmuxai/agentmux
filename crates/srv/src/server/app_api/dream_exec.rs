// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Apply, reject and revert a personal-memory dream (docs/specs/SPEC_DREAMS_BACKGROUND_MEMORY_ORGANIZING_2026_11_27.md
//! §2.6, §9; build step 3; SPEC_DREAMS_V2 §2). The plan, what each file must be like and what to do to it, is
//! `memory::dream_apply`; this runs it on a `Target` (`dream_target`: the agent's memory folder), and `dream_undo` does the
//! same for one operation at a time.
//!
//! Each file write is the ordinary versioned write, labelled `dream` here (a caller can never name it:
//! `source_for_caller`), so history and diff show the dream's change as a version, and a revert is one more version.
//! Global Memory is not here: its entries are rows, not files.
//!
//! The plan is checked before anything runs and each file again just before it is touched. A step whose file is already
//! as the step leaves it is not run again, so an apply or a revert that stops half way (an I/O error) is finished by
//! running it again. An operation is noted as applied as soon as its files are done. A dream whose apply stopped part way
//! cannot be rejected: it is applied again to finish, or reverted. An operation a check refused is never applied by a pass.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};

use serde_json::json;

use super::dream_offers;
use super::dream_target::{target_of, Target};
use super::AppState;
use crate::backend::memory::dream_apply::{plan_apply, plan_take_back, Change, Expect, Plan, Step};
use crate::backend::storage::agent_native_memory_versions::REVERTED_DREAM;
use crate::backend::storage::dreams::{memory_kind, state as dstate, trigger, verdict, Dream, DreamOp, APPLYING};

/// The sentinel an operation that only removed files notes as the version it wrote (it wrote none).
pub(crate) const REMOVED: &str = "removed";

/// Who decided a dream no person decided.
pub(crate) const AUTO: &str = "auto";

/// One decision about a dream at a time. The RPC engine runs requests at once (two windows, a double click), and an
/// apply that is checked as `ready`, writes files and only then moves the dream must not meet a reject that sees no
/// applied operation yet: the files would change under a rejected dream, which a revert (it needs `applied`) cannot undo.
/// The guard is held to the end of the apply, reject or revert.
pub(super) fn decision_lock(dream_id: &str) -> Arc<Mutex<()>> {
    static LOCKS: OnceLock<Mutex<HashMap<String, Arc<Mutex<()>>>>> = OnceLock::new();
    let mut held = LOCKS.get_or_init(Default::default).lock().unwrap_or_else(|p| p.into_inner());
    // A dream nobody is deciding about holds no lock: the map keeps only those in use.
    held.retain(|_, lock| Arc::strong_count(lock) > 1);
    held.entry(dream_id.to_string()).or_default().clone()
}

pub(super) fn guard(lock: &Arc<Mutex<()>>) -> MutexGuard<'_, ()> {
    lock.lock().unwrap_or_else(|p| p.into_inner())
}

/// How an apply or a revert ended.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Ran {
    /// Every step ran; the dream moved on.
    Done { steps: usize },
    /// These files are not as the plan needs them: nothing was changed by this call and the dream did not move.
    Stale(Vec<String>),
}

pub(super) fn load(state: &AppState, dream_id: &str, label: &str) -> Result<(Dream, Vec<DreamOp>), String> {
    let dream = state
        .id_store
        .dream_get(dream_id)
        .map_err(|e| format!("{label}: store: {e}"))?
        .ok_or_else(|| format!("{label}: dream {dream_id} not found"))?;
    if !matches!(dream.memory_kind.as_str(), memory_kind::PERSONAL | memory_kind::GLOBAL) {
        return Err(format!("{label}: only a dream of a personal memory or of Global Memory can be run from here"));
    }
    let ops = state.id_store.dream_ops(dream_id).map_err(|e| format!("{label}: store: {e}"))?;
    Ok((dream, ops))
}

/// Move the dream, or say why not. A false answer means another call moved it first.
pub(super) fn move_to(state: &AppState, d: &Dream, from: &str, to: &str, by: &str, now_ms: i64, label: &str) -> Result<(), String> {
    match state.id_store.dream_move(&d.id, from, to, "", by, now_ms) {
        Ok(true) => Ok(()),
        Ok(false) => Err(format!("{label}: the dream is no longer {from}")),
        Err(e) => Err(format!("{label}: store: {e}")),
    }
}

/// Every file the operations name, as it is now.
pub(super) fn read_heads(target: &dyn Target, ops: &[DreamOp]) -> Result<HashMap<String, Option<String>>, String> {
    let mut heads = HashMap::new();
    for o in ops {
        let merged: Vec<String> = serde_json::from_str(&o.merged_from).unwrap_or_default();
        for f in std::iter::once(&o.filename).chain(merged.iter()) {
            if !heads.contains_key(f) {
                heads.insert(f.clone(), target.head(f)?);
            }
        }
    }
    Ok(heads)
}

/// Whether this dream already ran a step whose file is as the step leaves it (`dream_apply::Ran`). A write has its proof
/// in the file's latest version. A removal writes no version: it counts once an apply of this dream has begun changing
/// files (`began`), or when its merge's destination carries the proof.
pub(super) fn ran_before<'a>(target: &'a dyn Target, dream_id: &'a str, ops: &'a [DreamOp], began: bool) -> impl Fn(&Step) -> bool + 'a {
    move |s: &Step| match &s.change {
        Change::Write(text) => target.wrote(&s.file, text, dream_id, &s.op_id),
        Change::Delete => {
            let merged = |o: &DreamOp| o.id == s.op_id && o.op == crate::backend::storage::dreams::op::MERGE && target.wrote(&o.filename, &o.new_text, dream_id, &o.id);
            began || ops.iter().any(merged)
        }
    }
}

/// Run one step after checking its file once more.
fn run_step(target: &dyn Target, s: &Step, source: &str, detail: &str) -> Result<(), String> {
    let now = target.head(&s.file)?;
    let as_planned = match &s.expect {
        Expect::Absent => now.is_none(),
        Expect::Hash(h) => now.as_deref().is_some_and(|n| n.eq_ignore_ascii_case(h)),
    };
    if !as_planned {
        return Err(format!("{} changed while the dream was being applied", s.file));
    }
    match &s.change {
        Change::Write(text) => target.write(&s.file, text, source, detail),
        Change::Delete => target.remove(&s.file),
    }
}

/// What an applied operation notes: the version that wrote its file, else that it only removed files.
pub(super) fn note_for(target: &dyn Target, o: &DreamOp) -> String {
    if o.op == crate::backend::storage::dreams::op::REMOVE {
        return REMOVED.to_string();
    }
    target.version_of(&o.filename, &o.new_text).unwrap_or_else(|| REMOVED.to_string())
}

/// Run `steps`, one operation's steps after another's. `after_op` is told as each operation's steps finish.
pub(super) fn run_steps(
    target: &dyn Target,
    steps: &[Step],
    source: &str,
    detail_of: &dyn Fn(&str) -> String,
    mut after_op: impl FnMut(&str) -> Result<(), String>,
) -> Result<(), String> {
    let mut i = 0;
    while i < steps.len() {
        let op_id = steps[i].op_id.clone();
        while i < steps.len() && steps[i].op_id == op_id {
            run_step(target, &steps[i], source, &detail_of(&op_id))?;
            i += 1;
        }
        after_op(&op_id)?;
    }
    Ok(())
}

/// Apply a `ready` dream's approved operations, whole or not at all. `Stale` when a file is not as the pass read it:
/// nothing is changed. An operation a check refused is left out: with one the dream ends `partly_applied`.
pub(crate) fn dream_apply_impl(state: &AppState, dream_id: &str, decided_by: &str, now_ms: i64) -> Result<Ran, String> {
    apply_core(state, dream_id, decided_by, now_ms, dstate::READY)
}

/// Apply a `checking` dream's approved operations, as the pass that has just passed its checks (autonomous mode). A file
/// that is no longer as the pass read it refuses the dream; an error part way leaves it `ready`, for a person to finish.
pub(crate) fn dream_apply_checked_impl(state: &AppState, dream_id: &str, now_ms: i64) -> Result<Ran, String> {
    apply_core(state, dream_id, AUTO, now_ms, dstate::CHECKING)
}

fn apply_core(state: &AppState, dream_id: &str, decided_by: &str, now_ms: i64, from: &str) -> Result<Ran, String> {
    let mut wrote = false;
    let ended = apply_inner(state, dream_id, decided_by, now_ms, from, &mut wrote);
    if let (Err(e), true) = (&ended, from == dstate::CHECKING) {
        strand(state, dream_id, e, wrote, now_ms);
    }
    ended
}

/// An automatic apply that failed must not leave its dream `checking`: nothing else would move it. One that wrote files is
/// handed to a person as `ready`, who can apply it again to finish, or revert it; one that wrote nothing failed.
fn strand(state: &AppState, dream_id: &str, why: &str, wrote: bool, now_ms: i64) {
    if !matches!(state.id_store.dream_get(dream_id), Ok(Some(d)) if d.state == dstate::CHECKING) {
        return;
    }
    let started = state.id_store.dream_ops(dream_id).map(|ops| ops.iter().any(|o| !o.applied_version_id.is_empty())).unwrap_or(true);
    if wrote || started {
        let _ = state.id_store.dream_note(dream_id, &format!("the automatic apply stopped ({why}); apply again to finish, or revert"));
        let _ = state.id_store.dream_move(dream_id, dstate::CHECKING, dstate::READY, "", "", now_ms);
    } else {
        let _ = state.id_store.dream_move(dream_id, dstate::CHECKING, dstate::FAILED, why, AUTO, now_ms);
    }
}

fn apply_inner(state: &AppState, dream_id: &str, decided_by: &str, now_ms: i64, from: &str, wrote: &mut bool) -> Result<Ran, String> {
    const L: &str = "dream.apply";
    let lock = decision_lock(dream_id);
    let _one = guard(&lock);
    let (dream, ops) = load(state, dream_id, L)?;
    if dream.state != from {
        return Err(format!("{L}: the dream is {}, not {from}", dream.state));
    }
    let target = target_of(state, &dream, L)?;
    // An operation a check refused is recorded and never applied by a pass.
    let checks = state.id_store.dream_checks(dream_id).map_err(|e| format!("{L}: store: {e}"))?;
    let is_refused = |op_id: &str| checks.iter().any(|c| c.op_id == op_id && c.outcome == verdict::REFUSED);
    // An apply that stopped half way is resumed: only the operations not yet applied are planned, and of those only the
    // steps not yet done run.
    let todo: Vec<DreamOp> = ops.iter().filter(|o| o.applied_version_id.is_empty() && !is_refused(&o.id)).cloned().collect();
    if todo.is_empty() && !ops.is_empty() && ops.iter().all(|o| o.applied_version_id.is_empty()) {
        return Err(format!("{L}: no operation of this dream may be applied"));
    }
    let heads = read_heads(&*target, &todo).map_err(|e| format!("{L}: {e}"))?;
    let ran = ran_before(&*target, &dream.id, &todo, dream.hold_reason == APPLYING);
    let steps = match plan_apply(&todo, &|f| heads.get(f).cloned().flatten(), &ran) {
        Plan::Ready(s) => s,
        Plan::Stale(files) => {
            if from == dstate::CHECKING {
                let why = format!("files changed since the pass read them: {}", files.join(", "));
                let _ = state.id_store.dream_move(&dream.id, dstate::CHECKING, dstate::REFUSED, &why, decided_by, now_ms);
            }
            return Ok(Ran::Stale(files));
        }
        Plan::Malformed(why) => return Err(format!("{L}: {why}")),
    };
    let n = steps.len();
    // Say so on the record before the first file is written: an operation is noted only once its files are all done, and an
    // apply that stops before that must still be known to have changed files.
    if n > 0 {
        state.id_store.dream_mark_applying(dream_id).map_err(|e| format!("{L}: store: {e}"))?;
    }
    // From here files may change: an error is no longer "nothing happened".
    *wrote = n > 0;
    let result = run_steps(
        &*target,
        &steps,
        "dream",
        &|op_id| json!({ "dream_id": dream.id, "op_id": op_id }).to_string(),
        |op_id| match todo.iter().find(|o| o.id == op_id) {
            Some(o) => state.id_store.dream_op_set_applied(op_id, &note_for(&*target, o)).map(|_| ()).map_err(|e| format!("store: {e}")),
            None => Ok(()),
        },
    );
    target.publish();
    result.map_err(|e| format!("{L}: stopped part way ({e}); apply again to finish, or revert"))?;
    // An operation whose steps were all done already (by the run that stopped) has none left to run: note it now.
    for o in &todo {
        state.id_store.dream_op_set_applied(&o.id, &note_for(&*target, o)).map_err(|e| format!("{L}: store: {e}"))?;
    }
    // Every operation a check did not refuse is applied now, so the offers they carry out are accepted or merged.
    let done: Vec<DreamOp> = ops.iter().filter(|o| !is_refused(&o.id)).cloned().collect();
    dream_offers::applied(state, dream_id, &done, now_ms);
    let to = if ops.iter().any(|o| is_refused(&o.id)) { dstate::PARTLY } else { dstate::APPLIED };
    move_to(state, &dream, from, to, decided_by, now_ms, L)?;
    Ok(Ran::Done { steps: n })
}

/// Whether an apply of this dream began changing files and did not finish: it is `ready`, with the mark the apply left or
/// an operation noted as applied.
pub(crate) fn stopped_part_way(dream: &Dream, ops: &[DreamOp]) -> bool {
    dream.state == dstate::READY && (dream.hold_reason == APPLYING || ops.iter().any(|o| !o.applied_version_id.is_empty()))
}

/// Reject a `ready` dream: nothing is written. A half-applied dream cannot be rejected.
pub(crate) fn dream_reject_impl(state: &AppState, dream_id: &str, decided_by: &str, now_ms: i64) -> Result<(), String> {
    const L: &str = "dream.reject";
    let lock = decision_lock(dream_id);
    let _one = guard(&lock);
    let (dream, ops) = load_any(state, dream_id, L)?;
    if stopped_part_way(&dream, &ops) || ops.iter().any(|o| !o.applied_version_id.is_empty()) {
        return Err(format!("{L}: the dream is partly applied: apply it again to finish, or revert it"));
    }
    move_to(state, &dream, dstate::READY, dstate::REJECTED, decided_by, now_ms, L)
}

/// A dream of either kind, for a decision that writes no files.
fn load_any(state: &AppState, dream_id: &str, label: &str) -> Result<(Dream, Vec<DreamOp>), String> {
    let dream = state
        .id_store
        .dream_get(dream_id)
        .map_err(|e| format!("{label}: store: {e}"))?
        .ok_or_else(|| format!("{label}: dream {dream_id} not found"))?;
    let ops = state.id_store.dream_ops(dream_id).map_err(|e| format!("{label}: store: {e}"))?;
    Ok((dream, ops))
}

/// The operations of a dream that are applied and not undone since.
pub(super) fn standing(state: &AppState, dream_id: &str, ops: &[DreamOp], label: &str) -> Result<Vec<DreamOp>, String> {
    let undone = state.id_store.dream_undone(dream_id).map_err(|e| format!("{label}: store: {e}"))?;
    Ok(ops.iter().filter(|o| !o.applied_version_id.is_empty() && !undone.contains(&o.id)).cloned().collect())
}

/// The operations an apply that stopped may have left half done: the marked dream's operations that noted nothing and that
/// no check refused. None for any other dream.
fn unfinished(state: &AppState, dream: &Dream, ops: &[DreamOp], label: &str) -> Result<Vec<DreamOp>, String> {
    if dream.state != dstate::READY || dream.hold_reason != APPLYING {
        return Ok(Vec::new());
    }
    let checks = state.id_store.dream_checks(&dream.id).map_err(|e| format!("{label}: store: {e}"))?;
    let refused = |op_id: &str| checks.iter().any(|c| c.op_id == op_id && c.outcome == verdict::REFUSED);
    Ok(ops.iter().filter(|o| o.applied_version_id.is_empty() && !refused(&o.id)).cloned().collect())
}

/// Revert an `applied` or `partly_applied` dream, or one whose apply stopped part way: each file its operations still stand
/// on back as the pass read it, as new versions (`revert`), while each file is still what the dream left. An operation
/// already undone alone stays undone. `Stale` names a file that was edited since: nothing is changed.
pub(crate) fn dream_revert_impl(state: &AppState, dream_id: &str, decided_by: &str, now_ms: i64) -> Result<Ran, String> {
    const L: &str = "dream.revert";
    let lock = decision_lock(dream_id);
    let _one = guard(&lock);
    let (dream, ops) = load(state, dream_id, L)?;
    let stopped = stopped_part_way(&dream, &ops);
    if !stopped && !dstate::is_applied(&dream.state) {
        return Err(format!("{L}: the dream is {}, not applied", dream.state));
    }
    // A person's revert tells against the proposer, whether it runs or stops at a file changed since. Taking back an
    // apply that could not finish says nothing of what was proposed.
    let blame = || {
        if decided_by == trigger::PERSON && !stopped {
            super::dream_trust_wire::record_revert(state, dream_id, now_ms);
        }
    };
    let target = target_of(state, &dream, L)?;
    let standing = standing(state, dream_id, &ops, L)?;
    let unfinished = unfinished(state, &dream, &ops, L)?;
    let touched: Vec<DreamOp> = standing.iter().chain(&unfinished).cloned().collect();
    let heads = read_heads(&*target, &touched).map_err(|e| format!("{L}: {e}"))?;
    // Only a marked dream has unfinished operations, so their removals count.
    let ran = ran_before(&*target, &dream.id, &unfinished, true);
    let steps = match plan_take_back(&standing, &unfinished, &|f| heads.get(f).cloned().flatten(), &ran) {
        Plan::Ready(s) => s,
        Plan::Stale(files) => {
            blame();
            return Ok(Ran::Stale(files));
        }
        Plan::Malformed(why) => return Err(format!("{L}: {why}")),
    };
    // A pointer a source wrote for a note this dream kept goes first, so the source holds its fact again (Pollination §6.5).
    if let Some(stale) = dream_offers::undo_pointers(state, dream_id, &standing, false, decided_by, now_ms)? {
        blame();
        return Ok(Ran::Stale(stale));
    }
    let n = steps.len();
    let result = run_steps(&*target, &steps, "revert", &|_| json!({ REVERTED_DREAM: dream.id }).to_string(), |_| Ok(()));
    target.publish();
    result.map_err(|e| format!("{L}: stopped part way ({e}); revert again to finish"))?;
    for o in &standing {
        state.id_store.dream_op_set_undone(&o.id, &dream.id, decided_by, false, now_ms).map_err(|e| format!("{L}: store: {e}"))?;
    }
    dream_offers::undone(state, dream_id, &standing, now_ms);
    move_to(state, &dream, &dream.state, dstate::REVERTED, decided_by, now_ms, L)?;
    blame();
    Ok(Ran::Done { steps: n })
}

#[cfg(test)]
#[path = "tests/dream_exec_tests.rs"]
mod tests;
