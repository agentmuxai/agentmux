// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Cursor keeps composers in `globalStorage/state.vscdb` (SQLite key-value, one `composerData:<id>` row per
//! composer) and its indexed chat text in `globalStorage/conversation-search.db` (an FTS index). Both are
//! opened read-only and copied first when the editor holds them. A composer whose messages this build
//! cannot find is left out and the file says so — never guessed at.

use std::path::{Path, PathBuf};

use serde_json::Value;

use super::{blank, has_table, ms_of, open_sqlite, push, ParseReport, Parsed};
use crate::backend::move_in::session::{Role, Session};
use crate::backend::move_in::stores::Tool;

pub fn session_sources(global_storage: &Path, out: &mut Vec<PathBuf>) {
    for name in ["state.vscdb", "conversation-search.db"] {
        let db = global_storage.join(name);
        if db.is_file() {
            out.push(db);
        }
    }
}

pub fn parse(db: &Path) -> Result<Parsed, String> {
    let mut sessions = Vec::new();
    let warnings = parse_into(db, &mut |session| sessions.push(session))?;
    Ok(Parsed { sessions, warnings })
}

/// One session at a time; a database has no line records to skip, so its report names the chats instead.
pub fn parse_into(db: &Path, f: &mut dyn FnMut(Session)) -> Result<Vec<ParseReport>, String> {
    if db.file_name().and_then(|n| n.to_str()) == Some("state.vscdb") {
        composers(db, f)
    } else {
        search_index(db, f)?;
        Ok(Vec::new())
    }
}

/// The most chats a report names; its counts cover all of them.
const MAX_NAMED_CHATS: usize = 10;

/// One session per composer, from the JSON kept in `cursorDiskKV`.
fn composers(db: &Path, f: &mut dyn FnMut(Session)) -> Result<Vec<ParseReport>, String> {
    let sqlite = open_sqlite(db)?;
    let conn = &sqlite.conn;
    if !has_table(conn, "cursorDiskKV")? {
        return Err("not a Cursor state database (no cursorDiskKV table)".to_string());
    }
    let mut statement = conn
        .prepare("SELECT key, value FROM cursorDiskKV WHERE key LIKE 'composerData:%'")
        .map_err(|e| format!("the composer table could not be read: {e}"))?;
    let rows = statement
        .query_map([], |row| Ok((row.get::<_, String>(0)?, row.get::<_, rusqlite::types::Value>(1)?)))
        .map_err(|e| format!("the composer table could not be read: {e}"))?;
    let mut bubble_row = conn
        .prepare("SELECT value FROM cursorDiskKV WHERE key = ?1")
        .map_err(|e| format!("the composer table could not be read: {e}"))?;
    let (mut read, mut left_out, mut incomplete) = (0, 0, 0);
    let mut named: Vec<String> = Vec::new();
    for row in rows {
        let (key, raw) = row.map_err(|e| format!("a composer row is unreadable: {e}"))?;
        let key_id = key.trim_start_matches("composerData:");
        let Some(text) = text_value(raw) else { continue };
        let Ok(composer) = serde_json::from_str::<Value>(&text) else {
            left_out += 1;
            named.push(key_id.to_string());
            continue;
        };
        let id = composer.get("composerId").and_then(Value::as_str).unwrap_or(key_id).to_string();
        let mut session = blank(Tool::Cursor, db, id.clone());
        session.started_ms = ms_of(composer.get("createdAt"));
        session.ended_ms = ms_of(composer.get("lastUpdatedAt"));
        let missing = read_composer_messages(&mut session, &composer, |bubble_id| {
            let raw = bubble_row
                .query_row([format!("bubbleId:{id}:{bubble_id}")], |row| row.get::<_, rusqlite::types::Value>(0))
                .ok()?;
            serde_json::from_str(&text_value(raw)?).ok()
        });
        if session.messages.is_empty() {
            if holds_something(&composer) {
                left_out += 1;
                named.push(id);
            }
            continue;
        }
        if missing > 0 {
            incomplete += 1;
            named.push(id);
        }
        f(session);
        read += 1;
    }
    if read == 0 {
        return Err("no composer in this file holds message text this build can read".to_string());
    }
    if named.is_empty() {
        return Ok(Vec::new());
    }
    named.truncate(MAX_NAMED_CHATS);
    Ok(vec![ParseReport {
        path: db.to_string_lossy().into_owned(),
        parsed: read,
        partial: true,
        error: Some(format!(
            "{left_out} chats left out and {incomplete} read with messages missing, their text was not found ({})",
            named.join(", ")
        )),
        ..ParseReport::default()
    }])
}

/// Cursor stores the JSON as TEXT on some versions and as a BLOB on others.
fn text_value(raw: rusqlite::types::Value) -> Option<String> {
    match raw {
        rusqlite::types::Value::Text(text) => Some(text),
        rusqlite::types::Value::Blob(bytes) => Some(String::from_utf8_lossy(&bytes).into_owned()),
        _ => None,
    }
}

