// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Apply, reject and revert a personal-memory dream (docs/specs/SPEC_DREAMS_BACKGROUND_MEMORY_ORGANIZING_2026_11_27.md
//! §2.6, §9; build step 3). The plan, what each file must be like and what to do to it, is `memory::dream_apply`; this
//! runs it.
//!
//! Each file write is the ordinary versioned write, with the version recorded first and the label `dream` set here by
//! srv (a caller can never name it: `source_for_caller`), so the drift detector finds the file matching its latest
//! version and records nothing, history and diff show the dream's change as a version, and a revert is one more version.
//! A removal deletes the file and its mirror row; the memory record notes it at the next reconcile, as it does a file
//! the agent removed. Global Memory is not here: its entries are rows, not files.
//!
//! The plan is checked before anything runs and each file again just before it is touched. A step whose file is already
//! as the step leaves it is not run again, so an apply or a revert that stops half way (an I/O error) is finished by
//! running it again. An operation is noted as applied as soon as its files are done; a half-applied dream cannot be
//! rejected.

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};

use serde_json::json;

use super::{AppState, SelfOwner};
use crate::backend::memory::dream_apply::{plan_apply, plan_revert, Change, Expect, Plan, Step};
use crate::backend::storage::agent_native_memory_versions::content_hash;
use crate::backend::storage::dreams::{memory_kind, state as dstate, verdict, Dream, DreamOp};

/// The sentinel an operation that only removed files notes as the version it wrote (it wrote none).
pub(crate) const REMOVED: &str = "removed";

/// One decision about a dream at a time. The RPC engine runs requests at once (two windows, a double click), and an
/// apply that is checked as `ready`, writes files and only then moves the dream must not meet a reject that sees no
/// applied operation yet: the files would change under a rejected dream, which a revert (it needs `applied`) cannot undo.
/// The guard is held to the end of the apply, reject or revert.
fn decision_lock(dream_id: &str) -> Arc<Mutex<()>> {
    static LOCKS: OnceLock<Mutex<HashMap<String, Arc<Mutex<()>>>>> = OnceLock::new();
    let mut held = LOCKS.get_or_init(Default::default).lock().unwrap_or_else(|p| p.into_inner());
    // A dream nobody is deciding about holds no lock: the map keeps only those in use.
    held.retain(|_, lock| Arc::strong_count(lock) > 1);
    held.entry(dream_id.to_string()).or_default().clone()
}

fn guard(lock: &Arc<Mutex<()>>) -> MutexGuard<'_, ()> {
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

fn load(state: &AppState, dream_id: &str, label: &str) -> Result<(Dream, Vec<DreamOp>), String> {
    let dream = state
        .id_store
        .dream_get(dream_id)
        .map_err(|e| format!("{label}: store: {e}"))?
        .ok_or_else(|| format!("{label}: dream {dream_id} not found"))?;
    if dream.memory_kind != memory_kind::PERSONAL {
        return Err(format!("{label}: only a personal memory's dream can be run from here"));
    }
    let ops = state.id_store.dream_ops(dream_id).map_err(|e| format!("{label}: store: {e}"))?;
    Ok((dream, ops))
}

/// Move the dream, or say why not. A false answer means another call moved it first.
fn move_to(state: &AppState, d: &Dream, from: &str, to: &str, by: &str, now_ms: i64, label: &str) -> Result<(), String> {
    match state.id_store.dream_move(&d.id, from, to, "", by, now_ms) {
        Ok(true) => Ok(()),
        Ok(false) => Err(format!("{label}: the dream is no longer {from}")),
        Err(e) => Err(format!("{label}: store: {e}")),
    }
}

/// The hash of a live memory file, `None` when it does not exist. Never the mirror: the files are what apply changes.
fn live_hash(dir: &Path, file: &str) -> Result<Option<String>, String> {
    let path = dir.join(file);
    match std::fs::symlink_metadata(&path) {
        Ok(m) if m.file_type().is_file() => {
            use std::io::Read;
            let mut buf = Vec::new();
            std::fs::File::open(&path)
                .and_then(|f| f.take(crate::server::native_memory_handlers::MAX_MEMORY_FILE_BYTES).read_to_end(&mut buf))
                .map_err(|e| format!("{file}: {e}"))?;
            Ok(Some(content_hash(&String::from_utf8_lossy(&buf))))
        }
        Ok(_) => Err(format!("{file} is not a regular file")),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("{file}: {e}")),
    }
}

/// Every file the operations name, as it is now.
fn read_heads(dir: &Path, ops: &[DreamOp]) -> Result<std::collections::HashMap<String, Option<String>>, String> {
    let mut heads = std::collections::HashMap::new();
    for o in ops {
        let merged: Vec<String> = serde_json::from_str(&o.merged_from).unwrap_or_default();
        for f in std::iter::once(&o.filename).chain(merged.iter()) {
            if !heads.contains_key(f) {
                crate::server::native_memory_handlers::validate_memory_filename(f)?;
                heads.insert(f.clone(), live_hash(dir, f)?);
            }
        }
    }
    Ok(heads)
}

