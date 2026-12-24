// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The dry run's inventory (§6.4): what each known store holds, how much of it parses, which sessions
//! are duplicates, and what could not be read — a report and a plan, with nothing written to the stores
//! and nothing imported.
//!
//! The scan is pure: it reads, and the only files a run creates are the plan's own, written by
//! [`plan::write`](super::plan::write) after the scan returns. That is what makes a dry run re-runnable
//! and safe.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::parsers;
use super::plan::{self, Consent};
use super::session::Session;
use super::never_read;
use super::stores::{self, Home, Os, Tool};

/// The most a source file may be for a dry run to read it (the import's own cap, §13). A file over it is
/// listed, not sampled: a sample could not be proven lossless.
pub const MAX_SOURCE_BYTES: u64 = 2 * 1024 * 1024 * 1024;

/// What to scan.
#[derive(Debug, Clone)]
pub struct Request {
    pub home: Home,
    /// Folders the person added: repositories (for Aider) and a folder holding export zips.
    pub extra_folders: Vec<PathBuf>,
    /// Folders or paths never read, matched as path prefixes.
    pub exclusions: Vec<String>,
    /// The stores the person left checked. Empty means every store.
    pub tools: Vec<Tool>,
    /// The consent record the plan keeps.
    pub consent: Consent,
    /// A stable time for the plan id and `createdMs` (tests pass one).
    pub now_ms: i64,
}

/// The inventory a dry run reports and writes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Inventory {
    pub plan_id: String,
    pub created_ms: i64,
    pub os: String,
    pub consent: Consent,
    pub tools: Vec<ToolInventory>,
    pub sessions: Vec<SessionRow>,
    pub problems: Vec<Problem>,
    pub summary: Summary,
}

/// One tool's line in the panel.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolInventory {
    pub tool: Tool,
    pub label: String,
    /// `full`, `pinned`, `partial` or `binary` (§6.3).
    pub capability: String,
    /// Why the capability is not `full`, for the person.
    pub limit_note: String,
    pub found: bool,
    /// The paths the scan read (or looked for).
    pub paths: Vec<String>,
    pub sessions: usize,
    pub parsed: usize,
    pub skipped: usize,
    pub bytes: u64,
    pub started_ms: Option<i64>,
    pub ended_ms: Option<i64>,
    /// The distinct working folders (or projects) the sessions name.
    pub projects: Vec<String>,
}

/// One session the scan found.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionRow {
    pub tool: String,
    pub session_id: String,
    pub path: String,
    pub cwd: Option<String>,
    pub started_ms: Option<i64>,
    pub ended_ms: Option<i64>,
    pub messages: usize,
    pub bytes: u64,
    pub state: RowState,
    pub content_hash: Option<String>,
    /// Why it was skipped or could not be read.
    pub reason: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RowState {
    Parsed,
    Skipped,
    Failed,
}

impl RowState {
    pub fn name(self) -> &'static str {
        match self {
            RowState::Parsed => "parsed",
            RowState::Skipped => "skipped",
            RowState::Failed => "failed",
        }
    }
}

/// Something the scan could not read, with the reason the person sees. A file read only partly is listed
/// here too (it stays a parsed row, not a failed one), with its parse report: the counts and offsets of
/// what was skipped.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Problem {
    pub tool: String,
    pub path: String,
    pub reason: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub report: Option<parsers::ParseReport>,
}

/// The panel's totals.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Summary {
    pub sessions: usize,
    pub parsed: usize,
    pub duplicates: usize,
    pub failed: usize,
    pub bytes: u64,
    pub projects: usize,
}

/// Run the scan. Reads the known stores (and the person's folders), parses what it can, and returns the
/// inventory. No store is written; the plan is written by the caller.
pub fn scan(request: &Request) -> Inventory {
    let now = request.now_ms;
    let mut inventory = Inventory {
        plan_id: plan::new_plan_id(now),
        created_ms: now,
        os: request.home.os.name().to_string(),
        consent: request.consent.clone(),
        tools: Vec::new(),
        sessions: Vec::new(),
        problems: Vec::new(),
        summary: Summary::default(),
    };
    let wanted: Vec<Tool> = if request.tools.is_empty() { Tool::ALL.to_vec() } else { request.tools.clone() };
    let stores = stores::discover(&request.home);
    // A session's content hash names the session: the same hash found twice is one session imported
    // once, and the second copy is named in the inventory (§7.2).
    let mut seen: HashMap<String, String> = HashMap::new();
    for tool in wanted {
        let store = stores.iter().find(|s| s.tool == tool);
        let mut scanned = scan_tool(tool, store, request, &mut seen);
        inventory.summary.sessions += scanned.line.sessions;
        inventory.summary.parsed += scanned.line.parsed;
        inventory.summary.duplicates += scanned.line.skipped;
        inventory.summary.bytes += scanned.line.bytes;
        inventory.sessions.append(&mut scanned.rows);
        inventory.problems.append(&mut scanned.problems);
        inventory.tools.push(scanned.line);
    }
    inventory.summary.failed = inventory.sessions.iter().filter(|r| r.state == RowState::Failed).count();
    inventory.summary.projects = inventory
        .sessions
        .iter()
        .filter_map(|r| r.cwd.clone())
        .collect::<std::collections::BTreeSet<_>>()
        .len();
    inventory
}

