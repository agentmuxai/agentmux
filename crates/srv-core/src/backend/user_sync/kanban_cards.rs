// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
//! The cards of other machines on a shared board, as this machine shows them. They are read from what was taken
//! ([`super::kanban_take`]) and never enter the task queue. Every name on one says which machine it is from, so no
//! agent of that machine is taken for one of this machine's, and nothing on one reads as this machine's person.

use rusqlite::{params, Connection};
use serde_json::{Map, Value};

use super::kanban_share;
use crate::backend::storage::work_board::{requested, BoardTask, ChecklistItem, WorkCard};
use crate::backend::storage::work_queue::WorkItem;
use crate::backend::vault::sharing::clean_label;

/// A card of another machine and the name that machine goes by.
pub struct Theirs {
    pub task: BoardTask,
    pub home: String,
}

fn text(fields: &Map<String, Value>, key: &str) -> String {
    fields.get(key).and_then(Value::as_str).unwrap_or_default().to_string()
}

fn number(fields: &Map<String, Value>, key: &str) -> i64 {
    fields.get(key).and_then(Value::as_i64).unwrap_or(0)
}

/// A name another machine wrote, as it is said here: its agent, or its person.
fn of_theirs(name: &str, label: &str) -> String {
    let name = clean_label(name);
    if name.is_empty() {
        String::new()
    } else if name == requested::OPERATOR {
        format!("the person on {label}")
    } else {
        format!("{name}@{label}")
    }
}

fn item(id: &str, f: &Map<String, Value>, label: &str, updated_at: i64) -> WorkItem {
    let creator = of_theirs(&text(f, "created_by"), label);
    WorkItem {
        id: id.to_string(),
        title: text(f, "title"),
        payload: text(f, "payload"),
        kind: text(f, "kind"),
        target_agent: of_theirs(&text(f, "target_agent"), label),
        target_group: text(f, "target_group"),
        priority: number(f, "priority"),
        state: text(f, "state"),
        claimed_by: of_theirs(&text(f, "claimed_by"), label),
        target_agent_uid: String::new(),
        claimed_by_uid: String::new(),
        claim_expires: None,
        attempts: number(f, "attempts"),
        max_attempts: number(f, "max_attempts"),
        created_by: creator,
        created_by_uid: String::new(),
        created_at: number(f, "created_at"),
        updated_at,
        not_before: f.get("not_before").and_then(Value::as_i64),
        result: text(f, "result"),
    }
}

fn card(f: &Map<String, Value>, label: &str, updated_at: i64) -> WorkCard {
    let filed = text(f, "filed_by");
    let filed = if filed.is_empty() { text(f, "created_by") } else { filed };
    let checklist: Vec<ChecklistItem> = serde_json::from_str(&text(f, "checklist")).unwrap_or_default();
    WorkCard {
        num: number(f, "num"),
        repo: text(f, "repo"),
        branch: text(f, "branch"),
        pr_url: text(f, "pr_url"),
        rank: f.get("rank").and_then(Value::as_f64),
        review_required: number(f, "review_required") != 0,
        checklist,
        question: text(f, "question"),
        note: text(f, "note"),
        requested_by: of_theirs(&text(f, "requested_by"), label),
        requested_by_kind: requested::OTHER.to_string(),
        // Never the other machine's person's words: here nobody said them.
        request_text: String::new(),
        filed_by: of_theirs(&filed, label),
        updated_at,
        ..Default::default()
    }
}

/// The cards of other machines on `board` (a board's id), or on every shared board.
pub fn theirs(conn: &Connection, board: Option<&str>) -> rusqlite::Result<Vec<Theirs>> {
    if !kanban_share::any(conn) {
        return Ok(Vec::new());
    }
    let mut stmt = conn.prepare(
        "SELECT r.work_id, r.fields, r.updated_at, b.id, b.slug, b.is_default FROM db_sync_kanban_remote r
           JOIN db_boards b ON b.id = r.board
          WHERE r.home != '' AND (?1 = '' OR r.board = ?1)",
    )?;
    let rows = stmt.query_map(params![board.unwrap_or("")], |r| {
        Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, i64>(2)?, r.get::<_, String>(3)?, r.get::<_, String>(4)?, r.get::<_, i64>(5)? != 0))
    })?;
    let mut out = Vec::new();
    for row in rows {
        let (id, fields, updated_at, board_id, slug, default) = row?;
        let fields: Map<String, Value> = serde_json::from_str(&fields).unwrap_or_default();
        let home = clean_label(&text(&fields, "label"));
        let home = if home.is_empty() { "another computer".to_string() } else { home };
        let mut card = card(&fields, &home, updated_at);
        card.task_ref = if default { format!("#{}", card.num) } else { format!("{slug}#{}", card.num) };
        card.board_id = board_id;
        card.board = slug;
        out.push(Theirs { task: BoardTask { item: item(&id, &fields, &home, updated_at), card }, home });
    }
    Ok(out)
}

/// The other machine's card that `key` names, by its id or its ref (`work#12`).
pub fn find(conn: &Connection, key: &str) -> Option<Theirs> {
    let key = key.trim();
    theirs(conn, None).ok()?.into_iter().find(|t| t.task.item.id == key || t.task.card.task_ref.eq_ignore_ascii_case(key))
}
