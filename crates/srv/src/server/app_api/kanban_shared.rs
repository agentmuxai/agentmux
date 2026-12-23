// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
//! The pane's side of shared boards: the other computers' cards in what it reads, and its moves on sharing and on
//! those cards. A card of another computer is changed only in what any member may edit; where it stands is its home's.

use super::*;
use crate::backend::storage::store::Store;
use crate::backend::storage::work_queue::work_state;
use crate::backend::user_sync::kanban_cards::{self, Theirs};
use crate::server::remote_ops::board_share;

/// One of another computer's cards as the pane reads it: it holds nothing here and says where it is from.
fn shaped(t: &Theirs) -> Value {
    let mut v = serde_json::to_value(&t.task.item).unwrap_or_else(|_| json!({}));
    v["card"] = serde_json::to_value(&t.task.card).unwrap_or_default();
    v["holder"] = Value::Null;
    v["home"] = Value::String(t.home.clone());
    versioned(summarized(v))
}

/// Adds the other computers' cards of `board` (every shared board for none) to a list, finished ones only since
/// `cutoff`. Returns how many it added.
pub(super) fn add_theirs(work: &Store, board: Option<&str>, cutoff: i64, tasks: &mut Vec<Value>) -> i64 {
    let Ok(conn) = work.conn().lock() else { return 0 };
    let before = tasks.len();
    let finished = [work_state::DONE, work_state::CANCELLED, work_state::FAILED];
    for t in kanban_cards::theirs(&conn, board).unwrap_or_default() {
        if !finished.contains(&t.task.item.state.as_str()) || t.task.item.updated_at >= cutoff {
            tasks.push(shaped(&t));
        }
    }
    (tasks.len() - before) as i64
}

/// Another computer's card as `kanban.task` answers it.
pub(super) fn their_task(state: &AppState, id: &str) -> Option<Value> {
    let conn = state.work_store.conn().lock().ok()?;
    let t = kanban_cards::find(&conn, id)?;
    Some(json!({ "task": shaped(&t), "events": [], "media": [] }))
}

/// The pane's moves that are about sharing, or about a card of another computer. None for every other move.
pub(super) async fn on_action(state: &AppState, req: &ActRequest, actor: &Actor) -> Option<Result<Value, String>> {
    if let Some(what) = req.action.strip_prefix("share_") {
        // These are the Kanban's own moves. Letting a computer in is the person's alone; an agent switches sharing with
        // the boards route (`Tasks board_share`), which names it on the board.
        if !actor.is_operator {
            let why = if what == "allow" { "only the person lets a computer in, in the Kanban" } else { "an agent does this with Tasks board_share" };
            return Some(Err(format!("{}: {why}", req.action)));
        }
        return Some(sharing(state, what, req.board.clone().unwrap_or_default(), req.machine.clone().unwrap_or_default()).await);
    }
    let id = req.id.as_deref()?;
    // A card of this computer by that id or ref comes first.
    if state.work_store.work_board_get(id).ok().flatten().is_some() {
        return None;
    }
    let found = {
        let conn = state.work_store.conn().lock().ok()?;
        kanban_cards::find(&conn, id)?
    };
    if req.action != "edit" || req.agent.is_some() || req.after.is_some() {
        return Some(Err(format!("{}'s home is {}: do that there. Its title, brief and priority can be edited here.", found.task.card.name(), found.home)));
    }
    let mut fields: Vec<(&str, Value)> = Vec::new();
    if let Some(title) = req.title.as_deref() {
        fields.push(("title", json!(clean(title))));
    }
    if let Some(payload) = req.payload.as_deref() {
        fields.push(("payload", json!(payload)));
    }
    if let Some(priority) = req.priority {
        fields.push(("priority", json!(priority)));
    }
    let (writing, task, board) = (state.clone(), found.task.item.id, found.task.card.board_id);
    let written = tokio::task::spawn_blocking(move || board_share::edit_theirs(&writing, &board, &task, &fields)).await;
    Some(written.map_err(|e| format!("kanban.act: {e}")).and_then(|done| done).map(|()| {
        changed(state);
        json!({ "ok": true })
    }))
}

async fn sharing(state: &AppState, what: &str, board: String, machine: String) -> Result<Value, String> {
    if what == "preview" {
        return board_share::preview(state, &board).await;
    }
    let (held, what) = (state.clone(), what.to_string());
    let done = tokio::task::spawn_blocking(move || match what.as_str() {
        "status" => board_share::status(&held),
        "on" => board_share::turn_on(&held, &board, "").map(|()| json!({ "ok": true })),
        "off" => board_share::turn_off(&held, &board, "").map(|()| json!({ "ok": true })),
        "allow" => board_share::allow(&held, &board, &machine).map(|()| json!({ "ok": true })),
        other => Err(format!("kanban.act: no such action share_{other}")),
    })
    .await
    .map_err(|e| format!("kanban.act: {e}"))?;
    changed(state);
    done
}
