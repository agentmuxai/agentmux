// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The Kanban actions of a connected assistant that change a task: `claim`, `update`, `complete`, `release` and `ask`.
//!
//! The assistant works as an agent of its own: it holds a task under its connection's name, and every step is recorded in
//! the task's history under that name, never the person's. What it may touch is only its own board; a lease is two hours,
//! because a session in a vendor's cloud cannot send a heartbeat on a timer, and any `update` renews it; at most two
//! tasks are held at once.

use serde_json::{json, Value};

use super::entry::Entry;
use super::gate::{find, Answer, UNTRUSTED_NOTE};
use crate::backend::storage::work_board::CardUpdate;
use crate::backend::storage::work_queue::{work_state, ClaimFilter, WorkItem};
use crate::server::work_tasks::{clean, finish, record, text_too_long};
use crate::server::AppState;

/// How long a held task stays the assistant's without any sign of life.
const LEASE_MS: i64 = 2 * 60 * 60 * 1000;
/// The most tasks one connection holds at once.
const MAX_HELD: usize = 2;

/// The task on the connection's board that `id` names: its work id, or why not. Another board's task and a task that
/// does not exist answer the same.
fn locate(state: &AppState, entry: &Entry, id: &str) -> Result<String, Answer> {
    let id = id.trim();
    if id.is_empty() {
        return Err(Answer::refused("id is required: the task's number, for example 12"));
    }
    match find(state, entry, id) {
        Ok(Some(raw)) => match raw.get("id").and_then(Value::as_str) {
            Some(work_id) if !work_id.is_empty() => Ok(work_id.to_string()),
            _ => Err(Answer::refused("no such task on your board")),
        },
        Ok(None) => Err(Answer::refused("no such task on your board")),
        Err(e) => Err(Answer::refused(format!("could not read the board: {e}"))),
    }
}

/// The task, when this connection holds it now.
fn held(state: &AppState, entry: &Entry, id: &str) -> Result<(String, WorkItem), Answer> {
    let work_id = locate(state, entry, id)?;
    match state.work_store.work_queue_get(&work_id) {
        Ok(Some(item))
            if item.claimed_by == entry.holder() && matches!(item.state.as_str(), work_state::CLAIMED | work_state::BLOCKED) =>
        {
            Ok((work_id, item))
        }
        _ => Err(Answer::refused("you do not hold this task: claim it first (claim, with its id)")),
    }
}

/// The text of an argument, cleaned and bounded, or the refusal.
fn text_arg(args: &serde_json::Map<String, Value>, key: &str, required: bool) -> Result<String, Answer> {
    let text = args.get(key).and_then(Value::as_str).map(clean).unwrap_or_default();
    if let Some(why) = text_too_long(key, &text) {
        return Err(Answer::refused(why));
    }
    if required && text.is_empty() {
        return Err(Answer::refused(format!("{key} is required")));
    }
    Ok(text)
}

fn changed(state: &AppState) {
    crate::server::work_queue::publish_changed(state);
}

pub(super) fn claim(state: &AppState, entry: &Entry, id: &str) -> Answer {
    let work_id = match locate(state, entry, id) {
        Ok(w) => w,
        Err(a) => return a,
    };
    let holder = entry.holder();
    let mine = state.work_store.work_queue_claimed_by(&holder, "").unwrap_or_default();
    if mine.len() >= MAX_HELD {
        return Answer::refused(format!("you already hold {MAX_HELD} tasks: complete or release one first"));
    }
    let filter = ClaimFilter { agent_id: holder, ..Default::default() };
    let now = agentmux_common::time::now_ms();
    match state.work_store.work_claim_one(&work_id, &filter, now, LEASE_MS) {
        Ok(Some((item, before))) => {
            record(state, &work_id, &entry.actor(), "agent", "claimed", &before, work_state::CLAIMED, "");
            changed(state);
            Answer::ok(format!(
                "{UNTRUSTED_NOTE}\n{}",
                json!({ "state": item.state, "title": item.title, "payload": item.payload, "lease": "2 hours, renewed by update" })
            ))
        }
        Ok(None) => Answer::refused("this task cannot be claimed now: it is not open, it waits on another task, or it is aimed at someone else"),
        Err(e) => Answer::refused(format!("could not claim: {e}")),
    }
}

