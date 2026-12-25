// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The server side of a card's "done means" points (SPEC_KANBAN_DONE_MEANS_2026_12_22.md §5, §6): filing them, what a
//! hand-in comes to, the rounds of going back, and the wait in Review for a check to turn true.

use std::path::Path;
use std::time::Duration;

use serde_json::{json, Value};

use crate::backend::reactive::sanitize::quote_in_system_note;
use crate::backend::storage::store::Store;
use crate::backend::storage::work_board::BoardTask;
use crate::backend::storage::work_done::{Answer, Judged, MAX_ROUNDS};
use crate::backend::storage::work_done_rules::{parse_points, points_named, words, PointKind};
use crate::backend::storage::work_queue::{work_state, WorkItem};

use super::work_tasks::{clean, record};
use super::AppState;

/// How often the cards waiting on a check are looked at.
const SETTLE_EVERY: Duration = Duration::from_secs(30);

/// The actor of what AgentMux does itself.
const AGENTMUX: &str = "agentmux";

/// The points a request filed, checked before anything is written. `None` when it named none.
pub(crate) fn parse_done_when(given: Option<&[Value]>) -> Result<Option<Vec<(PointKind, String)>>, String> {
    let Some(given) = given else { return Ok(None) };
    Ok(Some(parse_points(given)?.into_iter().map(|(kind, text)| (kind, clean(&text))).collect()))
}

/// Put `points` on a task and say so in its history. Answers with the numbered lines.
pub(crate) fn set_points(
    state: &AppState,
    work_id: &str,
    points: &[(PointKind, String)],
    (actor, actor_kind): (&str, &str),
    by_holder: bool,
) -> Result<Vec<String>, String> {
    let store = &state.work_store;
    store.work_done_set(work_id, points, by_holder).map_err(|e| e.to_string())?;
    let lines = store.work_done_lines(work_id).map_err(|e| e.to_string())?;
    let at = store.work_queue_get(work_id).ok().flatten().map(|i| i.state).unwrap_or_default();
    let body = if lines.is_empty() { "done means: cleared".to_string() } else { format!("done means: {}", lines.join("; ")) };
    record(state, work_id, actor, actor_kind, "edited", &at, &at, &body);
    Ok(lines)
}

/// After a hand-in went through: keep what the holder said, and tell the filer of one that said nothing.
pub(super) fn handed_in(state: &AppState, task: &BoardTask, judged: &Judged, agent_id: &str, now: i64) {
    let store = &state.work_store;
    if let Err(e) = store.work_done_record(&task.item.id, &task.card.board_id, judged, agent_id, now) {
        tracing::warn!(task = %task.item.id, error = %e, "kanban: what a hand-in said about its points was not kept");
    }
    if *judged != Judged::Unanswered {
        return;
    }
    let filer = if task.item.created_by_uid.is_empty() { &task.item.created_by } else { &task.item.created_by_uid };
    let note = format!(
        "Task {} was handed in by {agent_id} without saying whether its \"done means\" points are met. It waits in Review: check them, then Tasks accept or send_back (id {}).",
        task.card.name(),
        task.card.id_arg()
    );
    say(state, filer, &note);
}

/// A note from AgentMux to an agent that is running; nobody else hears it. What a note quotes (a reason, a point's words,
/// a title, a name) is an agent's text, so every note goes in as one line that can open no mark of its own.
fn say(state: &AppState, agent: &str, note: &str) {
    if agent.is_empty() {
        return;
    }
    if let Err(e) = state.reactive_handler.deliver_system_note(agent, &quote_in_system_note(note)) {
        tracing::debug!(error = %e, "kanban: a note about a task's points was not delivered");
    }
}

/// The holder of a task, by UID when it has one.
fn holder(item: &WorkItem) -> &str {
    if item.claimed_by_uid.is_empty() {
        &item.claimed_by
    } else {
        &item.claimed_by_uid
    }
}

/// The ids of the points a send-back is about: marked failed, failing their check, or named in the reason.
fn failed_points(store: &Store, work_id: &str, reason: &str) -> Result<Vec<i64>, String> {
    let points = store.work_done_points(work_id).map_err(|e| e.to_string())?;
    let mut failed = store.work_done_failed(work_id).map_err(|e| e.to_string())?;
    for number in points_named(reason) {
        if let Some(p) = points.get(number - 1) {
            if !failed.contains(&p.id) {
                failed.push(p.id);
            }
        }
    }
    Ok(failed)
}