/// Whether a composer has anything a person would miss: bubbles, or typed text. A new, empty one has neither.
fn holds_something(composer: &Value) -> bool {
    let listed = composer.get("fullConversationHeadersOnly").and_then(Value::as_array);
    let inline = composer.get("conversationMap").and_then(Value::as_object);
    listed.is_some_and(|l| !l.is_empty())
        || inline.is_some_and(|m| !m.is_empty())
        || composer.get("text").and_then(Value::as_str).is_some_and(|t| !t.trim().is_empty())
}

/// The bubbles of a composer, in the order its header list gives. A bubble is inline in `conversationMap` or
/// in a row of its own (`bubbleId:<composer>:<bubble>`), which `bubble_row` reads. Returns how many listed
/// bubbles were in neither. The composer's own `text` is an unsent draft, so it is not a message.
fn read_composer_messages(
    session: &mut Session,
    composer: &Value,
    mut bubble_row: impl FnMut(&str) -> Option<Value>,
) -> usize {
    let inline = composer.get("conversationMap").and_then(Value::as_object);
    let headers = composer.get("fullConversationHeadersOnly").and_then(Value::as_array);
    let mut missing = 0;
    for header in headers.into_iter().flatten() {
        let Some(bubble_id) = header.get("bubbleId").and_then(Value::as_str) else { continue };
        let own_row;
        let bubble = match inline.and_then(|m| m.get(bubble_id)) {
            Some(bubble) => bubble,
            None => match bubble_row(bubble_id) {
                Some(bubble) => {
                    own_row = bubble;
                    &own_row
                }
                None => {
                    missing += 1;
                    continue;
                }
            },
        };
        let text = bubble.get("text").and_then(Value::as_str).unwrap_or("");
        // Cursor numbers the writer: 1 is the person, 2 the assistant.
        let role = match bubble.get("type").and_then(Value::as_i64) {
            Some(1) => Role::User,
            Some(2) => Role::Assistant,
            _ => match header.get("type").and_then(Value::as_i64) {
                Some(1) => Role::User,
                _ => Role::Assistant,
            },
        };
        let at = bubble.get("timingInfo").and_then(|t| t.get("created")).and_then(|v| ms_of(Some(v)));
        push(session, role, text.to_string(), None, at.or(session.started_ms));
    }
    missing
}