/// Whether the never-read list covers `source`, or the file that is read in its place: a Copilot session is a folder,
/// and its chat is the `events.jsonl` inside it, which a file's own path or a name pattern means just as well.
fn never_read_source(tool: Tool, source: &Path, request: &Request) -> bool {
    let fold = request.home.os != Os::Linux;
    let covered = |path: &Path| never_read::excluded(path, &request.exclusions, fold);
    covered(source) || (tool == Tool::Copilot && covered(&source.join("events.jsonl")))
}

/// A cheap read-only stamp of every source file the request would read: path, size and modified time. The
/// ongoing watcher skips a scan when the stamp is unchanged. A SQLite store in WAL mode (Cursor, OpenCode)
/// can change only its `-wal` sidecar while the database file's size and time stand still, so a present
/// sidecar contributes its own stamp beside its database; a missing one contributes nothing.
pub fn source_stamp(request: &Request) -> String {
    let wanted: Vec<Tool> = if request.tools.is_empty() { Tool::ALL.to_vec() } else { request.tools.clone() };
    let stores = stores::discover(&request.home);
    let mut parts: Vec<String> = Vec::new();
    for tool in wanted {
        let store = stores.iter().find(|s| s.tool == tool);
        let sources = match tool {
            Tool::Aider | Tool::Exports => sources_in_extra_folders(tool, request),
            _ => store.map(|s| parsers::session_files(tool, &s.paths)).unwrap_or_default(),
        };
        for source in sources {
            if never_read_source(tool, &source, request) {
                continue;
            }
            parts.push(file_stamp(&source).unwrap_or_else(|| format!("{}:0:0", source.to_string_lossy())));
            // A session kept as a folder (Copilot) grows inside it: the folder's own size and time don't move.
            if let Some(stamp) = file_stamp(&source.join("events.jsonl")) {
                parts.push(stamp);
            }
            let wal = PathBuf::from(format!("{}-wal", source.to_string_lossy()));
            if let Some(stamp) = file_stamp(&wal) {
                parts.push(stamp);
            }
        }
    }
    parts.sort();
    parts.join("|")
}

/// One file's stamp part: its path, size and modified time in milliseconds, or nothing when it cannot be read.
fn file_stamp(path: &Path) -> Option<String> {
    let meta = std::fs::metadata(path).ok()?;
    let mtime = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_millis())
        .unwrap_or(0);
    Some(format!("{}:{}:{mtime}", path.to_string_lossy(), meta.len()))
}

/// One tool's part of a scan: its rows, the reasons it could not read some sources, and its panel line.
struct ToolScan {
    line: ToolInventory,
    rows: Vec<SessionRow>,
    problems: Vec<Problem>,
}

