// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! OpenCode keeps its history in one SQLite database (`opencode.db`): a `project` and `session` table, and
//! each message's and part's payload as JSON in a `data` column, linked by `session_id` and `message_id`.
//! The database is opened read-only and copied first when the running editor holds it, so nothing is
//! disturbed.

use std::path::{Path, PathBuf};

use serde_json::Value;

use super::{blank, has_table, ms_of, open_sqlite, push, text_of, ParseReport, Parsed};
use crate::backend::move_in::session::{Role, Session};
use crate::backend::move_in::stores::Tool;

pub fn session_sources(dir: &Path, out: &mut Vec<PathBuf>) {
    let db = dir.join("opencode.db");
    if db.is_file() {
        out.push(db);
    }
}

pub fn parse(db: &Path) -> Result<Parsed, String> {
    let mut sessions = Vec::new();
    let warnings = parse_into(db, &mut |session| sessions.push(session))?;
    Ok(Parsed { sessions, warnings })
}

/// One session at a time, so a database with many sessions is never held whole; a database has no line
/// records to skip, so it reports no per-line warnings.
pub fn parse_into(db: &Path, f: &mut dyn FnMut(Session)) -> Result<Vec<ParseReport>, String> {
    let sqlite = open_sqlite(db)?;
    let conn = &sqlite.conn;
    if !has_table(conn, "session")? || !has_table(conn, "message")? {
        return Err("not an OpenCode database (no session or message table)".to_string());
    }
    let mut sessions = conn
        .prepare(
            "SELECT s.id, s.directory, s.time_created, s.time_updated, p.worktree
             FROM session s LEFT JOIN project p ON p.id = s.project_id",
        )
        .map_err(|e| format!("the session table could not be read: {e}"))?;
    let rows = sessions
        .query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, Option<String>>(1)?,
                row.get::<_, Option<i64>>(2)?,
                row.get::<_, Option<i64>>(3)?,
                row.get::<_, Option<String>>(4)?,
            ))
        })
        .map_err(|e| format!("the session table could not be read: {e}"))?;
    for row in rows {
        let (id, directory, created, updated, worktree) = row.map_err(|e| format!("a session row is unreadable: {e}"))?;
        let mut session = blank(Tool::OpenCode, db, id);
        session.cwd = directory.or(worktree);
        session.started_ms = created;
        session.ended_ms = updated;
        read_messages(conn, &mut session)?;
        if !session.messages.is_empty() {
            f(session);
        }
    }
    Ok(Vec::new())
}