/// One session per indexed conversation, from the FTS index that holds the readable text.
fn search_index(db: &Path, f: &mut dyn FnMut(Session)) -> Result<(), String> {
    let sqlite = open_sqlite(db)?;
    let conn = &sqlite.conn;
    if !has_table(conn, "conversations")? || !has_table(conn, "conversation_fts")? {
        return Err("not a Cursor search index (no conversations table)".to_string());
    }
    // `conversations.fts_rowid` names the FTS row; a build that changed that is read by rowid instead.
    let joined = conn
        .prepare(
            "SELECT c.id, c.title, c.updated_at, f.body
             FROM conversations c JOIN conversation_fts f ON f.rowid = c.fts_rowid",
        )
        .and_then(|mut statement| {
            let rows = statement.query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, Option<String>>(1)?,
                    row.get::<_, Option<i64>>(2)?,
                    row.get::<_, Option<String>>(3)?,
                ))
            })?;
            rows.collect::<Result<Vec<_>, _>>()
        });
    let rows: Vec<(String, Option<String>, Option<i64>, Option<String>)> = match joined {
        Ok(rows) => rows,
        Err(_) => {
            let mut statement = conn
                .prepare("SELECT rowid, title, body FROM conversation_fts")
                .map_err(|e| format!("the search index could not be read: {e}"))?;
            let rows = statement
                .query_map([], |row| {
                    Ok((
                        format!("fts-{}", row.get::<_, i64>(0)?),
                        row.get::<_, Option<String>>(1)?,
                        None,
                        row.get::<_, Option<String>>(2)?,
                    ))
                })
                .map_err(|e| format!("the search index could not be read: {e}"))?;
            rows.collect::<Result<Vec<_>, _>>()
                .map_err(|e| format!("a search row is unreadable: {e}"))?
        }
    };
    for (id, title, updated, body) in rows {
        let mut session = blank(Tool::Cursor, db, id);
        session.started_ms = updated;
        if let Some(title) = title.filter(|t| !t.trim().is_empty()) {
            push(&mut session, Role::System, title, None, updated);
        }
        if let Some(body) = body.filter(|b| !b.trim().is_empty()) {
            push(&mut session, Role::Assistant, body, None, updated);
        }
        if session.messages.is_empty() {
            continue;
        }
        f(session);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store(dir: &Path) -> PathBuf {
        let path = dir.join("state.vscdb");
        let conn = rusqlite::Connection::open(&path).unwrap();
        conn.execute_batch("CREATE TABLE cursorDiskKV (key TEXT UNIQUE, value BLOB)").unwrap();
        let composer = serde_json::json!({
            "composerId": "c1", "createdAt": 1_765_000_000_000i64, "text": "",
            "fullConversationHeadersOnly": [{"bubbleId": "b1", "type": 1}, {"bubbleId": "b2", "type": 2}],
            "conversationMap": {
                "b1": {"type": 1, "text": "why is it slow?"},
                "b2": {"type": 2, "text": "an index is missing"}
            }
        });
        conn.execute(
            "INSERT INTO cursorDiskKV VALUES ('composerData:c1', ?1)",
            [composer.to_string()],
        )
        .unwrap();
        drop(conn);
        path
    }

    #[test]
    fn a_composer_reads_in_header_order() {
        let dir = tempfile::tempdir().unwrap();
        let parsed = parse(&store(dir.path())).unwrap();
        assert!(parsed.warnings.is_empty());
        let s = &parsed.sessions[0];
        assert_eq!(s.session_id, "c1");
        assert_eq!(s.messages.len(), 2);
        assert_eq!((s.messages[0].role, s.messages[0].text.as_str()), (Role::User, "why is it slow?"));
        assert_eq!(s.messages[1].text, "an index is missing");
    }

    /// A store holding the given `cursorDiskKV` rows.
    fn store_with(dir: &Path, rows: &[(&str, serde_json::Value)]) -> PathBuf {
        let path = dir.join("state.vscdb");
        let conn = rusqlite::Connection::open(&path).unwrap();
        conn.execute_batch("CREATE TABLE cursorDiskKV (key TEXT UNIQUE, value BLOB)").unwrap();
        for (key, value) in rows {
            conn.execute("INSERT INTO cursorDiskKV VALUES (?1, ?2)", [(*key).to_string(), value.to_string()])
                .unwrap();
        }
        drop(conn);
        path
    }

    fn headers(ids: &[&str]) -> serde_json::Value {
        ids.iter().map(|id| serde_json::json!({ "bubbleId": id, "type": 1 })).collect()
    }

    #[test]
    fn bubbles_kept_in_rows_of_their_own_are_read() {
        let dir = tempfile::tempdir().unwrap();
        let path = store_with(
            dir.path(),
            &[
                ("composerData:c1", serde_json::json!({ "composerId": "c1", "fullConversationHeadersOnly": headers(&["b1", "b2"]) })),
                ("bubbleId:c1:b1", serde_json::json!({ "type": 1, "text": "why is it slow?" })),
                ("bubbleId:c1:b2", serde_json::json!({ "type": 2, "text": "an index is missing" })),
            ],
        );
        let parsed = parse(&path).unwrap();
        assert!(parsed.warnings.is_empty());
        let texts: Vec<&str> = parsed.sessions[0].messages.iter().map(|m| m.text.as_str()).collect();
        assert_eq!(texts, ["why is it slow?", "an index is missing"]);
    }

    #[test]
    fn chats_left_out_are_named_and_an_unsent_draft_is_not_a_reply() {
        let dir = tempfile::tempdir().unwrap();
        let path = store_with(
            dir.path(),
            &[
                ("composerData:good", serde_json::json!({ "composerId": "good", "fullConversationHeadersOnly": headers(&["b1", "gone"]) })),
                ("bubbleId:good:b1", serde_json::json!({ "type": 1, "text": "hello" })),
                ("composerData:draft", serde_json::json!({ "composerId": "draft", "text": "half a thought" })),
                ("composerData:lost", serde_json::json!({ "composerId": "lost", "fullConversationHeadersOnly": headers(&["b9"]) })),
                ("composerData:new", serde_json::json!({ "composerId": "new", "text": "" })),
            ],
        );
        let parsed = parse(&path).unwrap();
        assert_eq!(parsed.sessions.len(), 1, "only the chat with sent messages");
        let report = &parsed.warnings[0];
        assert!(report.partial);
        let reason = report.reason();
        assert!(reason.contains("2 chats left out and 1 read with messages missing"), "{reason}");
        assert!(reason.contains("draft") && reason.contains("lost") && !reason.contains("new"), "{reason}");
    }

    #[test]
    fn a_store_with_no_messages_says_so() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("state.vscdb");
        let conn = rusqlite::Connection::open(&path).unwrap();
        conn.execute_batch("CREATE TABLE cursorDiskKV (key TEXT UNIQUE, value BLOB)").unwrap();
        conn.execute(
            "INSERT INTO cursorDiskKV VALUES ('composerData:c2', '{\"composerId\":\"c2\",\"conversationMap\":{}}')",
            [],
        )
        .unwrap();
        drop(conn);
        assert!(parse(&path).unwrap_err().contains("no composer"));
    }
}
