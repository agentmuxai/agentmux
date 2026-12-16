// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Reading each tool's history into the canonical session (§6, §7). A parser is a pure function over a
//! file: no state, no writes, and a plain reason when a file is not in a shape this build knows. The
//! formats were pinned against the apps' own output, and a store whose shape changes between releases
//! says so instead of guessing (§6.3).

use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};

use super::session::{Message, Role, Session, MAX_SESSION_MESSAGES};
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

/// What parsing one source file read: the sessions it holds and a per-file report for anything that was
/// skipped on the way (§13). A file with a bad line is still read, not failed: its complete records make
/// the session and the warning says what was skipped.
#[derive(Debug, Default)]
pub struct Parsed {
    pub sessions: Vec<Session>,
    pub warnings: Vec<ParseReport>,
}

/// The most skipped-line offsets one parse report keeps; `skipped` still carries the full count, so a file
/// with millions of bad lines cannot make its report large.
pub const MAX_REPORTED_OFFSETS: usize = 20;

/// A per-file parse report (§13): how many records parsed, how many lines were skipped and at what byte
/// offsets in the record stream, and whether the file was only partly read. Kept with the inventory and
/// available to the import so a partly-read session is named, never silently treated as complete.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ParseReport {
    /// The file this report is about.
    pub path: String,
    /// Records that parsed.
    pub parsed: usize,
    /// Lines skipped because they were not valid JSON or not UTF-8.
    pub skipped: usize,
    /// Byte offsets of the skipped lines in the record stream (after decompression, for a compressed
    /// file), in file order: the first [`MAX_REPORTED_OFFSETS`] when there are more.
    pub offsets: Vec<u64>,
    /// True when at least one record parsed and something was skipped or cut the file short: the file was
    /// only partly read.
    pub partial: bool,
    /// The read error that stopped the file before its end, when there was one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

impl ParseReport {
    /// The reason a person reads in the inventory's list of files that could not be read completely.
    pub fn reason(&self) -> String {
        let mut parts: Vec<String> = Vec::new();
        if self.skipped > 0 {
            parts.push(format!("{} of {} lines skipped", self.skipped, self.parsed + self.skipped));
        }
        if !self.offsets.is_empty() {
            let shown = self.offsets.iter().map(u64::to_string).collect::<Vec<_>>().join(", ");
            if self.skipped > self.offsets.len() {
                parts.push(format!("offsets: {shown} (first of {})", self.skipped));
            } else {
                parts.push(format!("offsets: {shown}"));
            }
        }
        if let Some(error) = &self.error {
            parts.push(error.clone());
        }
        let lead = if self.partial { "partly read: " } else { "" };
        format!("{lead}{}", parts.join("; "))
    }
}

/// Parse one source into its sessions and any per-file parse warnings, or say why this build cannot read
/// it. For a source that holds many sessions, prefer [`parse_into`]: it hands each one over as it is read,
/// so a large database or export is never held whole.
pub fn parse(tool: Tool, path: &Path) -> Result<Parsed, String> {
    let mut sessions = Vec::new();
    let warnings = parse_into(tool, path, &mut |session| sessions.push(session))?;
    Ok(Parsed { sessions, warnings })
}

/// Parse one source and hand each session to `f` as it is read; the per-file parse reports for anything
/// skipped are returned once the read finishes.
pub fn parse_into(tool: Tool, path: &Path, f: &mut dyn FnMut(Session)) -> Result<Vec<ParseReport>, String> {
    match tool {
        Tool::Exports => exports::parse_into(path, f),
        Tool::OpenCode => opencode::parse_into(path, f),
        Tool::Cursor => cursor::parse_into(path, f),
        Tool::Windsurf => Err(WRITTEN_AS_BINARY.to_string()),
        other => {
            let parsed = one_source(other, path)?;
            for session in parsed.sessions {
                f(session);
            }
            Ok(parsed.warnings)
        }
    }
}

/// The parsers whose file holds one session.
fn one_source(tool: Tool, path: &Path) -> Result<Parsed, String> {
    match tool {
        Tool::ClaudeCode => claude::parse(path),
        Tool::Codex => codex::parse(path),
        Tool::Gemini => gemini::parse(path),
        Tool::Copilot => copilot::parse(path),
        Tool::Aider => aider::parse(path),
        Tool::Antigravity => antigravity::parse(path),
        _ => Err("this source holds many sessions".to_string()),
    }
}

