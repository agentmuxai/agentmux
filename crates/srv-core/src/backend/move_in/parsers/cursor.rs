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

/// One session at a time; a database has no line records to skip, so it reports no per-line warnings.
pub fn parse_into(db: &Path, f: &mut dyn FnMut(Session)) -> Result<Vec<ParseReport>, String> {
    if db.file_name().and_then(|n| n.to_str()) == Some("state.vscdb") {
        composers(db, f)?;
    } else {
        search_index(db, f)?;
    }
    Ok(Vec::new())
}

/// One session per composer, from the JSON kept in `cursorDiskKV`.
fn composers(db: &Path, f: &mut dyn FnMut(Session)) -> Result<(), String> {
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
    let mut any = false;
    for row in rows {
        let (key, raw) = row.map_err(|e| format!("a composer row is unreadable: {e}"))?;
        // Cursor stores the JSON as TEXT on some versions and as a BLOB on others.
        let text = match raw {
            rusqlite::types::Value::Text(text) => text,
            rusqlite::types::Value::Blob(bytes) => String::from_utf8_lossy(&bytes).into_owned(),
            _ => continue,
        };
        let Ok(composer) = serde_json::from_str::<Value>(&text) else { continue };
        let id = composer
            .get("composerId")
            .and_then(Value::as_str)
            .map(str::to_string)
            .unwrap_or_else(|| key.trim_start_matches("composerData:").to_string());
        let mut session = blank(Tool::Cursor, db, id);
        session.started_ms = ms_of(composer.get("createdAt"));
        session.ended_ms = ms_of(composer.get("lastUpdatedAt"));
        read_composer_messages(&mut session, &composer);
        if !session.messages.is_empty() {
            f(session);
            any = true;
        }
    }
    if !any {
        return Err("no composer in this file holds message text this build can read".to_string());
    }
    Ok(())
}

/// The bubbles of a composer, in the order its header list gives; a composer with no header list keeps the
/// draft text it has.
fn read_composer_messages(session: &mut Session, composer: &Value) {
    let bubbles = composer.get("conversationMap").and_then(Value::as_object);
    let headers = composer.get("fullConversationHeadersOnly").and_then(Value::as_array);
    if let (Some(bubbles), Some(headers)) = (bubbles, headers) {
        for header in headers {
            let Some(bubble_id) = header.get("bubbleId").and_then(Value::as_str) else { continue };
            let Some(bubble) = bubbles.get(bubble_id) else { continue };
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
    }
    if session.messages.is_empty() {
        // A composer with no bubble map keeps its draft text; that is all it has on some versions.
        if let Some(text) = composer.get("text").and_then(Value::as_str) {
            push(session, Role::Assistant, text.to_string(), None, session.started_ms);
        }
    }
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