/// Scan one tool's store: every session file it has, parsed and hashed, then the keeper pass and the
/// content dedupe against the shared `seen`, in that order (see below).
fn scan_tool(tool: Tool, store: Option<&stores::Store>, request: &Request, seen: &mut HashMap<String, String>) -> ToolScan {
    let mut rows: Vec<SessionRow> = Vec::new();
    let mut problems: Vec<Problem> = Vec::new();
    // The bytes a tool holds are its sources' sizes, counted once: one export zip is one file even
    // when it holds many conversations.
    let mut sources_seen: BTreeMap<String, u64> = BTreeMap::new();
    let sources = match tool {
        Tool::Aider | Tool::Exports => sources_in_extra_folders(tool, request),
        _ => store.map(|s| parsers::session_files(tool, &s.paths)).unwrap_or_default(),
    };
    for source in sources {
        if never_read_source(tool, &source, request) {
            continue;
        }
        let bytes = size_of(&source);
        sources_seen.insert(source.to_string_lossy().into_owned(), bytes);
        if bytes > MAX_SOURCE_BYTES {
            problems.push(Problem {
                tool: tool.id().to_string(),
                path: source.to_string_lossy().into_owned(),
                reason: format!("larger than the {} GiB import cap", MAX_SOURCE_BYTES / (1024 * 1024 * 1024)),
                report: None,
            });
            rows.push(row(tool, &source, bytes, RowState::Failed, None, Some("larger than the import cap")));
            continue;
        }
        let warnings = parsers::parse_into(tool, &source, &mut |session| {
            if let Some(problem) = over_cap_problem(tool, &source, &session) {
                problems.push(problem);
            }
            rows.push(session_row(tool, &source, &session));
        });
        match warnings {
            Ok(warnings) => {
                // A file with a bad line is still read: the session row stays parsed and the file is listed
                // under "could not be read" with what was skipped.
                for warning in warnings {
                    problems.push(Problem {
                        tool: tool.id().to_string(),
                        path: warning.path.clone(),
                        reason: warning.reason(),
                        report: Some(warning),
                    });
                }
            }
            Err(reason) => {
                problems.push(Problem {
                    tool: tool.id().to_string(),
                    path: source.to_string_lossy().into_owned(),
                    reason: reason.clone(),
                    report: None,
                });
                rows.push(row(tool, &source, bytes, RowState::Failed, None, Some(&reason)));
            }
        }
    }

    // Cursor keeps one chat in two of its stores with different text (composer and search index), so the
    // content hash cannot see the pair. Every other tool's duplicates are caught by the hash, and two
    // versions whose content differs are two versions the import keeps (§7.2). The keeper pass runs first:
    // deduping by content first would record a hash against an index copy the keeper then drops, and the
    // content only that copy carried would have no surviving row left to be imported from.
    dedupe_same_session(tool, &mut rows);
    dedupe_by_content(&mut rows, seen);
    let paths = store
        .map(|s| s.paths.clone())
        .unwrap_or_default()
        .into_iter()
        .map(|p| p.to_string_lossy().into_owned())
        .collect();
    let mut projects: BTreeMap<String, ()> = BTreeMap::new();
    for r in &rows {
        if let Some(cwd) = &r.cwd {
            projects.insert(cwd.clone(), ());
        }
    }
    let line = ToolInventory {
        tool,
        label: tool.label().to_string(),
        capability: tool.capability().name().to_string(),
        limit_note: tool.limit_note().to_string(),
        found: store.map(|s| s.found).unwrap_or(false) || !rows.is_empty(),
        paths,
        sessions: rows.len(),
        parsed: rows.iter().filter(|r| r.state == RowState::Parsed).count(),
        skipped: rows.iter().filter(|r| r.state == RowState::Skipped).count(),
        bytes: sources_seen.values().sum(),
        started_ms: rows.iter().filter_map(|r| r.started_ms).min(),
        ended_ms: rows.iter().filter_map(|r| r.ended_ms).max(),
        projects: projects.keys().cloned().collect(),
    };
    ToolScan { line, rows, problems }
}

/// A session longer than the per-session cap is read only partly: its row stays parsed (the kept prefix is
/// real) but the loss is listed, never a silent full success (#50069).
fn over_cap_problem(tool: Tool, source: &Path, session: &Session) -> Option<Problem> {
    (session.dropped_messages > 0).then(|| Problem {
        tool: tool.id().to_string(),
        path: source.to_string_lossy().into_owned(),
        reason: format!(
            "only the first {} of {} messages could be read; the rest were dropped at the per-session cap",
            session.messages.len(),
            session.messages.len() + session.dropped_messages
        ),
        report: None,
    })
}

/// The same conversation can live in two of Cursor's stores: a chat in its composer database and again in
/// its search index, with different text, so the content hash cannot see it. The session id can, and the
/// composer copy (the one with real messages) is the copy kept. Other tools are not deduped this way: for
/// them two versions that differ are two versions, and the import keeps both (§7.2).
fn dedupe_same_session(tool: Tool, rows: &mut [SessionRow]) {
    if tool != Tool::Cursor {
        return;
    }
    let mut first: HashMap<String, usize> = HashMap::new();
    for index in 0..rows.len() {
        if rows[index].state != RowState::Parsed {
            continue;
        }
        let Some(&held) = first.get(&rows[index].session_id) else {
            first.insert(rows[index].session_id.clone(), index);
            continue;
        };
        let keep_new = rows[index].tool == "cursor"
            && rows[index].path.ends_with("state.vscdb")
            && !rows[held].path.ends_with("state.vscdb");
        let (keeper, dropped) = if keep_new { (index, held) } else { (held, index) };
        let reason = format!("the same session is in {}", rows[keeper].path);
        rows[dropped].state = RowState::Skipped;
        rows[dropped].reason = Some(reason);
        rows[dropped].content_hash = None;
        first.insert(rows[index].session_id.clone(), keeper);
    }
}

