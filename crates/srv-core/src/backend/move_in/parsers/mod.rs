// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Reading each tool's history into the canonical session (§6, §7). A parser is a pure function over a
//! file: no state, no writes, and a plain reason when a file is not in a shape this build knows. The
//! formats were pinned against the apps' own output, and a store whose shape changes between releases
//! says so instead of guessing (§6.3).

use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};

use serde_json::Value;
use sha2::{Digest, Sha256};

use super::session::{Message, Role, Session};
use super::stores::Tool;

pub mod aider;
pub mod antigravity;
pub mod claude;
pub mod codex;
pub mod copilot;
pub mod cursor;
pub mod exports;
pub mod gemini;
pub mod opencode;

/// The source files of a tool's store, in a stable order.
pub fn session_files(tool: Tool, paths: &[PathBuf]) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for path in paths {
        match tool {
            Tool::ClaudeCode => jsonl_under(path, &mut out, 3),
            Tool::Codex => jsonl_any_depth(path, &mut out),
            Tool::Gemini => gemini_files(path, &mut out),
            Tool::Copilot => copilot::session_dirs(path, &mut out),
            Tool::OpenCode => opencode::session_sources(path, &mut out),
            Tool::Cursor => cursor::session_sources(path, &mut out),
            Tool::Windsurf => windsurf_files(path, &mut out),
            Tool::Antigravity => antigravity::session_files(path, &mut out),
            Tool::Aider | Tool::Exports => {}
        }
    }
    out.sort();
    out.dedup();
    out
}

/// Parse one source into the canonical sessions it holds — one, but an export zip holds a conversation
/// per session — or say why this build cannot read it.
pub fn parse(tool: Tool, path: &Path) -> Result<Vec<Session>, String> {
    match tool {
        Tool::ClaudeCode => claude::parse(path),
        Tool::Codex => codex::parse(path),
        Tool::Gemini => gemini::parse(path),
        Tool::Copilot => copilot::parse(path),
        Tool::OpenCode => opencode::parse(path),
        Tool::Cursor => cursor::parse(path),
        Tool::Windsurf => Err(WRITTEN_AS_BINARY.to_string()),
        Tool::Aider => aider::parse(path),
        Tool::Antigravity => antigravity::parse(path),
        Tool::Exports => exports::parse(path),
    }
}

/// A session's id before its file is read, from the path the tool named it with.
pub fn session_id_of(tool: Tool, path: &Path) -> String {
    match tool {
        Tool::Aider => format!("aider-{}", digest(&path.to_string_lossy())[..8].to_string()),
        _ => path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("session")
            .trim_start_matches("rollout-")
            .to_string(),
    }
}

/// Whether a path is an export this build can open: a zip the person downloaded, or its
/// `conversations.json` picked directly.
pub fn looks_like_export(path: &Path) -> bool {
    if !path.is_file() {
        return false;
    }
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("").to_ascii_lowercase();
    name.ends_with(".zip") || name == "conversations.json"
}

/// The reason a binary store gives: its bytes are not text, so they are never stored or scanned (§7.5).
pub const WRITTEN_AS_BINARY: &str = "written in a binary format with no text transcript to read";

/// A directory's `.jsonl` files, down to `depth` levels (a store keeps one folder per project).
fn jsonl_under(dir: &Path, out: &mut Vec<PathBuf>, depth: usize) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            if depth > 1 {
                jsonl_under(&path, out, depth - 1);
            }
        } else if is_jsonl(&path) {
            out.push(path);
        }
    }
}

/// Every `.jsonl` and `.jsonl.zst` below `dir`, at any depth (Codex nests sessions by date).
fn jsonl_any_depth(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            jsonl_any_depth(&path, out);
        } else if is_jsonl(&path) || name_of(&path).ends_with(".jsonl.zst") {
            out.push(path);
        }
    }
}

fn is_jsonl(path: &Path) -> bool {
    name_of(path).ends_with(".jsonl")
}

fn name_of(path: &Path) -> String {
    path.file_name().and_then(|n| n.to_str()).unwrap_or("").to_ascii_lowercase()
}

/// Gemini keeps one file per chat: the legacy `.json` envelope or the newer `.jsonl`.
fn gemini_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            // `<project>/chats/`
            let chats = path.join("chats");
            if chats.is_dir() {
                for entry in std::fs::read_dir(chats).into_iter().flatten().flatten() {
                    let p = entry.path();
                    let n = name_of(&p);
                    if n.ends_with(".json") || n.ends_with(".jsonl") {
                        out.push(p);
                    }
                }
            }
        }
    }
}

/// Windsurf's Cascade files: one protobuf per conversation, counted and listed, never imported.
fn windsurf_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let cascade = dir.join("cascade");
    let dir = if cascade.is_dir() { cascade } else { dir.to_path_buf() };
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_file() && name_of(&path).ends_with(".pb") {
            out.push(path);
        }
    }
}