/// A session's messages in order, each with the text its parts carry.
fn read_messages(conn: &rusqlite::Connection, session: &mut Session) -> Result<(), String> {
    let mut messages = conn
        .prepare("SELECT id, time_created, data FROM message WHERE session_id = ?1 ORDER BY time_created, id")
        .map_err(|e| format!("the message table could not be read: {e}"))?;
    let mut parts = conn
        .prepare("SELECT data FROM part WHERE message_id = ?1 ORDER BY time_created, id")
        .map_err(|e| format!("the part table could not be read: {e}"))?;
    let rows = messages
        .query_map([session.session_id.as_str()], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, Option<i64>>(1)?, row.get::<_, String>(2)?))
        })
        .map_err(|e| format!("the message table could not be read: {e}"))?;
    for row in rows {
        let (message_id, at, data) = row.map_err(|e| format!("a message row is unreadable: {e}"))?;
        let parsed: Value = serde_json::from_str(&data).unwrap_or(Value::Null);
        let role = match parsed.get("role").and_then(Value::as_str) {
            Some("user") => Role::User,
            Some("assistant") => Role::Assistant,
            Some("system") => Role::System,
            _ => Role::Assistant,
        };
        let mut text = String::new();
        let mut tool: Option<String> = None;
        // A tool's own output is kept after the message's text, so a message reads as it was written
        // whatever order the parts happen to share a timestamp with.
        let mut outputs: Vec<(String, Option<String>)> = Vec::new();
        let part_rows = parts
            .query_map([message_id.as_str()], |row| row.get::<_, String>(0))
            .map_err(|e| format!("the part table could not be read: {e}"))?;
        for part in part_rows {
            let data = part.map_err(|e| format!("a part row is unreadable: {e}"))?;
            let part: Value = serde_json::from_str(&data).unwrap_or(Value::Null);
            match part.get("type").and_then(Value::as_str) {
                Some("text") => {
                    let piece = part.get("text").and_then(Value::as_str).unwrap_or("");
                    if !piece.is_empty() {
                        if !text.is_empty() {
                            text.push('\n');
                        }
                        text.push_str(piece);
                    }
                }
                Some("tool") => {
                    tool = tool.or_else(|| part.get("tool").and_then(Value::as_str).map(str::to_string));
                    let output = part.pointer("/state/output").and_then(Value::as_str).unwrap_or("");
                    if !output.is_empty() {
                        outputs.push((output.to_string(), tool.clone()));
                    }
                }
                _ => {
                    if text.is_empty() {
                        text = text_of(&part);
                    }
                }
            }
        }
        let at = at.or_else(|| ms_of(parsed.get("time")));
        push(session, role, text, tool, at);
        for (output, from) in outputs {
            push(session, Role::Tool, output, from, at);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn database(dir: &Path) -> PathBuf {
        let path = dir.join("opencode.db");
        let conn = rusqlite::Connection::open(&path).unwrap();
        conn.execute_batch(
            "CREATE TABLE project (id TEXT PRIMARY KEY, worktree TEXT);
             CREATE TABLE session (id TEXT PRIMARY KEY, project_id TEXT, directory TEXT, time_created INTEGER, time_updated INTEGER);
             CREATE TABLE message (id TEXT PRIMARY KEY, session_id TEXT, time_created INTEGER, data TEXT);
             CREATE TABLE part (id TEXT PRIMARY KEY, message_id TEXT, session_id TEXT, time_created INTEGER, data TEXT);",
        )
        .unwrap();
        conn.execute("INSERT INTO project VALUES ('p1','/w/site')", []).unwrap();
        conn.execute("INSERT INTO session VALUES ('s1','p1','/w/site',1765000000000,1765000100000)", []).unwrap();
        conn.execute(
            "INSERT INTO message VALUES ('m1','s1',1765000000000,'{\"role\":\"user\"}')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO message VALUES ('m2','s1',1765000010000,'{\"role\":\"assistant\"}')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO part VALUES ('p1','m1','s1',1765000000000,'{\"type\":\"text\",\"text\":\"fix this\"}')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO part VALUES ('p2','m2','s1',1765000010000,'{\"type\":\"text\",\"text\":\"done\"}')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO part VALUES ('p3','m2','s1',1765000010000,'{\"type\":\"tool\",\"tool\":\"bash\",\"state\":{\"output\":\"ok\"}}')",
            [],
        )
        .unwrap();
        path
    }

    #[test]
    fn a_database_reads_its_sessions_and_messages() {
        let dir = tempfile::tempdir().unwrap();
        let db = database(dir.path());
        let parsed = parse(&db).unwrap();
        assert!(parsed.warnings.is_empty());
        assert_eq!(parsed.sessions.len(), 1);
        let s = &parsed.sessions[0];
        assert_eq!((s.session_id.as_str(), s.cwd.as_deref()), ("s1", Some("/w/site")));
        assert_eq!(s.messages.len(), 3, "{:?}", s.messages);
        assert_eq!((s.messages[0].role, s.messages[0].text.as_str()), (Role::User, "fix this"));
        assert_eq!(s.messages[1].text, "done");
        assert_eq!((s.messages[2].role, s.messages[2].tool.as_deref()), (Role::Tool, Some("bash")));
        // Read from a copy: no -wal or -shm is written beside the source.
        let names: Vec<String> = std::fs::read_dir(dir.path())
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, vec!["opencode.db"], "{names:?}");
    }

    #[test]
    fn a_database_that_is_not_opencode_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("other.db");
        let conn = rusqlite::Connection::open(&path).unwrap();
        conn.execute_batch("CREATE TABLE things (id TEXT)").unwrap();
        drop(conn);
        assert!(parse(&path).unwrap_err().contains("not an OpenCode database"));
    }
}
