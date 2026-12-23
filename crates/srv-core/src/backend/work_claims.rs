// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Whose work claims an agent holds, and giving them back. The agent teardown (`sagas/agent_teardown.rs`) and
//! the controller watchdog both release an agent's claims, so the rule and the release live here in the core;
//! `server::agent_resources` and the teardown re-export them under their old paths.

use crate::backend::storage::store::Store;
use crate::backend::storage::work_queue::{work_state, WorkItem};

/// Same holder rule as the store's release (`HOLDER_BY_UID`): by UID when
/// both sides have one, else by name.
pub fn holds_claim(claimed_by: &str, claimed_by_uid: &str, agent_id: &str, uid: Option<&str>) -> bool {
    match uid.filter(|u| !u.is_empty()) {
        Some(u) if !claimed_by_uid.is_empty() => claimed_by_uid == u,
        _ => !agent_id.is_empty() && claimed_by == agent_id,
    }
}

/// The agent's claimed work items (R7).
pub fn claims_held_by<'a>(items: &'a [WorkItem], agent_id: &str, uid: Option<&str>) -> Vec<&'a WorkItem> {
    items
        .iter()
        .filter(|w| w.state == work_state::CLAIMED && holds_claim(&w.claimed_by, &w.claimed_by_uid, agent_id, uid))
        .collect()
}

/// Give up the agent's claimed work items with `reason` (each counts as an
/// attempt), so they move now rather than when the 120 s lease expires, by the
/// same rules as an expired lease (`Store::work_queue_stopped`). How many went.
/// Blocking.
pub fn release_claims(work_store: &Store, mstore: &Store, a: &str, u: Option<&str>, reason: &str, now: i64) -> usize {
    let items = work_store.work_queue_claimed_by(a, u.unwrap_or("")).unwrap_or_default();
    let mut released = 0;
    for w in claims_held_by(&items, a, u) {
        if !matches!(work_store.work_queue_stopped(&w.id, &w.claimed_by, &w.claimed_by_uid, w.attempts, reason, now), Ok(true)) {
            continue;
        }
        released += 1;
        if work_store.work_queue_get(&w.id).ok().flatten().is_some_and(|i| i.state == work_state::REVIEW) {
            tell_leader_pr_open(mstore, work_store, w);
        }
    }
    released
}

/// The words of the note to the lead of a holder that stopped with a pull request of its task still open.
pub fn pr_open_note(holder: &str, title: &str, pr_url: &str) -> String {
    format!(
        "{holder} stopped while holding \"{title}\", whose pull request is still open ({pr_url}). The task is in Review, still {holder}'s: it closes when the pull request merges, and no claim gives it to another agent. If the pull request is approved and green, merge it; else {holder} or a new holder takes it up."
    )
}

/// Tell the lead (once: the task has left Claimed) that the holder stopped with the pull request open.
pub fn tell_leader_pr_open(mstore: &Store, work_store: &Store, gone: &WorkItem) {
    let Some(task) = work_store.work_board_get(&gone.id).ok().flatten() else { return };
    if gone.claimed_by_uid.is_empty() {
        return;
    }
    let note = pr_open_note(&gone.claimed_by, &task.item.title, &task.card.pr_url);
    let key = format!("pr-open-{}", gone.id);
    if !crate::backend::worker_notes::tell_leader_held(mstore, &gone.claimed_by_uid, &note, &key) {
        tracing::info!(target: "workqueue", task = %gone.id, "no leader to tell that the holder stopped with a pull request open");
    }
}