/// A reader over a source: plain text, or zstd when the tool compressed it.
pub(crate) fn reader(path: &Path) -> std::io::Result<Box<dyn BufRead>> {
    let file = std::fs::File::open(path)?;
    if name_of(path).ends_with(".zst") {
        return Ok(Box::new(BufReader::new(zstd::stream::read::Decoder::new(file)?)));
    }
    Ok(Box::new(BufReader::new(file)))
}

/// The JSON records of a line-per-record file, with the line number of anything that did not parse.
/// A file whose every line fails is not a JSONL session: the caller turns that into a reason.
pub(crate) fn records(path: &Path) -> Result<Vec<(usize, Value)>, String> {
    let mut out = Vec::new();
    let mut bad = 0usize;
    let mut lines = 0usize;
    let reader = reader(path).map_err(|e| format!("could not open: {e}"))?;
    for (index, line) in reader.lines().enumerate() {
        let Ok(line) = line else { bad += 1; continue };
        if line.trim().is_empty() {
            continue;
        }
        lines += 1;
        match serde_json::from_str::<Value>(&line) {
            Ok(v) => out.push((index + 1, v)),
            Err(_) => bad += 1,
        }
    }
    if out.is_empty() && lines > 0 {
        return Err(format!("not readable as JSON lines ({bad} of {lines} lines did not parse)"));
    }
    Ok(out)
}

/// A timestamp as Unix milliseconds: RFC 3339, or a naive form the tools also write. `None` when it is
/// not a time this build knows; the message then has no stamp and the inventory's range comes from the
/// rest.
pub(crate) fn ms_of(value: Option<&Value>) -> Option<i64> {
    match value? {
        Value::Number(n) => {
            let f = n.as_f64()?;
            // Seconds (a float or a small integer) or milliseconds (a large integer).
            Some(if f > 1e11 { f as i64 } else { (f * 1000.0) as i64 })
        }
        Value::String(s) => ms_of_str(s),
        _ => None,
    }
}

pub(crate) fn ms_of_str(s: &str) -> Option<i64> {
    if let Ok(t) = chrono::DateTime::parse_from_rfc3339(s) {
        return Some(t.timestamp_millis());
    }
    for format in ["%Y-%m-%dT%H:%M:%S%.f", "%Y-%m-%dT%H:%M:%S", "%Y-%m-%d %H:%M:%S%.f"] {
        if let Ok(t) = chrono::NaiveDateTime::parse_from_str(s, format) {
            return Some(t.and_utc().timestamp_millis());
        }
    }
    None
}

/// The text of a content value: a string, or the text blocks of ACP's or Claude's array form. Tool
/// calls and results contribute no text here (the raw file keeps them); a `tool_result`'s text is kept
/// because it is what the person saw.
pub(crate) fn text_of(content: &Value) -> String {
    match content {
        Value::String(s) => s.clone(),
        Value::Array(items) => {
            let mut out = String::new();
            for item in items {
                match item.get("type").and_then(Value::as_str) {
                    Some("text" | "input_text" | "output_text") => {
                        if let Some(t) = item.get("text").and_then(Value::as_str) {
                            if !out.is_empty() {
                                out.push('\n');
                            }
                            out.push_str(t);
                        }
                    }
                    Some("tool_result") => {
                        let inner = text_of(item.get("content").unwrap_or(&Value::Null));
                        if !inner.is_empty() {
                            if !out.is_empty() {
                                out.push('\n');
                            }
                            out.push_str(&inner);
                        }
                    }
                    _ => {
                        // A block that names no type but holds text: Gemini's user content is `[{text}]`.
                        if let Some(t) = item.get("text").and_then(Value::as_str) {
                            if !t.is_empty() {
                                if !out.is_empty() {
                                    out.push('\n');
                                }
                                out.push_str(t);
                            }
                        }
                    }
                }
            }
            out
        }
        _ => String::new(),
    }
}

/// The name of the first tool call in a content value, when there is one.
pub(crate) fn tool_of(content: &Value) -> Option<String> {
    content.as_array()?.iter().find_map(|item| {
        matches!(item.get("type").and_then(Value::as_str), Some("tool_use" | "tool_call"))
            .then(|| item.get("name").and_then(Value::as_str).map(str::to_string))
            .flatten()
    })
}

/// A path's SHA-256, for the ids a tool does not name itself.
pub(crate) fn digest(text: &str) -> String {
    let mut h = Sha256::new();
    h.update(text.as_bytes());
    format!("{:x}", h.finalize())
}

/// A SQLite database opened for reading, with the copy it was opened from when the tool held the original.
pub(crate) struct Sqlite {
    pub conn: rusqlite::Connection,
    /// The folder of the copy, kept alive while the connection is open; deleted with it.
    _copy: Option<tempfile::TempDir>,
}