/// Count a send-back against the points it is about. On the third round for one point the task goes on hold instead and the
/// holder's leader is told: `Some` with the answer, and the caller sends nothing back.
pub(crate) fn count_round(state: &AppState, t: &BoardTask, (actor, actor_kind): (&str, &str), reason: &str, now: i64) -> Result<Option<Value>, String> {
    let store = &state.work_store;
    let id = &t.item.id;
    let failed = failed_points(store, id, reason)?;
    let Some(round) = store.work_done_round(id, &failed, reason).map_err(|e| e.to_string())? else { return Ok(None) };
    if !round.hold {
        return Ok(None);
    }
    let moved = store.work_done_hold(id, now).map_err(|e| e.to_string())?.ok_or("it moved meanwhile")?;
    let why = format!("sent back {MAX_ROUNDS} times on the same point: {reason}");
    record(state, id, actor, actor_kind, "held", &moved.from, &moved.to, &why);
    let told = format!("it was sent back {MAX_ROUNDS} times on the same point. The last reason given: \"{reason}\"");
    say(state, holder(&t.item), &format!("Task {} is on hold, not yours to redo: {told}", t.card.name()));
    let note = format!(
        "{} could not meet a point of task {} \"{}\" in {MAX_ROUNDS} rounds, so it is on hold. {reason}",
        t.item.claimed_by,
        t.card.name(),
        t.item.title
    );
    if !crate::backend::worker_notes::tell_leader_held(&state.mstore, &t.item.claimed_by_uid, &note, &format!("done-rounds-{id}")) {
        tracing::info!(task = %id, "kanban: no leader to tell that a task is on hold after its rounds");
    }
    super::work_queue::publish_changed(state);
    Ok(Some(json!({ "ok": true, "held": true, "why": why })))
}

/// Whether the agent holding `item` runs in another AgentMux on this computer.
fn held_elsewhere(item: &WorkItem, shared: Option<&Path>) -> bool {
    let Some(shared) = shared else { return false };
    let own = crate::backend::reactive::registry::local_channel_id();
    crate::backend::reactive::registry::list_all_shared(shared).iter().any(|e| {
        let theirs = if item.claimed_by_uid.is_empty() {
            !item.claimed_by.is_empty() && e.agent_id == item.claimed_by
        } else {
            e.uid == item.claimed_by_uid
        };
        theirs && e.channel != own && e.srv_alive()
    })
}

/// The points among `ids` as "point N (words)".
fn named(store: &Store, work_id: &str, ids: &[i64]) -> Result<String, String> {
    let points = store.work_done_points(work_id).map_err(|e| e.to_string())?;
    let named = points.iter().enumerate().filter(|(_, p)| ids.contains(&p.id)).map(|(i, p)| format!("point {} ({})", i + 1, words(p)));
    Ok(named.collect::<Vec<_>>().join(", "))
}

/// Send a task in Review back to its holder because AgentMux itself found a point not met. `here`: the holder runs in
/// this AgentMux.
fn send_back_for_checks(state: &AppState, t: &BoardTask, reason: &str, here: bool, now: i64) -> Result<(), String> {
    if count_round(state, t, (AGENTMUX, "system"), reason, now)?.is_some() {
        return Ok(());
    }
    let store = &state.work_store;
    let moved = if here {
        store.work_send_back(&t.item.id, now, super::app_api::kanban::LEASE_MS)
    } else {
        store.work_send_back_waiting(&t.item.id, now)
    };
    let moved = moved.map_err(|e| e.to_string())?.ok_or("it moved meanwhile")?;
    record(state, &t.item.id, AGENTMUX, "system", "sent_back", &moved.from, &moved.to, reason);
    if here {
        let note = format!(
            "Task {} \"{}\" was sent back: {reason}. Fix that before anything else, then hand it in again (id {}, attempt {}).",
            t.card.name(),
            t.item.title,
            t.card.id_arg(),
            t.item.attempts
        );
        say(state, holder(&t.item), &note);
    }
    Ok(())
}