/// Write `content` as `file`'s next version and into the folder; returns the version's id.
fn put(state: &AppState, owner_id: &str, dir: &Path, file: &str, content: &str, source: &str, detail: &str) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("{file}: mkdir: {e}"))?;
    // The version first, as the write path does: the drift detector then finds the file matching its latest version.
    let version = state
        .id_store
        .agent_native_memory_version_insert(owner_id, file, content, source, detail, "")
        .map_err(|e| format!("{file}: version: {e}"))?;
    crate::backend::memory::reconcile::record_agentmux_write(owner_id, dir, file, content.as_bytes(), source, detail);
    let dest = dir.join(file);
    let tmp = dir.join(format!(".{}.{}.tmp", file, uuid::Uuid::new_v4()));
    if let Err(e) = std::fs::write(&tmp, content) {
        let _ = std::fs::remove_file(&tmp);
        return Err(format!("{file}: write: {e}"));
    }
    if let Err(e) = std::fs::rename(&tmp, &dest) {
        let _ = std::fs::remove_file(&tmp);
        return Err(format!("{file}: rename: {e}"));
    }
    let meta = std::fs::metadata(&dest).ok();
    let size = meta.as_ref().map(|m| m.len() as i64).unwrap_or(content.len() as i64);
    let mtime = meta
        .and_then(|m| m.modified().ok())
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0);
    let kind = crate::server::native_memory_handlers::parse_memory_frontmatter_type(content);
    if let Err(e) = state.id_store.agent_native_memory_upsert(owner_id, file, content, kind.as_deref(), &dest.to_string_lossy(), size, mtime) {
        tracing::warn!(file, error = %e, "dream: mirror upsert failed (non-fatal)");
    }
    Ok(())
}

/// Remove `file` and its mirror row. A file already gone is not an error.
fn take_away(state: &AppState, owner_id: &str, dir: &Path, file: &str) -> Result<(), String> {
    match std::fs::remove_file(dir.join(file)) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(format!("{file}: remove: {e}")),
    }
    if let Err(e) = state.id_store.agent_native_memory_delete(owner_id, file) {
        tracing::warn!(file, error = %e, "dream: mirror delete failed (non-fatal)");
    }
    Ok(())
}

/// Run one step after checking its file once more.
fn run_step(state: &AppState, owner_id: &str, dir: &Path, s: &Step, source: &str, detail: &str) -> Result<(), String> {
    let now = live_hash(dir, &s.file)?;
    let as_planned = match &s.expect {
        Expect::Absent => now.is_none(),
        Expect::Hash(h) => now.as_deref().is_some_and(|n| n.eq_ignore_ascii_case(h)),
    };
    if !as_planned {
        return Err(format!("{} changed while the dream was being applied", s.file));
    }
    match &s.change {
        Change::Write(text) => put(state, owner_id, dir, &s.file, text, source, detail),
        Change::Delete => take_away(state, owner_id, dir, &s.file),
    }
}

/// What an applied operation notes: the version that wrote its file, else that it only removed files.
fn note_for(state: &AppState, owner_id: &str, o: &DreamOp) -> String {
    if o.op == crate::backend::storage::dreams::op::REMOVE {
        return REMOVED.to_string();
    }
    match state.id_store.agent_native_memory_version_latest(owner_id, &o.filename) {
        Ok(Some(v)) if v.content_hash == content_hash(&o.new_text) => v.id,
        _ => REMOVED.to_string(),
    }
}

/// Run `steps`, one operation's steps after another's. `after_op` is told as each operation's steps finish.
fn run_steps(
    state: &AppState,
    owner_id: &str,
    dir: &Path,
    steps: &[Step],
    source: &str,
    detail_of: &dyn Fn(&str) -> String,
    mut after_op: impl FnMut(&str) -> Result<(), String>,
) -> Result<(), String> {
    let mut i = 0;
    while i < steps.len() {
        let op_id = steps[i].op_id.clone();
        while i < steps.len() && steps[i].op_id == op_id {
            run_step(state, owner_id, dir, &steps[i], source, &detail_of(&op_id))?;
            i += 1;
        }
        after_op(&op_id)?;
    }
    Ok(())
}

fn publish(state: &AppState, owner_id: &str) {
    state.broker.publish_event_for::<crate::backend::mps_events::AgentMemoryChanged>(owner_id, &(), vec![], 0);
}

