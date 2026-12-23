// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
//! An agent's side of shared boards on the MuxAPI (`POST /agentmux/work/boards` with `share_on`, `share_off`,
//! `share_preview`, `share_status`), and what an answer says when a card went onto a shared board. An agent switches
//! sharing and the board says it did; letting a computer in is the person's alone, in the Kanban.

use serde_json::{json, Value};

use agentmux_common::time::now_ms;

use super::remote_ops::board_share;
use super::AppState;

/// The computers in a preview, as words.
fn sent_words(preview: &Value) -> (i64, String) {
    let cards = preview["cards"].as_i64().unwrap_or(0);
    let names: Vec<&str> = preview["computers"].as_array().map(|c| c.iter().filter_map(Value::as_str).collect()).unwrap_or_default();
    let to = match names.is_empty() {
        true => "the person's other computers when they are next seen (none is now)".to_string(),
        false => names.join(", "),
    };
    (cards, to)
}

/// Where every board `who` sees stands, in words. Only the words: the pane's own status names every board and waiting
/// computer, which an agent left off a board's list is not to be told.
async fn status(state: &AppState, who: Option<(&str, &str)>) -> Result<Value, String> {
    let reading = state.clone();
    let status = tokio::task::spawn_blocking(move || board_share::status(&reading)).await.map_err(|e| e.to_string())??;
    let boards = state.work_store.work_boards_list(true, now_ms()).map_err(|e| e.to_string())?;
    let seen = |id: &str| boards.iter().find(|b| b.id == id && who.map_or(true, |(a, u)| b.visible_to(a, u)));
    let mut lines = Vec::new();
    for row in status["boards"].as_array().into_iter().flatten() {
        let Some(b) = seen(row["board"].as_str().unwrap_or_default()) else { continue };
        let on = row["on"].as_bool() == Some(true);
        let by = match row["by"].as_str() {
            Some("") => format!(", switched {} by the person", if on { "on" } else { "off" }),
            Some(agent) => format!(", switched {} by {agent}", if on { "on" } else { "off" }),
            None => ", joined from another computer".to_string(),
        };
        let now = match on {
            true => format!("shared with {} other computer(s)", row["computers"].as_i64().unwrap_or(0)),
            false => "not shared".to_string(),
        };
        lines.push(format!("{}: {now}{by}", b.slug));
    }
    for row in status["waiting"].as_array().into_iter().flatten() {
        let Some(b) = seen(row["board"].as_str().unwrap_or_default()) else { continue };
        let computer = row["label"].as_str().unwrap_or("a computer");
        lines.push(format!("{computer} waits to join {}: the person lets it in, in the Kanban", b.slug));
    }
    if lines.is_empty() {
        lines.push("No board is shared with other computers.".to_string());
    }
    Ok(json!({ "ok": true, "note": lines.join("\n") }))
}

/// One sharing move by an agent named `actor`. `who` is its id and UID, to hold it to the boards it sees.
pub(super) async fn share_act(state: &AppState, who: Option<(&str, &str)>, actor: &str, what: &str, board: Option<&str>) -> Result<Value, String> {
    if what == "status" {
        return status(state, who).await;
    }
    let key = board.map(str::trim).filter(|k| !k.is_empty()).ok_or("which board? name it with board")?;
    let board = super::work_tasks::pick_board(state, Some(key), who, false)?;
    let slug = board.slug.clone();
    let note = match what {
        "preview" => {
            let (cards, to) = sent_words(&board_share::preview(state, &board.id).await?);
            format!("Sharing board {slug} would send its {cards} card(s) to {to}. Nothing was changed.")
        }
        "on" => {
            let (cards, to) = sent_words(&board_share::preview(state, &board.id).await?);
            let (held, id, by) = (state.clone(), board.id.clone(), actor.to_string());
            tokio::task::spawn_blocking(move || board_share::turn_on(&held, &id, &by)).await.map_err(|e| e.to_string())??;
            super::work_queue::publish_changed(state);
            format!("Board {slug} is shared now, and shows that you switched it on. Its {cards} card(s) go to {to}.")
        }
        "off" => {
            let (held, id, by) = (state.clone(), board.id.clone(), actor.to_string());
            tokio::task::spawn_blocking(move || board_share::turn_off(&held, &id, &by)).await.map_err(|e| e.to_string())??;
            super::work_queue::publish_changed(state);
            format!("Sharing of board {slug} is off. Every card stays, here and on the other computers.")
        }
        other => return Err(format!("unknown board action share_{other:?}: share_on, share_off, share_preview or share_status")),
    };
    Ok(json!({ "ok": true, "note": note }))
}

/// `body` with `shared`, a sentence saying the card goes to other computers, when `board_id` is a shared board.
pub(super) async fn with_shared_note(state: &AppState, mut body: Value, board_id: &str) -> Value {
    let (held, id) = (state.clone(), board_id.to_string());
    if let Ok(Some(note)) = tokio::task::spawn_blocking(move || board_share::shared_note(&held, &id)).await {
        if let Some(map) = body.as_object_mut() {
            map.insert("shared".to_string(), Value::String(note));
        }
    }
    body
}