/// Look at one card waiting on a check: close it when the check turns true, send it back when its checks fail, and tell the
/// holder once when its pull request closed unmerged.
///
/// Every AgentMux sharing this store looks. A send-back is for the one that has the holder, or for any of them when the
/// holder runs in none.
fn settle(state: &AppState, work_id: &str, shared: Option<&Path>, now: i64) -> Result<bool, String> {
    let store = &state.work_store;
    let Some(t) = store.work_board_get(work_id).map_err(|e| e.to_string())? else { return Ok(false) };
    let failed = store.work_done_failed(work_id).map_err(|e| e.to_string())?;
    let unmet = store.work_done_unmet(work_id).map_err(|e| e.to_string())?;
    let regs = state.reactive_handler.list_agents();
    let here = super::app_api::kanban::holder_of(&regs, &t.item).is_some_and(super::app_api::kanban::alive);
    if !failed.is_empty() {
        // Whoever ends the wait is the one that sends it back, so a round is counted once.
        if (!here && held_elsewhere(&t.item, shared)) || !store.work_done_end_wait(work_id).map_err(|e| e.to_string())? {
            return Ok(false);
        }
        let reason = format!("{} not met: the checks fail or a reviewer failed it", named(store, work_id, &failed)?);
        send_back_for_checks(state, &t, &reason, here, now)?;
        return Ok(true);
    }
    if unmet.is_empty() {
        if !store.work_done_end_wait(work_id).map_err(|e| e.to_string())? {
            return Ok(false);
        }
        // One that asked for a review, or was reopened, stays there, now waiting on the person.
        if !t.card.review_required && !store.work_reopened(work_id).map_err(|e| e.to_string())? {
            if let Some(m) = store.work_accept(work_id, now).map_err(|e| e.to_string())? {
                record(state, work_id, AGENTMUX, "system", "completed", &m.from, &m.to, "its checks are met");
                crate::backend::kanban::notify_unlocked(store, &state.mstore, work_id);
            }
        }
        return Ok(true);
    }
    let closed = t.card.prs.iter().filter(|p| p.may_close() && p.state == "closed").map(|p| format!("{}#{}", p.repo, p.number)).collect::<Vec<_>>();
    let open = t.card.prs.iter().any(|p| p.may_close() && p.state == "open");
    if here && !open && !closed.is_empty() && store.work_done_tell_closed(work_id, &closed.join(",")).map_err(|e| e.to_string())? {
        let note = format!(
            "Task {} waits on a pull request that closed without merging ({}). If the work landed in another one, link it (Tasks update, links.pr); else release the task.",
            t.card.name(),
            closed.join(", ")
        );
        say(state, holder(&t.item), &note);
    }
    Ok(false)
}

/// Every card waiting on a check. True when one moved.
pub(crate) fn settle_all(state: &AppState, now: i64) -> bool {
    settle_all_beside(state, crate::registry::resolve_shared_reactive_dir().as_deref(), now)
}

/// [`settle_all`], reading `shared` for the agents of the other AgentMux on this computer.
fn settle_all_beside(state: &AppState, shared: Option<&Path>, now: i64) -> bool {
    let ids = state.work_store.work_done_waiting().unwrap_or_default();
    let mut changed = false;
    for id in ids {
        match settle(state, &id, shared, now) {
            Ok(moved) => changed |= moved,
            Err(e) => tracing::warn!(task = %id, error = %e, "kanban: a task waiting on a check was not settled"),
        }
    }
    changed
}

/// Start the loop over the cards waiting on a check.
pub(crate) fn install(state: AppState) {
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(SETTLE_EVERY).await;
            if settle_all(&state, agentmux_common::time::now_ms()) {
                super::work_queue::publish_changed(&state);
            }
        }
    });
}

/// A reviewer marked a point failed (`Factory gate_mark`): the task goes back to its holder with the reason.
pub(crate) async fn marked_failed(state: &AppState, work_id: &str, by: &str, note: &str) -> Result<(), String> {
    let store = &state.work_store;
    let Some(t) = store.work_board_get(work_id).map_err(|e| e.to_string())? else { return Ok(()) };
    let reason = if note.is_empty() { "a reviewer marked a point not met".to_string() } else { note.to_string() };
    let now = agentmux_common::time::now_ms();
    match t.item.state.as_str() {
        work_state::REVIEW => {
            let regs = state.reactive_handler.list_agents();
            let by = super::app_api::kanban::Decider { actor: by, kind: "delegate", own_work: false };
            super::app_api::kanban::send_back_task(state, &regs, &t, &by, &reason, now).await?;
        }
        work_state::CLAIMED | work_state::BLOCKED => {
            if count_round(state, &t, (by, "delegate"), &reason, now)?.is_none() {
                // It is with its holder already: the mark has done its work, and would refuse the next hand-in.
                store.factory_gate_reset_task(work_id, now).map_err(|e| e.to_string())?;
                say(state, holder(&t.item), &format!("Task {}: {by} marked a point not met. The reason given: \"{reason}\"", t.card.name()));
            }
        }
        _ => {}
    }
    super::work_queue::publish_changed(state);
    Ok(())
}

/// Why a task may not move to done because of its points, if it may not.
pub(crate) fn unmet_refusal(store: &Store, work_id: &str) -> Option<String> {
    let unmet = store.work_done_unmet(work_id).ok()?;
    (!unmet.is_empty()).then(|| format!("not met: {}", unmet.join(", ")))
}

/// The answers of a hand-in, cleaned like any text an agent wrote.
pub(super) fn cleaned(done: Option<Vec<Answer>>) -> Option<Vec<Answer>> {
    done.map(|list| list.into_iter().map(|a| Answer { point: a.point, evidence: clean(&a.evidence) }).collect())
}

#[cfg(test)]
#[path = "work_done_tests.rs"]
mod tests;