/// The owner and the folder a dream's files are in.
fn place(state: &AppState, d: &Dream, label: &str) -> Result<(String, std::path::PathBuf), String> {
    if d.agent_id.is_empty() {
        return Err(format!("{label}: the dream names no agent"));
    }
    let owner = SelfOwner::Uid(&d.agent_id);
    let owner_id = owner.owner_id(&state.mstore).map_err(|e| format!("{label}: {e}"))?;
    let dir = owner.dir_for_write(&state.mstore).map_err(|e| format!("{label}: {e}"))?;
    Ok((owner_id, dir))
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

/// Who decided a dream no person decided.
pub(crate) const AUTO: &str = "auto";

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
    let (owner_id, dir) = place(state, &dream, L)?;
    // An operation a check refused is recorded and never applied by a pass.
    let checks = state.id_store.dream_checks(dream_id).map_err(|e| format!("{L}: store: {e}"))?;
    let is_refused = |op_id: &str| checks.iter().any(|c| c.op_id == op_id && c.outcome == verdict::REFUSED);
    // An apply that stopped half way is resumed: only the operations not yet applied are planned, and of those only the
    // steps not yet done run.
    let todo: Vec<DreamOp> = ops.iter().filter(|o| o.applied_version_id.is_empty() && !is_refused(&o.id)).cloned().collect();
    if todo.is_empty() && !ops.is_empty() && ops.iter().all(|o| o.applied_version_id.is_empty()) {
        return Err(format!("{L}: no operation of this dream may be applied"));
    }
    let heads = read_heads(&dir, &todo).map_err(|e| format!("{L}: {e}"))?;
    let steps = match plan_apply(&todo, &|f| heads.get(f).cloned().flatten()) {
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
    // From here files may change: an error is no longer "nothing happened".
    *wrote = n > 0;
    let result = run_steps(
        state,
        &owner_id,
        &dir,
        &steps,
        "dream",
        &|op_id| json!({ "dream_id": dream.id, "op_id": op_id }).to_string(),
        |op_id| match todo.iter().find(|o| o.id == op_id) {
            Some(o) => state
                .id_store
                .dream_op_set_applied(op_id, &note_for(state, &owner_id, o))
                .map(|_| ())
                .map_err(|e| format!("store: {e}")),
            None => Ok(()),
        },
    );
    publish(state, &owner_id);
    result.map_err(|e| format!("{L}: stopped part way ({e}); apply again to finish"))?;
    // An operation whose steps were all done already (by the run that stopped) has none left to run: note it now.
    for o in &todo {
        state.id_store.dream_op_set_applied(&o.id, &note_for(state, &owner_id, o)).map_err(|e| format!("{L}: store: {e}"))?;
    }
    let to = if ops.iter().any(|o| is_refused(&o.id)) { dstate::PARTLY } else { dstate::APPLIED };
    move_to(state, &dream, from, to, decided_by, now_ms, L)?;
    Ok(Ran::Done { steps: n })
}

/// Reject a `ready` dream: nothing is written. A half-applied dream cannot be rejected.
pub(crate) fn dream_reject_impl(state: &AppState, dream_id: &str, decided_by: &str, now_ms: i64) -> Result<(), String> {
    const L: &str = "dream.reject";
    let lock = decision_lock(dream_id);
    let _one = guard(&lock);
    let (dream, ops) = load_any(state, dream_id, L)?;
    if ops.iter().any(|o| !o.applied_version_id.is_empty()) {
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

/// Revert an `applied` dream: each file back as the pass read it, as new versions (`revert`), while each file is still
/// what the dream left. `Stale` names a file that was edited since: nothing is changed.
pub(crate) fn dream_revert_impl(state: &AppState, dream_id: &str, decided_by: &str, now_ms: i64) -> Result<Ran, String> {
    const L: &str = "dream.revert";
    let lock = decision_lock(dream_id);
    let _one = guard(&lock);
    let (dream, ops) = load(state, dream_id, L)?;
    if !dstate::is_applied(&dream.state) {
        return Err(format!("{L}: the dream is {}, not applied", dream.state));
    }
    let (owner_id, dir) = place(state, &dream, L)?;
    let heads = read_heads(&dir, &ops).map_err(|e| format!("{L}: {e}"))?;
    let steps = match plan_revert(&ops, &|f| heads.get(f).cloned().flatten()) {
        Plan::Ready(s) => s,
        Plan::Stale(files) => return Ok(Ran::Stale(files)),
        Plan::Malformed(why) => return Err(format!("{L}: {why}")),
    };
    let n = steps.len();
    let result = run_steps(
        state,
        &owner_id,
        &dir,
        &steps,
        "revert",
        &|_| json!({ "reverted_dream": dream.id }).to_string(),
        |_| Ok(()),
    );
    publish(state, &owner_id);
    result.map_err(|e| format!("{L}: stopped part way ({e}); revert again to finish"))?;
    move_to(state, &dream, &dream.state, dstate::REVERTED, decided_by, now_ms, L)?;
    Ok(Ran::Done { steps: n })
}

#[cfg(test)]
#[path = "tests/dream_exec_tests.rs"]
mod tests;