pub(super) fn update(state: &AppState, entry: &Entry, id: &str, args: &serde_json::Map<String, Value>) -> Answer {
    let (work_id, item) = match held(state, entry, id) {
        Ok(h) => h,
        Err(a) => return a,
    };
    let note = match text_arg(args, "note", true) {
        Ok(n) => n,
        Err(a) => return a,
    };
    let now = agentmux_common::time::now_ms();
    let _ = state.work_store.work_card_ensure(&work_id, now);
    let card = CardUpdate { note: Some(format!("{}: {note}", entry.actor())), ..Default::default() };
    if let Err(e) = state.work_store.work_card_update(&work_id, &card, now) {
        return Answer::refused(format!("could not write the note: {e}"));
    }
    // Any update shows the session is alive: the lease is renewed.
    let _ = state.work_store.work_extend_lease(&work_id, item.attempts, now, LEASE_MS);
    record(state, &work_id, &entry.actor(), "agent", "updated", &item.state, &item.state, &note);
    changed(state);
    Answer::ok("noted; the lease is renewed for two hours".to_string())
}

pub(super) async fn complete(state: &AppState, entry: &Entry, id: &str, args: &serde_json::Map<String, Value>) -> Answer {
    let (work_id, item) = match held(state, entry, id) {
        Ok(h) => h,
        Err(a) => return a,
    };
    let result = match text_arg(args, "result", true) {
        Ok(r) => r,
        Err(a) => return a,
    };
    // The same finish as the agents' own `complete`: to Review when the task needs review, else done. The answer is
    // cut down to the state: what `finish` adds (the agent's next task) is not the assistant's to see.
    let (status, axum::response::Json(body)) = finish(state, None, &work_id, &entry.holder(), item.attempts, &result, None).await;
    if status.is_success() {
        let to = body.get("state").and_then(Value::as_str).unwrap_or("done");
        Answer::ok(format!("handed in; the task is now {to}"))
    } else {
        Answer::refused("could not hand it in: the task changed meanwhile; read it again")
    }
}

pub(super) fn release(state: &AppState, entry: &Entry, id: &str, args: &serde_json::Map<String, Value>) -> Answer {
    let (work_id, item) = match held(state, entry, id) {
        Ok(h) => h,
        Err(a) => return a,
    };
    let reason = match text_arg(args, "reason", true) {
        Ok(r) => r,
        Err(a) => return a,
    };
    let now = agentmux_common::time::now_ms();
    match state.work_store.work_queue_release(&work_id, &entry.holder(), "", item.attempts, &reason, now) {
        Ok(Some(_)) => {
            record(state, &work_id, &entry.actor(), "agent", "released", &item.state, work_state::OPEN, &reason);
            changed(state);
            Answer::ok("released; the task is back on the board".to_string())
        }
        Ok(None) => Answer::refused("could not release: the task changed meanwhile; read it again"),
        Err(e) => Answer::refused(format!("could not release: {e}")),
    }
}

pub(super) fn ask(state: &AppState, entry: &Entry, id: &str, args: &serde_json::Map<String, Value>) -> Answer {
    let (work_id, item) = match held(state, entry, id) {
        Ok(h) => h,
        Err(a) => return a,
    };
    let question = match text_arg(args, "question", true) {
        Ok(q) => q,
        Err(a) => return a,
    };
    let now = agentmux_common::time::now_ms();
    match state.work_store.work_ask(&work_id, &entry.holder(), "", item.attempts, now) {
        Ok(Some(_)) => {
            let _ = state.work_store.work_card_ensure(&work_id, now);
            let _ = state.work_store.work_card_set_question(&work_id, &question, now);
            record(state, &work_id, &entry.actor(), "agent", "asked", work_state::CLAIMED, work_state::BLOCKED, &question);
            changed(state);
            Answer::ok("asked; the task waits for an answer and stays yours".to_string())
        }
        Ok(None) => Answer::refused("could not ask: the task changed meanwhile; read it again"),
        Err(e) => Answer::refused(format!("could not ask: {e}")),
    }
}