/// Open a tool's SQLite database read-only, never locking the tool out. A database the running app holds
/// (its WAL is live) is copied, with its `-wal` and `-shm`, into a temporary folder and the copy is read.
pub(crate) fn open_sqlite(path: &Path) -> Result<Sqlite, String> {
    use rusqlite::OpenFlags;
    let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    if let Ok(conn) = rusqlite::Connection::open_with_flags(path, flags) {
        // A read-only open succeeds on a locked database; asking it something is what fails.
        if conn.query_row("SELECT count(*) FROM sqlite_master", [], |r| r.get::<_, i64>(0)).is_ok() {
            return Ok(Sqlite { conn, _copy: None });
        }
    }
    let dir = tempfile::tempdir().map_err(|e| format!("could not make a copy to read: {e}"))?;
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("store.db");
    for suffix in ["", "-wal", "-shm"] {
        let from = PathBuf::from(format!("{}{suffix}", path.to_string_lossy()));
        if from.is_file() {
            let to = dir.path().join(format!("{name}{suffix}"));
            std::fs::copy(&from, &to).map_err(|e| format!("could not copy the database to read it: {e}"))?;
        }
    }
    let conn = rusqlite::Connection::open_with_flags(dir.path().join(name), flags)
        .map_err(|e| format!("the database copy could not be opened: {e}"))?;
    conn.query_row("SELECT count(*) FROM sqlite_master", [], |r| r.get::<_, i64>(0))
        .map_err(|e| format!("the database copy could not be read: {e}"))?;
    Ok(Sqlite { conn, _copy: Some(dir) })
}

/// Whether a database has a table (a store whose schema changed says so instead of being guessed at).
pub(crate) fn has_table(conn: &rusqlite::Connection, table: &str) -> Result<bool, String> {
    conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1)",
        [table],
        |r| r.get::<_, bool>(0),
    )
    .map_err(|e| format!("the database could not be read: {e}"))
}

/// Build a session with the tool's id filled in, so each parser only sets what it reads.
pub(crate) fn blank(tool: Tool, path: &Path, session_id: String) -> Session {
    Session {
        tool: tool.id().to_string(),
        session_id,
        path: path.to_string_lossy().into_owned(),
        cwd: None,
        started_ms: None,
        ended_ms: None,
        messages: Vec::new(),
        bytes: std::fs::metadata(path).map(|m| m.len()).unwrap_or(0),
    }
}

/// Add a message and widen the session's range to include it.
pub(crate) fn push(session: &mut Session, role: Role, text: String, tool: Option<String>, at_ms: Option<i64>) {
    if text.trim().is_empty() && tool.is_none() {
        return;
    }
    if let Some(t) = at_ms {
        session.started_ms = Some(session.started_ms.map_or(t, |s| s.min(t)));
        session.ended_ms = Some(session.ended_ms.map_or(t, |s| s.max(t)));
    }
    session.messages.push(Message { role, text, tool, at_ms });
}

/// Read a whole file as text up to a cap, for the stores that keep one JSON document.
pub(crate) fn read_text(path: &Path, cap: u64) -> Result<String, String> {
    let mut file = std::fs::File::open(path).map_err(|e| format!("could not open: {e}"))?;
    if std::fs::metadata(path).map(|m| m.len()).unwrap_or(0) > cap {
        return Err(format!("larger than the {} MiB this build reads whole", cap / (1024 * 1024)));
    }
    let mut text = String::new();
    file.read_to_string(&mut text).map_err(|e| format!("not text: {e}"))?;
    Ok(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_shared_readers_do_not_lose_a_boundary() {
        // A tool call's own text stays with it; two fields cannot be moved between each other.
        let content = serde_json::json!([
            {"type":"text","text":"hi"},
            {"type":"tool_use","name":"Bash"},
            {"type":"tool_result","content":[{"type":"text","text":"ok"}]}
        ]);
        assert_eq!(text_of(&content), "hi\nok");
        assert_eq!(tool_of(&content).as_deref(), Some("Bash"));
    }

    #[test]
    fn a_time_is_a_time_in_the_forms_the_tools_write() {
        assert_eq!(ms_of_str("2026-12-01T10:00:00.000Z"), Some(1_796_119_200_000));
        assert_eq!(ms_of(Some(&serde_json::json!(1_765_216_800.5))), Some(1_765_216_800_500));
        assert_eq!(ms_of(Some(&serde_json::json!(1_765_216_800_500u64))), Some(1_765_216_800_500));
        assert_eq!(ms_of(Some(&serde_json::json!("not a time"))), None);
        assert_eq!(ms_of_str("2026-12-01T10:00:00"), Some(1_796_119_200_000));
    }

    #[test]
    fn an_export_is_a_zip_or_its_conversations_file() {
        let dir = tempfile::tempdir().unwrap();
        let zip = dir.path().join("chatgpt-export.zip");
        std::fs::write(&zip, b"PK").unwrap();
        assert!(looks_like_export(&zip));
        let json = dir.path().join("conversations.json");
        std::fs::write(&json, b"[]").unwrap();
        assert!(looks_like_export(&json));
        assert!(!looks_like_export(&dir.path().join("nope.txt")));
    }
}