/// Parse one source and pick the session the score names: a file holds one, a database or an export holds
/// many. The requested id is always checked, even when the source parses to a single session, so a source
/// that changed or shrank since the dry run reports the missing session instead of handing back another.
pub fn parse_session(tool: Tool, path: &Path, session_id: &str) -> Result<Session, String> {
    parse(tool, path)?
        .sessions
        .into_iter()
        .find(|session| session.session_id == session_id)
        .ok_or_else(|| format!("the source no longer holds session {session_id}"))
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

/// Whether a path names an export this build can open: the `conversations.json` itself, or a zip that
/// holds one. Another zip in the person's folder is not an export, and is not reported as a failure.
pub fn looks_like_export(path: &Path) -> bool {
    if !path.is_file() {
        return false;
    }
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("").to_ascii_lowercase();
    if name == "conversations.json" {
        return true;
    }
    name.ends_with(".zip") && is_conversation_zip(path)
}

/// Whether a zip holds a `conversations.json` (a ChatGPT or Claude.ai export), read from its entry names
/// only: the archive's contents are not decoded.
pub fn is_conversation_zip(path: &Path) -> bool {
    let Ok(file) = std::fs::File::open(path) else { return false };
    let Ok(mut archive) = zip::ZipArchive::new(file) else { return false };
    for index in 0..archive.len() {
        let Ok(entry) = archive.by_index(index) else { continue };
        if let Ok(name) = entry.name() {
            if name.rsplit('/').next() == Some("conversations.json") {
                return true;
            }
        }
    }
    false
}

/// What a line-per-record read saw: records parsed, lines skipped and where, and a read error that cut
/// the stream short (kept as a warning when some records were read, an error when none were).
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct RecordStats {
    pub parsed: usize,
    pub skipped: usize,
    /// Byte offsets of the skipped lines in the record stream, in file order (the first
    /// [`MAX_REPORTED_OFFSETS`] when there are more).
    pub offsets: Vec<u64>,
    pub error: Option<String>,
}

impl RecordStats {
    /// The per-file report for this read, when something was skipped or the stream broke early.
    pub(crate) fn report(&self, path: &Path) -> Option<ParseReport> {
        if self.skipped == 0 && self.error.is_none() {
            return None;
        }
        Some(ParseReport {
            path: path.to_string_lossy().into_owned(),
            parsed: self.parsed,
            skipped: self.skipped,
            offsets: self.offsets.clone(),
            partial: self.parsed > 0,
            error: self.error.clone(),
        })
    }

    /// Count a skipped line and remember its offset when the report has room.
    fn skip(&mut self, offset: u64) {
        self.skipped += 1;
        if self.offsets.len() < MAX_REPORTED_OFFSETS {
            self.offsets.push(offset);
        }
    }
}

/// Read a line-per-record file one record at a time, handing each to `f` and dropping it, so a large
/// transcript never sits in memory as a list of values (§13). A file whose every line fails is not a
/// session this build knows, and says so; a file with some readable records keeps them and reports what
/// was skipped.
pub(crate) fn for_each_record(path: &Path, f: &mut dyn FnMut(serde_json::Value)) -> Result<RecordStats, String> {
    let reader = reader(path).map_err(|e| format!("could not open: {e}"))?;
    for_each_line(reader, f)
}

/// Read lines from a stream. A line that is not UTF-8 or not JSON is counted and skipped with its offset.
/// A read error ends the loop: its reason is kept on the stats when some records parsed, so the partial
/// session is still kept and reported, and returned as the error when nothing parsed. `BufRead::lines`
/// would instead report the same persistent error again on every call (a truncated or corrupt zstd block
/// does), so a broken archive could never finish.
fn for_each_line(mut reader: impl BufRead, f: &mut dyn FnMut(serde_json::Value)) -> Result<RecordStats, String> {
    let mut stats = RecordStats::default();
    let mut lines = 0usize;
    let mut line = Vec::new();
    let mut offset = 0u64;
    loop {
        line.clear();
        let start = offset;
        let read = match reader.read_until(b'\n', &mut line) {
            Ok(read) => read,
            Err(e) => {
                stats.error = Some(format!("read failed after {} records: {e}", stats.parsed));
                break;
            }
        };
        if read == 0 {
            break;
        }
        offset += read as u64;
        let text = match std::str::from_utf8(&line) {
            Ok(text) => text,
            Err(_) => {
                lines += 1;
                stats.skip(start);
                continue;
            }
        };
        if text.trim().is_empty() {
            continue;
        }
        lines += 1;
        match serde_json::from_str::<serde_json::Value>(text) {
            Ok(value) => {
                stats.parsed += 1;
                f(value);
            }
            Err(_) => stats.skip(start),
        }
    }
    if stats.parsed == 0 {
        if let Some(error) = stats.error.clone() {
            return Err(error);
        }
        if lines > 0 {
            return Err(format!(
                "not readable as JSON lines ({} of {lines} lines did not parse)",
                stats.skipped
            ));
        }
    }
    Ok(stats)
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

/// A SQLite database opened for reading from a copy, so the source is never touched.
pub(crate) struct Sqlite {
    pub conn: rusqlite::Connection,
    /// The folder of the copy, kept alive while the connection is open; deleted with it.
    _copy: Option<tempfile::TempDir>,
}

/// Read a tool's SQLite database from a copy: the original is only ever opened for reading (and not
/// even that), so a WAL-mode store never gets a `-wal` or `-shm` written beside it and a running editor
/// is never locked out. The copy goes when this value drops.
pub(crate) fn open_sqlite(path: &Path) -> Result<Sqlite, String> {
    use rusqlite::OpenFlags;
    let dir = tempfile::tempdir().map_err(|e| format!("could not make a copy to read: {e}"))?;
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("store.db");
    copy_sqlite_snapshot(path, dir.path())?;
    let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    let conn = rusqlite::Connection::open_with_flags(dir.path().join(name), flags)
        .map_err(|e| format!("the database copy could not be opened: {e}"))?;
    conn.query_row("SELECT count(*) FROM sqlite_master", [], |r| r.get::<_, i64>(0))
        .map_err(|e| format!("the database copy could not be read: {e}"))?;
    Ok(Sqlite { conn, _copy: Some(dir) })
}

/// How many times [`copy_sqlite_snapshot`] copies before it reports the store kept changing (#50069).
const SQLITE_COPY_ATTEMPTS: usize = 3;

/// A cheap stamp of a database and its WAL sidecar: size and modified time of each. A WAL checkpoint by the
/// owning app changes at least one of them; the `-shm` index is not stamped (it moves on ordinary reads too).
fn sqlite_stamp(path: &Path) -> String {
    let mut parts = Vec::with_capacity(2);
    for suffix in ["", "-wal"] {
        let candidate = PathBuf::from(format!("{}{suffix}", path.to_string_lossy()));
        match std::fs::metadata(&candidate) {
            Ok(meta) => {
                let mtime = meta
                    .modified()
                    .ok()
                    .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                    .map(|d| d.as_millis())
                    .unwrap_or(0);
                parts.push(format!("{suffix}:{}:{mtime}", meta.len()));
            }
            Err(_) => parts.push(format!("{suffix}:missing")),
        }
    }
    parts.join("|")
}

/// Copy a database and its sidecars into `dir` as one consistent snapshot. Copying the files one at a time
/// while the owning app checkpoints its WAL between copies would mix two generations: the copy opens fine
/// but silently omits committed rows. So each attempt stamps the database and WAL before and after copying
/// and only a copy whose stamps stood still is kept; a store that keeps changing is reported rather than
/// read partly (#50069).
fn copy_sqlite_snapshot(path: &Path, dir: &Path) -> Result<(), String> {
    copy_sqlite_snapshot_with(path, dir, SQLITE_COPY_ATTEMPTS, &sqlite_stamp)
}

fn copy_sqlite_snapshot_with<F: Fn(&Path) -> String>(path: &Path, dir: &Path, attempts: usize, stamp: &F) -> Result<(), String> {
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("store.db");
    for _ in 0..attempts {
        let before = stamp(path);
        for suffix in ["", "-wal", "-shm"] {
            let from = PathBuf::from(format!("{}{suffix}", path.to_string_lossy()));
            let to = dir.join(format!("{name}{suffix}"));
            if from.is_file() {
                std::fs::copy(&from, &to).map_err(|e| format!("could not copy the database to read it: {e}"))?;
            } else {
                // A sidecar copied by an earlier attempt must not survive into this one: if the owning app
                // checkpointed and removed its WAL between attempts, replaying the stale frames over the
                // newer database would mix generations again.
                let _ = std::fs::remove_file(&to);
            }
        }
        if stamp(path) == before {
            return Ok(());
        }
    }
    Err(format!(
        "the database kept changing while it was copied after {attempts} tries; {} was not read, so its counts would be incomplete",
        path.display()
    ))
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
        dropped_messages: 0,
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
    if session.messages.len() >= MAX_SESSION_MESSAGES {
        // Counted, never silent: the inventory reports a session that lost messages past the cap as not
        // fully read, and the dropped count is part of its hash (#50069).
        session.dropped_messages += 1;
        return;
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
    fn an_export_is_a_zip_with_a_conversations_file_or_that_file_itself() {
        let dir = tempfile::tempdir().unwrap();
        let zip_path = dir.path().join("chatgpt-export.zip");
        {
            let file = std::fs::File::create(&zip_path).unwrap();
            let mut zip = zip::ZipWriter::new(file);
            zip.start_file("conversations.json", zip::write::SimpleFileOptions::default()).unwrap();
            std::io::Write::write_all(&mut zip, b"[]").unwrap();
            zip.finish().unwrap();
        }
        assert!(looks_like_export(&zip_path));
        // Another zip is not an export: it is skipped, not reported as one that failed.
        let other = dir.path().join("photos.zip");
        {
            let file = std::fs::File::create(&other).unwrap();
            let mut zip = zip::ZipWriter::new(file);
            zip.start_file("readme.txt", zip::write::SimpleFileOptions::default()).unwrap();
            zip.finish().unwrap();
        }
        assert!(!looks_like_export(&other));
        let json = dir.path().join("conversations.json");
        std::fs::write(&json, b"[]").unwrap();
        assert!(looks_like_export(&json));
        assert!(!looks_like_export(&dir.path().join("nope.txt")));
    }

    /// A stream that hands over its bytes and then fails every read, like a truncated zstd archive.
    struct BreaksAfter {
        chunks: Vec<&'static [u8]>,
        next: usize,
    }

    impl std::io::Read for BreaksAfter {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            let Some(chunk) = self.chunks.get(self.next) else {
                return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "zstd: corrupt block"));
            };
            self.next += 1;
            buf[..chunk.len()].copy_from_slice(chunk);
            Ok(chunk.len())
        }
    }

    #[test]
    fn a_broken_archive_ends_the_loop_instead_of_reading_forever() {
        let reader = std::io::BufReader::new(BreaksAfter { chunks: vec![b"{\"a\":1}\n{\"b\":2}\n"], next: 0 });
        let mut seen = 0;
        let stats = for_each_line(reader, &mut |_| seen += 1).unwrap();
        assert_eq!(seen, 2, "the records read before the error are kept");
        assert_eq!((stats.parsed, stats.skipped), (2, 0));
        assert!(stats.error.as_deref().unwrap().contains("read failed after 2 records"), "{:?}", stats.error);
        // With nothing parsed the error is the file's reason, not an empty session.
        let reader = std::io::BufReader::new(BreaksAfter { chunks: vec![], next: 0 });
        let err = for_each_line(reader, &mut |_| {}).unwrap_err();
        assert!(err.contains("read failed after 0 records"), "{err}");
    }

    #[test]
    fn a_line_that_is_not_utf8_is_counted_and_skipped() {
        let bytes: &[u8] = b"{\"a\":1}\n\xff\xfe\n{\"b\":2}\n";
        let mut seen = 0;
        let stats = for_each_line(std::io::Cursor::new(bytes), &mut |_| seen += 1).unwrap();
        assert_eq!((stats.parsed, stats.skipped, seen), (2, 1, 2));
        assert_eq!(stats.offsets, vec![8], "the offset of the skipped line in the stream");
    }

    // #50069: past the cap, messages are counted as dropped — never a silent full parse — and the count is
    // part of the hash, so two sessions sharing the kept prefix but differing beyond it do not dedupe alike.
    #[test]
    fn messages_past_the_cap_are_counted_as_dropped_not_lost_silently() {
        let mut session = blank(Tool::ClaudeCode, Path::new("s1.jsonl"), "s1".into());
        for _ in 0..MAX_SESSION_MESSAGES + 5 {
            push(&mut session, Role::User, "x".to_string(), None, None);
        }
        assert_eq!(session.messages.len(), MAX_SESSION_MESSAGES);
        assert_eq!(session.dropped_messages, 5);
        let mut longer = session.clone();
        push(&mut longer, Role::User, "x".to_string(), None, None);
        assert_ne!(session.content_hash(), longer.content_hash(), "different dropped counts hash differently");
    }

    // #50069: a store that changes between the before/after stamps is re-copied; one that never stands still
    // is reported instead of being read as a mixed-generation copy.
    #[test]
    fn a_changing_sqlite_store_is_recopied_until_it_stands_still_or_reported() {
        use std::cell::Cell;
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("store.db");
        std::fs::write(&db, b"db").unwrap();
        std::fs::write(PathBuf::from(format!("{}-wal", db.to_string_lossy())), b"wal").unwrap();
        let out = dir.path().join("copy");
        std::fs::create_dir(&out).unwrap();

        // Changes during the first copy, still during the second's start, then stable.
        let stamps = ["s1", "s2", "s3", "s3"];
        let calls = Cell::new(0);
        let stamp = |_: &Path| {
            let index = calls.get().min(stamps.len() - 1);
            calls.set(calls.get() + 1);
            stamps[index].to_string()
        };
        copy_sqlite_snapshot_with(&db, &out, 3, &stamp).unwrap();
        assert_eq!(std::fs::read(out.join("store.db")).unwrap(), b"db");
        assert_eq!(std::fs::read(out.join("store.db-wal")).unwrap(), b"wal");

        // Never stands still: reported, with the reason the caller lists as a problem.
        let calls = Cell::new(0);
        let stamp = |_: &Path| {
            let value = calls.get();
            calls.set(value + 1);
            value.to_string()
        };
        let err = copy_sqlite_snapshot_with(&db, &out, 3, &stamp).unwrap_err();
        assert!(err.contains("kept changing"), "{err}");

        // The real stamp of a quiet store copies on the first attempt.
        copy_sqlite_snapshot(&db, &out).unwrap();

        // A WAL that vanishes between attempts (the owner checkpointed) must not leave its stale copy behind
        // to be replayed over the newer database.
        let wal = PathBuf::from(format!("{}-wal", db.to_string_lossy()));
        let stamps = ["s1", "s2", "s3", "s3"];
        let calls = Cell::new(0);
        let stamp = |_: &Path| {
            let index = calls.get().min(stamps.len() - 1);
            calls.set(calls.get() + 1);
            if index == 1 {
                let _ = std::fs::remove_file(&wal);
            }
            stamps[index].to_string()
        };
        copy_sqlite_snapshot_with(&db, &out, 3, &stamp).unwrap();
        assert!(!out.join("store.db-wal").exists(), "the stale WAL copy must not survive the retry");
    }

    #[test]
    fn a_corrupt_line_between_good_ones_is_skipped_with_its_offset_and_reported() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("s1.jsonl");
        let first = r#"{"type":"user","sessionId":"s1","cwd":"/work/site","message":{"role":"user","content":"hi"}}"#;
        let corrupt = r#"{"type":"assistant","message":{"role":"assistant""#;
        let last = r#"{"type":"assistant","sessionId":"s1","cwd":"/work/site","message":{"role":"assistant","content":"hello"}}"#;
        std::fs::write(&path, format!("{first}\n{corrupt}\n{last}\n")).unwrap();
        let parsed = parse(Tool::ClaudeCode, &path).unwrap();
        assert_eq!(parsed.sessions.len(), 1);
        assert_eq!(parsed.sessions[0].messages.len(), 2, "the good records on both sides are kept");
        let warning = &parsed.warnings[0];
        assert_eq!((warning.parsed, warning.skipped, warning.partial), (2, 1, true));
        assert_eq!(warning.offsets, vec![(first.len() + 1) as u64]);
        assert!(warning.path.ends_with("s1.jsonl"));
        assert_eq!(warning.error, None);
        assert!(
            warning.reason().starts_with("partly read: 1 of 3 lines skipped; offsets: "),
            "{}",
            warning.reason()
        );
    }

    #[test]
    fn asking_for_another_session_in_a_one_session_file_is_an_error() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("s1.jsonl");
        std::fs::write(
            &path,
            r#"{"type":"user","sessionId":"s1","message":{"role":"user","content":"hi"}}"#,
        )
        .unwrap();
        let err = parse_session(Tool::ClaudeCode, &path, "s2").unwrap_err();
        // The reason names the session the caller asked for; it is not echoed into a log or a panic message
        // (CodeQL reads a session id written out as sensitive).
        assert!(err.contains("no longer holds session s2"));
        assert_eq!(parse_session(Tool::ClaudeCode, &path, "s1").unwrap().session_id, "s1");
    }
}