/// Content dedupe over the rows that survive the keeper pass, in scan order: the first copy of each content
/// hash stays parsed and later copies are skipped as duplicates of it. `seen` is shared across tools, as
/// the scan order is, so a hash is only ever recorded against a surviving row.
fn dedupe_by_content(rows: &mut [SessionRow], seen: &mut HashMap<String, String>) {
    for r in rows.iter_mut() {
        if r.state != RowState::Parsed {
            continue;
        }
        let Some(hash) = r.content_hash.clone() else { continue };
        let path = r.path.clone();
        if let Some(first) = seen.insert(hash, path) {
            r.state = RowState::Skipped;
            r.reason = Some(format!("duplicate of {first}"));
        }
    }
}

/// A parsed session's row, carrying its content hash for the dedupe pass in `scan_tool`.
fn session_row(tool: Tool, source: &Path, session: &Session) -> SessionRow {
    let hash = session.content_hash();
    let mut drawn = row(tool, source, session.bytes, RowState::Parsed, Some(hash), None);
    let (started, ended) = session.date_range();
    drawn.session_id = session.session_id.clone();
    drawn.cwd = session.cwd.clone();
    drawn.started_ms = started;
    drawn.ended_ms = ended;
    drawn.messages = session.messages.len();
    drawn
}

/// A row's skeleton: the fields the parser fills in later.
fn row(tool: Tool, source: &Path, bytes: u64, state: RowState, hash: Option<String>, reason: Option<&str>) -> SessionRow {
    SessionRow {
        tool: tool.id().to_string(),
        session_id: parsers::session_id_of(tool, source),
        path: source.to_string_lossy().into_owned(),
        cwd: None,
        started_ms: None,
        ended_ms: None,
        messages: 0,
        bytes,
        state,
        content_hash: hash,
        reason: reason.map(str::to_string),
    }
}

/// The sources of a repository-level or export store: the folders the person added, one level deep for
/// repositories, and the zips directly inside them.
fn sources_in_extra_folders(tool: Tool, request: &Request) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for folder in &request.extra_folders {
        if !folder.is_dir() {
            // A zip picked directly is an export the person chose.
            if tool == Tool::Exports && parsers::looks_like_export(folder) {
                out.push(folder.clone());
            }
            continue;
        }
        match tool {
            Tool::Aider => {
                for dir in [folder.clone()].into_iter().chain(one_level_of(folder)) {
                    let history = dir.join(".aider.chat.history.md");
                    if history.is_file() {
                        out.push(history);
                    }
                }
            }
            Tool::Exports => {
                // Only a zip that holds a conversations.json: another zip is not an export.
                out.extend(entries_of(folder).into_iter().filter(|path| parsers::looks_like_export(path)));
            }
            _ => {}
        }
    }
    out
}

/// The folders directly under `dir` (one level: a person's projects folder, not a walk of the home).
fn one_level_of(dir: &Path) -> Vec<PathBuf> {
    entries_of(dir).into_iter().filter(|p| p.is_dir()).collect()
}

/// What is directly in `dir`, by name: of two copies of a session the first found is kept, so the order must not be the disk's.
fn entries_of(dir: &Path) -> Vec<PathBuf> {
    let mut paths: Vec<PathBuf> = std::fs::read_dir(dir).map(|entries| entries.flatten().map(|e| e.path()).collect()).unwrap_or_default();
    paths.sort();
    paths
}

/// The size of a file or of every file in a session folder.
fn size_of(path: &Path) -> u64 {
    if path.is_file() {
        return std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    }
    walk_size(path, 0)
}

fn walk_size(dir: &Path, depth: usize) -> u64 {
    if depth > 4 {
        return 0;
    }
    std::fs::read_dir(dir)
        .map(|entries| {
            entries
                .flatten()
                .map(|e| {
                    let p = e.path();
                    if p.is_dir() {
                        walk_size(&p, depth + 1)
                    } else {
                        std::fs::metadata(&p).map(|m| m.len()).unwrap_or(0)
                    }
                })
                .sum()
        })
        .unwrap_or(0)
}

/// A parsed session as the canonical form, exposed for the importer and the tests.
pub fn canonical(session: &Session) -> Session {
    session.clone()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::move_in::stores::Os;

    fn request(home: &Path, now: i64) -> Request {
        Request {
            home: Home::for_os(Os::Linux, home),
            extra_folders: Vec::new(),
            exclusions: Vec::new(),
            tools: Vec::new(),
            consent: Consent::default(),
            now_ms: now,
        }
    }

    /// A Claude Code store with two sessions: one recorded twice (a duplicate file) and one that does
    /// not parse.
    fn claude_home(dir: &Path) -> PathBuf {
        let projects = dir.join(".claude").join("projects").join("-work-site");
        std::fs::create_dir_all(&projects).unwrap();
        let line = |uuid: &str| {
            format!(
                r#"{{"type":"user","sessionId":"s1","cwd":"/work/site","timestamp":"2026-12-01T10:00:00.000Z","uuid":"{uuid}","message":{{"role":"user","content":"hello"}}}}"#
            )
        };
        std::fs::write(projects.join("s1.jsonl"), format!("{}\n", line("a"))).unwrap();
        std::fs::write(projects.join("s1-copy.jsonl"), format!("{}\n", line("a"))).unwrap();
        std::fs::write(projects.join("broken.jsonl"), "not json at all\n").unwrap();
        dir.to_path_buf()
    }

    #[test]
    fn the_scan_counts_parses_and_names_duplicates_and_failures() {
        let dir = tempfile::tempdir().unwrap();
        let home = claude_home(dir.path());
        let inv = scan(&request(&home, 1_700_000_000_000));
        let claude = inv.tools.iter().find(|t| t.tool == Tool::ClaudeCode).unwrap();
        assert!(claude.found);
        assert_eq!(claude.sessions, 3);
        assert_eq!((claude.parsed, claude.skipped), (1, 1), "one parsed, one duplicate, one failed");
        assert_eq!(inv.summary.sessions, 3);
        assert_eq!(inv.summary.duplicates, 1);
        assert_eq!(inv.summary.failed, 1);
        assert_eq!(inv.problems.len(), 1, "the broken file has a reason");
        assert_eq!(inv.summary.projects, 1);
        assert_eq!(claude.projects, vec!["/work/site"]);
        // A second store with nothing in it is reported as looked for, not parsed.
        let codex = inv.tools.iter().find(|t| t.tool == Tool::Codex).unwrap();
        assert!(!codex.found);
        assert_eq!(codex.sessions, 0);
    }

    #[test]
    fn a_file_with_a_corrupt_line_between_good_ones_is_parsed_and_listed_partly_read() {
        let dir = tempfile::tempdir().unwrap();
        let projects = dir.path().join(".claude").join("projects").join("-work-site");
        std::fs::create_dir_all(&projects).unwrap();
        let line = |id: &str, text: &str| {
            format!(
                r#"{{"type":"user","sessionId":"{id}","cwd":"/work/site","timestamp":"2026-12-01T10:00:00.000Z","message":{{"role":"user","content":"{text}"}}}}"#
            )
        };
        let first = line("s1", "hello");
        let corrupt = r#"{"type":"assistant","message":{"role":"assistant""#;
        let last = line("s1", "world");
        std::fs::write(projects.join("s1.jsonl"), format!("{first}\n{corrupt}\n{last}\n")).unwrap();
        let inv = scan(&request(dir.path(), 1));
        let claude = inv.tools.iter().find(|t| t.tool == Tool::ClaudeCode).unwrap();
        assert_eq!((claude.sessions, claude.parsed, claude.skipped), (1, 1, 0), "read, not skipped or failed");
        assert_eq!(inv.summary.failed, 0, "a partly read file is read, not failed");
        assert_eq!(inv.sessions[0].state, RowState::Parsed);
        assert_eq!(inv.sessions[0].messages, 2, "the good records on both sides are kept");
        assert_eq!(inv.problems.len(), 1, "the partial read is listed under what could not be fully read");
        let problem = &inv.problems[0];
        assert_eq!(problem.tool, "claude_code");
        assert!(problem.path.ends_with("s1.jsonl"));
        assert!(problem.reason.starts_with("partly read: 1 of 3 lines skipped; offsets: "), "{}", problem.reason);
        let report = problem.report.as_ref().expect("the per-file parse report is kept");
        assert_eq!((report.parsed, report.skipped, report.partial), (2, 1, true));
        assert_eq!(report.offsets, vec![(first.len() + 1) as u64]);
        assert_eq!(report.error, None);
    }

    // #50069: a session longer than the per-session cap keeps its parsed prefix row but is listed as not
    // fully read — never reported as a silent, complete parse.
    #[test]
    fn a_session_over_the_message_cap_is_listed_as_partly_read() {
        use crate::backend::move_in::session::MAX_SESSION_MESSAGES;
        let dir = tempfile::tempdir().unwrap();
        let projects = dir.path().join(".claude").join("projects").join("-work-site");
        std::fs::create_dir_all(&projects).unwrap();
        let line = r#"{"type":"user","sessionId":"s1","cwd":"/work/site","timestamp":"2026-12-01T10:00:00.000Z","message":{"role":"user","content":"hello"}}"#;
        let mut text = String::with_capacity((line.len() + 1) * (MAX_SESSION_MESSAGES + 3));
        for _ in 0..MAX_SESSION_MESSAGES + 3 {
            text.push_str(line);
            text.push('\n');
        }
        std::fs::write(projects.join("s1.jsonl"), text).unwrap();
        let inv = scan(&request(dir.path(), 1));
        assert_eq!(inv.sessions.len(), 1);
        assert_eq!(inv.sessions[0].state, RowState::Parsed, "the kept prefix is a real parsed row");
        assert_eq!(inv.sessions[0].messages, MAX_SESSION_MESSAGES);
        assert_eq!(inv.summary.failed, 0);
        assert_eq!(inv.problems.len(), 1, "the dropped tail is listed, not silent: {:?}", inv.problems);
        assert!(
            inv.problems[0].reason.contains(&format!("of {} messages", MAX_SESSION_MESSAGES + 3)),
            "{}",
            inv.problems[0].reason
        );
    }

    #[test]
    fn an_empty_store_gives_an_empty_inventory_not_an_error() {
        let dir = tempfile::tempdir().unwrap();
        let inv = scan(&request(dir.path(), 1));
        assert_eq!(inv.sessions.len(), 0);
        assert_eq!(inv.tools.len(), Tool::ALL.len(), "every tool still gets a line");
        assert_eq!(inv.plan_id, format!("1-{}", std::process::id()));
    }

    #[test]
    fn an_excluded_folder_is_not_read() {
        let dir = tempfile::tempdir().unwrap();
        let home = claude_home(dir.path());
        let mut req = request(&home, 1);
        req.exclusions = vec![home.join(".claude").to_string_lossy().into_owned()];
        let inv = scan(&req);
        assert!(inv.sessions.is_empty(), "{:?}", inv.sessions);
    }

    #[test]
    fn a_never_read_file_leaves_a_copilot_chat_out() {
        let dir = tempfile::tempdir().unwrap();
        let session = dir.path().join(".copilot").join("session-state").join("s1");
        std::fs::create_dir_all(&session).unwrap();
        let events = session.join("events.jsonl");
        let chat = concat!(
            r#"{"type":"session.start","data":{"sessionId":"s1","version":1}}"#,
            "\n",
            r#"{"type":"user.message","data":{"content":"why 500s"}}"#,
            "\n",
        );
        std::fs::write(&events, chat).unwrap();
        let mut req = request(dir.path(), 1);
        req.tools = vec![Tool::Copilot];
        assert_eq!(scan(&req).summary.parsed, 1, "read when nothing leaves it out");
        assert_ne!(source_stamp(&req), "");
        let file = events.to_string_lossy().into_owned();
        for entry in ["*.jsonl", "**/events.jsonl", file.as_str()] {
            req.exclusions = vec![entry.to_string()];
            assert!(scan(&req).sessions.is_empty(), "{entry}");
            assert_eq!(source_stamp(&req), "", "{entry}");
        }
    }

    #[test]
    fn a_copilot_chat_that_grows_changes_the_stamp() {
        let dir = tempfile::tempdir().unwrap();
        let session = dir.path().join(".copilot").join("session-state").join("s1");
        std::fs::create_dir_all(&session).unwrap();
        let events = session.join("events.jsonl");
        std::fs::write(&events, "{\"type\":\"session.start\"}\n").unwrap();
        let mut req = request(dir.path(), 1);
        req.tools = vec![Tool::Copilot];
        let before = source_stamp(&req);
        std::fs::write(&events, "{\"type\":\"session.start\"}\n{\"type\":\"user.message\"}\n").unwrap();
        assert_ne!(source_stamp(&req), before);
    }

    #[test]
    fn the_scan_writes_nothing_to_the_stores() {
        let dir = tempfile::tempdir().unwrap();
        let home = claude_home(dir.path());
        let before = listing(&home);
        scan(&request(&home, 1));
        assert_eq!(listing(&home), before, "a dry run reads only");
    }

    /// Every path under `dir` with its size, for the no-writes test.
    fn listing(dir: &Path) -> Vec<(String, u64)> {
        let mut out = Vec::new();
        let mut stack = vec![dir.to_path_buf()];
        while let Some(d) = stack.pop() {
            for e in std::fs::read_dir(&d).unwrap().flatten() {
                let p = e.path();
                if p.is_dir() {
                    stack.push(p);
                } else {
                    out.push((p.to_string_lossy().into_owned(), std::fs::metadata(&p).unwrap().len()));
                }
            }
        }
        out.sort();
        out
    }

    #[test]
    fn a_folder_the_person_added_is_read_for_repositories_one_level_down() {
        let dir = tempfile::tempdir().unwrap();
        let repos = dir.path().join("work");
        std::fs::create_dir_all(repos.join("site")).unwrap();
        std::fs::write(repos.join("site").join(".aider.chat.history.md"), AIDER).unwrap();
        let mut req = request(dir.path(), 1);
        req.extra_folders = vec![repos];
        req.tools = vec![Tool::Aider];
        let inv = scan(&req);
        assert_eq!(inv.sessions.len(), 1);
        assert!(inv.sessions[0].path.ends_with("site/.aider.chat.history.md") || inv.sessions[0].path.contains("site"));
        assert_eq!(inv.tools[0].projects.len(), 1);
    }

    #[test]
    fn one_chat_in_two_cursor_stores_is_one_session() {
        let mut rows = vec![
            row(Tool::Cursor, Path::new("/h/conversation-search.db"), 10, RowState::Parsed, Some("idx".into()), None),
            row(Tool::Cursor, Path::new("/h/state.vscdb"), 10, RowState::Parsed, Some("composer".into()), None),
        ];
        rows[0].session_id = "c1".into();
        rows[1].session_id = "c1".into();
        dedupe_same_session(Tool::Cursor, &mut rows);
        // The composer copy (real messages) is kept even though the index was read first.
        assert_eq!(rows[1].state, RowState::Parsed);
        assert_eq!(rows[0].state, RowState::Skipped);
        assert_eq!(rows[0].reason.as_deref(), Some("the same session is in /h/state.vscdb"));
        assert_eq!(rows[1].reason, None);
        // Two different chats are two sessions.
        let mut rows = vec![
            row(Tool::Cursor, Path::new("/h/state.vscdb"), 10, RowState::Parsed, Some("a".into()), None),
            row(Tool::Cursor, Path::new("/h/state.vscdb"), 10, RowState::Parsed, Some("b".into()), None),
        ];
        rows[0].session_id = "c1".into();
        rows[1].session_id = "c2".into();
        dedupe_same_session(Tool::Cursor, &mut rows);
        assert!(rows.iter().all(|r| r.state == RowState::Parsed));
    }

    #[test]
    fn the_keeper_pass_runs_before_content_dedupe_so_no_content_is_lost() {
        // Index copies A and B carry the same content (hash H) under different session ids; the composer
        // copy of A carries different text (hash J). Deduping by content first would skip B as a duplicate
        // of index A, then the keeper would drop index A for the composer — and H would have no parsed copy
        // left. With the keeper first, B is the surviving copy of H.
        let mut rows = vec![
            row(Tool::Cursor, Path::new("/h/conversation-search.db"), 10, RowState::Parsed, Some("H".into()), None),
            row(Tool::Cursor, Path::new("/h/conversation-search.db"), 10, RowState::Parsed, Some("H".into()), None),
            row(Tool::Cursor, Path::new("/h/state.vscdb"), 10, RowState::Parsed, Some("J".into()), None),
        ];
        rows[0].session_id = "a".into();
        rows[1].session_id = "b".into();
        rows[2].session_id = "a".into();
        let mut seen: HashMap<String, String> = HashMap::new();
        dedupe_same_session(Tool::Cursor, &mut rows);
        dedupe_by_content(&mut rows, &mut seen);
        assert_eq!(rows[0].state, RowState::Skipped, "the index copy of a is dropped for the composer");
        assert_eq!(rows[1].state, RowState::Parsed, "the other copy of H survives and is imported");
        assert_eq!(rows[2].state, RowState::Parsed, "the composer copy of a is kept");
        assert_eq!(seen.get("H").map(String::as_str), Some("/h/conversation-search.db"));
        assert_eq!(seen.get("J").map(String::as_str), Some("/h/state.vscdb"));
    }

    #[test]
    fn two_versions_of_one_conversation_elsewhere_are_both_kept() {
        // Export snapshots can carry the same conversation id with different content: that is a newer
        // version of the conversation, which the import keeps, not Cursor's duplicated chat.
        let mut rows = vec![
            row(Tool::Exports, Path::new("/h/export-1.zip"), 10, RowState::Parsed, Some("old".into()), None),
            row(Tool::Exports, Path::new("/h/export-2.zip"), 10, RowState::Parsed, Some("new".into()), None),
        ];
        rows[0].session_id = "c1".into();
        rows[1].session_id = "c1".into();
        dedupe_same_session(Tool::Exports, &mut rows);
        assert!(rows.iter().all(|r| r.state == RowState::Parsed), "both versions stay importable");
    }

    #[test]
    fn a_folder_two_tools_used_is_one_project() {
        let dir = tempfile::tempdir().unwrap();
        let projects = dir.path().join(".claude").join("projects").join("-work-site");
        std::fs::create_dir_all(&projects).unwrap();
        std::fs::write(
            projects.join("s1.jsonl"),
            r#"{"type":"user","sessionId":"s1","cwd":"/work/site","timestamp":"2026-12-01T10:00:00.000Z","message":{"role":"user","content":"hi"}}"#,
        )
        .unwrap();
        let sessions = dir.path().join(".codex").join("sessions").join("2026").join("12").join("01");
        std::fs::create_dir_all(&sessions).unwrap();
        std::fs::write(
            sessions.join("rollout-x.jsonl"),
            concat!(
                r#"{"timestamp":"2026-12-01T10:00:00.000Z","type":"session_meta","payload":{"id":"c1","cwd":"/work/site"}}"#,
                "\n",
                r#"{"timestamp":"2026-12-01T10:00:01.000Z","type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"hi"}]}}"#,
                "\n"
            ),
        )
        .unwrap();
        let inv = scan(&request(dir.path(), 1));
        assert_eq!(inv.summary.projects, 1, "{:?}", inv.tools.iter().map(|t| (t.tool, &t.projects)).collect::<Vec<_>>());
    }

    #[test]
    fn another_zip_in_a_folder_is_not_an_export_and_not_a_failure() {
        let dir = tempfile::tempdir().unwrap();
        let docs = dir.path().join("downloads");
        std::fs::create_dir_all(&docs).unwrap();
        let other = docs.join("photos.zip");
        {
            let file = std::fs::File::create(&other).unwrap();
            let mut zip = zip::ZipWriter::new(file);
            zip.start_file("readme.txt", zip::write::SimpleFileOptions::default()).unwrap();
            std::io::Write::write_all(&mut zip, b"not a conversation").unwrap();
            zip.finish().unwrap();
        }
        let mut req = request(dir.path(), 1);
        req.tools = vec![Tool::Exports];
        req.extra_folders = vec![docs];
        let inv = scan(&req);
        assert!(inv.sessions.is_empty(), "{:?}", inv.sessions);
        assert!(inv.problems.is_empty(), "{:?}", inv.problems);
    }

    const AIDER: &str = "# aider chat started at 2026-05-20 10:00:00\n\n#### add a test\n\n> Tokens: 1k sent\n\n#### now the fix\n";

    #[test]
    fn the_stamp_changes_when_only_the_wal_sidecar_changes() {
        // A Cursor store is a SQLite database in globalStorage; in WAL mode new messages can land only in
        // its `-wal` sidecar, so the ongoing watcher must see the stamp move (and must not require one).
        let dir = tempfile::tempdir().unwrap();
        let storage = dir.path().join(".config").join("Cursor").join("User").join("globalStorage");
        std::fs::create_dir_all(&storage).unwrap();
        let db = storage.join("state.vscdb");
        std::fs::write(&db, b"main database").unwrap();
        let mut req = request(dir.path(), 1);
        req.tools = vec![Tool::Cursor];

        let before = source_stamp(&req);
        assert!(before.contains("state.vscdb"), "{before}");
        assert_eq!(source_stamp(&req), before, "no sidecar, no change: the stamp is stable");

        let wal = storage.join("state.vscdb-wal");
        std::fs::write(&wal, b"new messages").unwrap();
        let with_wal = source_stamp(&req);
        assert_ne!(with_wal, before, "an appearing sidecar changes the stamp");
        assert!(with_wal.contains("state.vscdb-wal"), "{with_wal}");

        std::fs::write(&wal, b"new messages, and more").unwrap();
        assert_ne!(source_stamp(&req), with_wal, "a changed sidecar changes the stamp while the database stands still");
        assert_eq!(std::fs::read(&db).unwrap(), b"main database", "the test never touched the database file");
    }
}
