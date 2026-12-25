// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Claude Code history adapter.
//! Scans for session JSONL files across both the user's global Claude homes and
//! the AgentMux-isolated homes that current agents actually write to:
//!   - ~/.claude/projects/ and ~/.config/claude-*/projects/ (global / legacy)
//!   - <AGENTMUX_SHARED_DIR>/providers/claude/projects/ (default isolated home)
//!   - <AGENTMUX_SHARED_DIR>/identities/<account_id>/claude/projects/ (per account, global)
//!   - <home>/channels/*/identities/*/claude/projects/ and
//!     <home>/dev/*/(*/)?identities/*/claude/projects/ (per-channel isolated —
//!     Step 4 of docs/specs/SPEC_AGENT_IDENTITY_HISTORY_PERSISTENCE_PROTOCOL_2026_08_16.md.
//!     Step 3 links these forward to the global location, but history written
//!     before that fix landed, or for an account whose link creation failed
//!     (best-effort, can fail), still has real data only under these
//!     per-channel paths — scanned here so it stays discoverable rather than
//!     requiring a manual filesystem search.)

use std::collections::HashSet;
use std::fs;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use super::adapter::*;

/// Where Claude homes live. The homes under them — one per account, and
/// channels — are listed again on every discovery ([`ClaudeHistoryAdapter::base_dirs`]),
/// because they are created while srv runs: an account added or switched
/// after srv started used to stay invisible until the next restart.
pub struct ClaudeHistoryAdapter {
    /// The user's home: `~/.claude` and `~/.config/claude-*`.
    user_home: Option<PathBuf>,
    /// `<shared>`: `providers/claude` and `identities/*`.
    shared_dir: Option<PathBuf>,
    /// AgentMux's home: `channels/*/identities/*` and `dev/…/identities/*`.
    agentmux_home: Option<PathBuf>,
}

impl ClaudeHistoryAdapter {
    /// Push `path` onto `dirs` iff it's a real directory AND its
    /// canonical (symlink/junction-resolved) form hasn't already been
    /// pushed — the dedup key, not `path` itself, since two different
    /// `base_dirs` entries can be different paths to the same physical
    /// directory (a per-channel isolated `projects/` junction and the
    /// global location it points at). Falls back to the literal path
    /// when canonicalization fails (e.g. a dangling/broken link) rather
    /// than silently dropping it.
    fn push_deduped_dir(dirs: &mut Vec<PathBuf>, seen: &mut HashSet<PathBuf>, path: PathBuf) {
        if !path.is_dir() {
            return;
        }
        let key = fs::canonicalize(&path).unwrap_or_else(|_| path.clone());
        if seen.insert(key) {
            dirs.push(path);
        }
    }

    pub fn new() -> Self {
        // `AGENTMUX_SHARED_DIR` is exported by the launcher; fall back to
        // ~/.agentmux/shared so discovery still works in plain/test contexts.
        let shared_dir = agentmux_common::state_dir_env()
            .map(PathBuf::from)
            .or_else(|| crate::srv_info::agentmux_root().map(|root| root.join("shared")));
        // The account-wide root, not `DataPaths::from_env().home_dir`: inside
        // srv that answers with this version's data directory, which has no
        // `channels/` or `dev/` to scan.
        let agentmux_home = crate::srv_info::agentmux_root();
        Self::with_roots(agentmux_common::home::dir(), shared_dir, agentmux_home)
    }

    pub fn with_roots(
        user_home: Option<PathBuf>,
        shared_dir: Option<PathBuf>,
        agentmux_home: Option<PathBuf>,
    ) -> Self {
        ClaudeHistoryAdapter { user_home, shared_dir, agentmux_home }
    }

    /// Every Claude `projects/` directory under the roots, as the filesystem
    /// stands now. Deduplicated by canonical (symlink/junction-resolved) path:
    /// after Step 3 above, a per-channel isolated `projects/` dir may be a
    /// junction pointing at the exact same physical location as one of the
    /// global `<shared>/...` entries, and scanning both would surface every
    /// session twice.
    fn base_dirs(&self, problems: &mut Vec<String>) -> Vec<PathBuf> {
        let mut base_dirs = Vec::new();
        let mut seen_canonical: HashSet<PathBuf> = HashSet::new();

        if let Some(home) = &self.user_home {
            // User's personal (non-isolated) Claude sessions
            Self::push_deduped_dir(&mut base_dirs, &mut seen_canonical, home.join(".claude").join("projects"));

            // Legacy multi-account convention: ~/.config/claude-*/projects/
            let config_dir = home.join(".config");
            if config_dir.is_dir() {
                if let Some(entries) = read_dir_or_note(problems, &config_dir) {
                    for entry in entries.flatten() {
                        let name = entry.file_name();
                        let name_str = name.to_string_lossy();
                        if name_str.starts_with("claude-") {
                            Self::push_deduped_dir(&mut base_dirs, &mut seen_canonical, entry.path().join("projects"));
                        }
                    }
                }
            }
        }

        // AgentMux-ISOLATED Claude homes — where agents spawned by current builds
        // actually write (AgentMux sets CLAUDE_CONFIG_DIR here at spawn time).
        // Without these, the history browse misses every AgentMux agent
        // conversation. See docs/specs/SPEC_UNIFIED_AGENT_HISTORY_STORE_2026-06-10.md.
        //   <shared>/providers/claude/projects/              (default, account-wide)
        //   <shared>/identities/<account_id>/claude/projects/ (per account, global)
        if let Some(shared) = &self.shared_dir {
            Self::push_deduped_dir(&mut base_dirs, &mut seen_canonical, shared.join("providers").join("claude").join("projects"));
            if let Some(entries) = read_dir_or_note(problems, &shared.join("identities")) {
                for entry in entries.flatten() {
                    Self::push_deduped_dir(&mut base_dirs, &mut seen_canonical, entry.path().join("claude").join("projects"));
                }
            }
        }

        // Per-channel ISOLATED identity dirs (SPEC_AGENT_IDENTITY_HISTORY_PERSISTENCE_PROTOCOL_2026_08_16.md
        // §4.4) — `<home>/channels/*/identities/*/claude/projects` and
        // `<home>/dev/*/identities/*/claude/projects` (or, when a dev clone
        // id is in play, one level deeper: `<home>/dev/*/*/identities/*/...`).
        if let Some(agentmux_home) = &self.agentmux_home {
            for root_name in ["channels", "dev"] {
                Self::scan_isolated_identities_under(
                    &agentmux_home.join(root_name),
                    &mut base_dirs,
                    &mut seen_canonical,
                    2,
                    problems,
                );
            }
        }

        base_dirs
    }

    /// Find every `identities/` directory up to `max_depth` levels under
    /// `root`, and for each, every `<account_id>/claude/projects` that
    /// exists. Bounded, not an unbounded recursive walk — channel/dev
    /// directory layouts are shallow by construction
    /// (`channels/<slug>/identities/`, `dev/<branch>/identities/` or
    /// `dev/<branch>/<clone_id>/identities/`), so depth 2 covers every
    /// known layout without risking an expensive filesystem walk if
    /// something unexpected is nested underneath.
    fn scan_isolated_identities_under(
        root: &Path,
        base_dirs: &mut Vec<PathBuf>,
        seen: &mut HashSet<PathBuf>,
        max_depth: u8,
        problems: &mut Vec<String>,
    ) {
        let Some(entries) = read_dir_or_note(problems, root) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_dir() {
                continue;
            }
            let identities = path.join("identities");
            if identities.is_dir() {
                if let Some(id_entries) = read_dir_or_note(problems, &identities) {
                    for id_entry in id_entries.flatten() {
                        Self::push_deduped_dir(base_dirs, seen, id_entry.path().join("claude").join("projects"));
                    }
                }
            }
            if max_depth > 1 {
                Self::scan_isolated_identities_under(&path, base_dirs, seen, max_depth - 1, problems);
            }
        }
    }

    /// Count subagent JSONL files in a session's subagents/ directory.
    fn count_subagents(session_dir: &Path) -> u32 {
        let subagents_dir = session_dir.join("subagents");
        if !subagents_dir.is_dir() {
            return 0;
        }
        fs::read_dir(&subagents_dir)
            .map(|entries| {
                entries
                    .flatten()
                    .filter(|e| {
                        let name = e.file_name();
                        let s = name.to_string_lossy();
                        s.starts_with("agent-") && s.ends_with(".jsonl")
                    })
                    .count() as u32
            })
            .unwrap_or(0)
    }

    /// Decode a project directory name back to a path.
    /// e.g., "C--Users-user--claw-agentx-workspace" → "C:/Users/user/.claw/agentx-workspace"
    /// This is lossy — real hyphens are indistinguishable from path separators.
    fn decode_project_path(encoded: &str) -> String {
        // Best-effort: replace leading drive pattern and path separators
        let mut result = encoded.to_string();
        // Restore drive letter colon: "C-" at start → "C:"
        if result.len() >= 2 && result.as_bytes()[1] == b'-' && result.as_bytes()[0].is_ascii_uppercase() {
            result = format!("{}:{}", &result[..1], &result[2..]);
        }
        // Replace remaining hyphens with forward slashes
        result = result.replace('-', "/");
        result
    }

    /// Parse the account id a session's absolute file path was
    /// discovered under, if any: `.../identities/<account_id>/claude/...`
    /// (both the always-global `<shared>/identities/...` location and the
    /// per-channel isolated `<home>/channels/*/identities/...` /
    /// `<home>/dev/*/(*/)?identities/...` locations share this same
    /// `identities/<account_id>/claude/` shape — see `new()`'s scan roots).
    /// Empty string for any other base_dir (personal `~/.claude`, the
    /// default `<shared>/providers/claude/projects`, legacy
    /// `~/.config/claude-*`) — those have no account to attribute to.
    fn identity_id_from_path(path: &Path) -> String {
        let components: Vec<String> = path
            .components()
            .map(|c| c.as_os_str().to_string_lossy().into_owned())
            .collect();
        for (i, comp) in components.iter().enumerate() {
            if comp == "identities" && components.get(i + 2).map(String::as_str) == Some("claude") {
                if let Some(bundle_id) = components.get(i + 1) {
                    return bundle_id.clone();
                }
            }
        }
        String::new()
    }
}

/// Record a directory or file discovery couldn't read. A path that no longer
/// exists isn't one: it was deleted (or never created), so nothing in it was
/// missed.
fn note_unreadable(problems: &mut Vec<String>, path: &Path, e: &std::io::Error) {
    if e.kind() != std::io::ErrorKind::NotFound {
        problems.push(format!("{}: {e}", path.display()));
    }
}

fn read_dir_or_note(problems: &mut Vec<String>, dir: &Path) -> Option<fs::ReadDir> {
    fs::read_dir(dir).map_err(|e| note_unreadable(problems, dir, &e)).ok()
}

fn metadata_or_note(problems: &mut Vec<String>, file: &Path) -> Option<fs::Metadata> {
    file.metadata().map_err(|e| note_unreadable(problems, file, &e)).ok()
}

/// A tool call's arguments as text, every one of them: `action: send, message: hello, to: vera`. A string stands as it
/// was written, at any depth, so a search for words with a quote, a line break or a backslash in them finds them.
fn arguments_text(input: &serde_json::Value) -> String {
    fn write(value: &serde_json::Value, out: &mut String) {
        match value {
            serde_json::Value::String(text) => out.push_str(text),
            serde_json::Value::Object(fields) => {
                for (i, (name, value)) in fields.iter().enumerate() {
                    if i > 0 {
                        out.push_str(", ");
                    }
                    out.push_str(name);
                    out.push_str(": ");
                    write(value, out);
                }
            }
            serde_json::Value::Array(items) => {
                for (i, item) in items.iter().enumerate() {
                    if i > 0 {
                        out.push_str(", ");
                    }
                    write(item, out);
                }
            }
            other => out.push_str(&other.to_string()),
        }
    }
    let mut out = String::new();
    write(input, &mut out);
    out
}

/// One conversation message from a Claude record — a transcript line or a
/// line of the stream-json output AgentMux keeps (`agent:<id>:current`); the
/// two share the message shape. `None` for anything that isn't a user or
/// assistant message with something in it (a tool-result frame, thinking only).
pub(crate) fn message_from_entry(entry: &serde_json::Value, timestamp: i64) -> Option<HistoryMessage> {
    let entry_type = entry.get("type").and_then(|v| v.as_str()).unwrap_or("");
    if entry_type == "user" {
        let content = if let Some(msg) = entry.pointer("/message/content") {
            if let Some(text) = msg.as_str() {
                text.to_string()
            } else if let Some(arr) = msg.as_array() {
                arr.iter()
                    .filter_map(|block| {
                        if block.get("type").and_then(|v| v.as_str()) == Some("text") {
                            block.get("text").and_then(|v| v.as_str()).map(String::from)
                        } else {
                            None
                        }
                    })
                    .collect::<Vec<_>>()
                    .join("\n")
            } else {
                String::new()
            }
        } else {
            String::new()
        };

        return (!content.is_empty()).then(|| HistoryMessage {
            role: "user".to_string(),
            content,
            timestamp,
            tool_uses: vec![],
            origin: None,
        });
    } else if entry_type == "assistant" {
        let mut text_parts = Vec::new();
        let mut tool_uses = Vec::new();

        if let Some(content_arr) = entry.pointer("/message/content").and_then(|v| v.as_array()) {
            for block in content_arr {
                let block_type = block.get("type").and_then(|v| v.as_str()).unwrap_or("");
                match block_type {
                    "text" => {
                        if let Some(text) = block.get("text").and_then(|v| v.as_str()) {
                            text_parts.push(text.to_string());
                        }
                    }
                    "tool_use" => {
                        let name = block
                            .get("name")
                            .and_then(|v| v.as_str())
                            .unwrap_or("unknown")
                            .to_string();
                        // Summarize first argument
                        let arg_summary = if let Some(input) = block.get("input") {
                            if let Some(obj) = input.as_object() {
                                // Take first key-value pair as summary
                                obj.iter()
                                    .next()
                                    .map(|(k, v)| {
                                        let val_str = if let Some(s) = v.as_str() {
                                            s.chars().take(100).collect::<String>()
                                        } else {
                                            v.to_string().chars().take(100).collect::<String>()
                                        };
                                        format!("{}: {}", k, val_str)
                                    })
                                    .unwrap_or_default()
                            } else {
                                String::new()
                            }
                        } else {
                            String::new()
                        };
                        tool_uses.push(ToolUseSummary {
                            name,
                            argument_summary: arg_summary,
                            arguments: block.get("input").map(arguments_text).unwrap_or_default(),
                        });
                    }
                    // Skip "thinking" blocks — they're internal reasoning
                    _ => {}
                }
            }
        }

        let content = text_parts.join("\n");
        return (!content.is_empty() || !tool_uses.is_empty()).then(|| HistoryMessage {
            role: "assistant".to_string(),
            content,
            timestamp,
            tool_uses,
            origin: None,
        });
    }
    None
}

impl HistoryAdapter for ClaudeHistoryAdapter {
    fn provider(&self) -> &str {
        "claude"
    }

    fn discover_files(&self) -> Result<Vec<DiscoveredFile>, HistoryError> {
        self.discover().map(|found| found.files)
    }

    fn discover(&self) -> Result<Discovery, HistoryError> {
        let mut files = Vec::new();
        let mut problems = Vec::new();

        for base_dir in &self.base_dirs(&mut problems) {
            let entries = match fs::read_dir(base_dir) {
                Ok(e) => e,
                Err(e) => {
                    note_unreadable(&mut problems, base_dir, &e);
                    continue;
                }
            };

            for project_entry in entries {
                let project_entry = match project_entry {
                    Ok(entry) => entry,
                    Err(e) => {
                        note_unreadable(&mut problems, base_dir, &e);
                        continue;
                    }
                };
                let project_path = project_entry.path();
                if !project_path.is_dir() {
                    // Top-level .jsonl files (session files at project root level)
                    if project_path.extension().map_or(false, |e| e == "jsonl") {
                        if let Some(meta) = metadata_or_note(&mut problems, &project_path) {
                            let mtime = meta
                                .modified()
                                .ok()
                                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                                .map(|d| d.as_millis() as i64)
                                .unwrap_or(0);
                            files.push(DiscoveredFile {
                                file_path: project_path.to_string_lossy().into(),
                                mtime_ms: mtime,
                            });
                        }
                    }
                    continue;
                }

                // Scan for .jsonl files inside project directories
                // These are session directories that may also contain subagents/
                let dir_entries = match fs::read_dir(&project_path) {
                    Ok(e) => e,
                    Err(e) => {
                        note_unreadable(&mut problems, &project_path, &e);
                        continue;
                    }
                };
                for file_entry in dir_entries {
                    let file_entry = match file_entry {
                        Ok(entry) => entry,
                        Err(e) => {
                            note_unreadable(&mut problems, &project_path, &e);
                            continue;
                        }
                    };
                    let file_path = file_entry.path();
                    if file_path.extension().map_or(false, |e| e == "jsonl") {
                        // Skip subagent files — those are children of sessions
                        if file_path
                            .parent()
                            .and_then(|p| p.file_name())
                            .map_or(false, |n| n == "subagents")
                        {
                            continue;
                        }
                        if let Some(meta) = metadata_or_note(&mut problems, &file_path) {
                            let mtime = meta
                                .modified()
                                .ok()
                                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                                .map(|d| d.as_millis() as i64)
                                .unwrap_or(0);
                            files.push(DiscoveredFile {
                                file_path: file_path.to_string_lossy().into(),
                                mtime_ms: mtime,
                            });
                        }
                    }
                }
            }
        }

        files.sort_by(|a, b| b.mtime_ms.cmp(&a.mtime_ms));
        Ok(Discovery { files, problems })
    }

    fn extract_meta(&self, file_path: &str) -> Result<Option<SessionMeta>, HistoryError> {
        let path = Path::new(file_path);
        let file = fs::File::open(path)?;
        let file_size = file.metadata()?.len();
        let reader = BufReader::new(file);

        let mut first_user_msg = String::new();
        let mut model = "unknown".to_string();
        let mut slug = String::new();
        let mut cwd = String::new();
        let mut git_branch = String::new();
        let mut entry_count = 0u32;
        let mut total_tokens: u64 = 0;
        let mut first_timestamp: i64 = 0;
        let mut last_timestamp: i64 = 0;
        let mut starts_undated = false;
        let mut session_id = String::new();

        // Extract session_id from filename (stem)
        if let Some(stem) = path.file_stem() {
            session_id = stem.to_string_lossy().into();
        }

        let mut lines_iter = reader.lines();
        let mut found_all_meta = false;

        while let Some(Ok(line)) = lines_iter.next() {
            if line.trim().is_empty() {
                continue;
            }

            let entry: serde_json::Value = match serde_json::from_str(&line) {
                Ok(v) => v,
                Err(_) => continue,
            };
            entry_count += 1;

            // Extract timestamp
            if let Some(ts_str) = entry.get("timestamp").and_then(|v| v.as_str()) {
                if let Ok(dt) = chrono::DateTime::parse_from_rfc3339(ts_str) {
                    let ts = dt.timestamp_millis();
                    if first_timestamp == 0 {
                        first_timestamp = ts;
                    }
                    last_timestamp = ts;
                }
            }

            // Extract session slug
            if slug.is_empty() {
                if let Some(s) = entry.get("slug").and_then(|v| v.as_str()) {
                    slug = s.to_string();
                }
            }

            // Extract session ID from entry if available
            if session_id.is_empty() {
                if let Some(s) = entry.get("sessionId").and_then(|v| v.as_str()) {
                    session_id = s.to_string();
                }
            }

            // Extract cwd
            if cwd.is_empty() {
                if let Some(c) = entry.get("cwd").and_then(|v| v.as_str()) {
                    cwd = c.to_string();
                }
            }

            // Extract git branch
            if git_branch.is_empty() {
                if let Some(b) = entry.get("gitBranch").and_then(|v| v.as_str()) {
                    git_branch = b.to_string();
                }
            }

            let entry_type = entry.get("type").and_then(|v| v.as_str()).unwrap_or("");

            // A conversation record before any dated one, itself undated:
            // the session started no later than it, and nothing says when.
            if first_timestamp == 0 && matches!(entry_type, "user" | "assistant") {
                starts_undated = true;
            }

            // Extract model from first assistant entry
            if model == "unknown" && entry_type == "assistant" {
                if let Some(m) = entry.pointer("/message/model").and_then(|v| v.as_str()) {
                    model = m.to_string();
                }
                // Accumulate tokens
                if let Some(usage) = entry.pointer("/message/usage") {
                    if let Some(out) = usage.get("output_tokens").and_then(|v| v.as_u64()) {
                        total_tokens += out;
                    }
                }
            } else if entry_type == "assistant" {
                // Still accumulate tokens for non-first assistant entries
                if let Some(usage) = entry.pointer("/message/usage") {
                    if let Some(out) = usage.get("output_tokens").and_then(|v| v.as_u64()) {
                        total_tokens += out;
                    }
                }
            }

            // Extract first user message for preview
            if first_user_msg.is_empty() && entry_type == "user" {
                if let Some(content) = entry.pointer("/message/content") {
                    if let Some(text) = content.as_str() {
                        first_user_msg = text.chars().take(200).collect();
                    } else if let Some(arr) = content.as_array() {
                        // Content can be an array of content blocks
                        for block in arr {
                            if block.get("type").and_then(|v| v.as_str()) == Some("text") {
                                if let Some(text) = block.get("text").and_then(|v| v.as_str()) {
                                    first_user_msg = text.chars().take(200).collect();
                                    break;
                                }
                            }
                        }
                    }
                }
            }

            // Early exit: once we have all metadata fields, count remaining lines cheaply
            if !first_user_msg.is_empty()
                && model != "unknown"
                && !cwd.is_empty()
                && !slug.is_empty()
            {
                found_all_meta = true;
                break;
            }
        }

        // Count remaining lines without parsing JSON (fast)
        if found_all_meta {
            for remaining_line in lines_iter {
                if let Ok(line) = remaining_line {
                    if !line.trim().is_empty() {
                        entry_count += 1;
                    }
                }
            }
        }

        if entry_count == 0 {
            return Ok(None);
        }

        // Fallback: decode project path from parent directory name
        if cwd.is_empty() {
            if let Some(parent_name) = path
                .parent()
                .and_then(|p| p.file_name())
                .map(|n| n.to_string_lossy().to_string())
            {
                cwd = Self::decode_project_path(&parent_name);
            }
        }

        // Count subagents
        let subagent_count = if let Some(parent) = path.parent() {
            let session_dir = parent.join(&session_id);
            Self::count_subagents(&session_dir)
        } else {
            0
        };

        let file_meta = fs::metadata(file_path)?;
        let modified_at = file_meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_millis() as i64)
            .unwrap_or(last_timestamp);

        Ok(Some(SessionMeta {
            session_id,
            file_path: file_path.to_string(),
            provider: "claude".to_string(),
            model,
            slug,
            working_directory: cwd,
            created_at: first_timestamp,
            modified_at,
            message_count: entry_count,
            first_user_message: first_user_msg,
            file_size_bytes: file_size,
            git_branch,
            total_tokens,
            subagent_count,
            identity_id: Self::identity_id_from_path(path),
            starts_undated,
        }))
    }

    fn parse_file(&self, file_path: &str) -> Result<Option<HistorySession>, HistoryError> {
        // First extract meta
        let meta = match self.extract_meta(file_path)? {
            Some(m) => m,
            None => return Ok(None),
        };
        let (messages, skipped_records) = parse_messages(Path::new(file_path))?;
        Ok(Some(HistorySession { meta, messages, skipped_records }))
    }
}

/// A transcript's messages, read one line at a time without ever holding the file.
///
/// This is the request path for opening a conversation and for `SearchHistory`, and a transcript
/// is not small: the busiest machine holds single conversation files hundreds of MB long. Reading
/// the file whole made one allocation its size — the 80 MB, then 168 MB, largest allocations in
/// the `srv memory` line — and then a `Vec` of a slice per line and a parsed value per line on top
/// of it. Streamed, the read buffer stays 8 KiB and only the messages are kept.
///
/// A line that can't be parsed is counted in `skipped_records`, except an unterminated last line:
/// the CLI appends while the agent runs, so that one is an append in progress, not damage.
fn parse_messages(path: &Path) -> Result<(Vec<HistoryMessage>, u32), HistoryError> {
    let file = fs::File::open(path)?;
    parse_messages_from(BufReader::new(file))
}

/// [`parse_messages`] over any reader — the seam the streaming test drives.
fn parse_messages_from<R: BufRead>(mut reader: R) -> Result<(Vec<HistoryMessage>, u32), HistoryError> {
    let mut messages = Vec::new();
    let mut skipped_records = 0u32;
    let mut line = Vec::new();
    loop {
        line.clear();
        if reader.read_until(b'\n', &mut line)? == 0 {
            break;
        }
        // Only the last line can arrive unterminated, and that means it is still
        // being appended.
        let in_progress = line.last() != Some(&b'\n');
        let record = if in_progress { &line[..] } else { &line[..line.len() - 1] };
        if record.iter().all(u8::is_ascii_whitespace) {
            continue;
        }
        let entry: serde_json::Value = match serde_json::from_slice(record) {
            Ok(v) => v,
            Err(_) => {
                if !in_progress {
                    skipped_records += 1;
                }
                continue;
            }
        };
        let timestamp = entry
            .get("timestamp")
            .and_then(|v| v.as_str())
            .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
            .map(|dt| dt.timestamp_millis())
            .unwrap_or(0);
        if let Some(message) = message_from_entry(&entry, timestamp) {
            messages.push(message);
        }
    }
    Ok((messages, skipped_records))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    const USER_LINE: &str = r#"{"type":"user","message":{"role":"user","content":"deploy the fix"},"timestamp":"2026-09-24T10:00:00Z","cwd":"/work/a"}"#;
    const ASSISTANT_LINE: &str = r#"{"type":"assistant","message":{"role":"assistant","model":"m","content":[{"type":"text","text":"deployed"}]},"timestamp":"2026-09-24T10:00:05Z","cwd":"/work/a"}"#;

    /// The keys of a call come sorted, so the first one of a `Message` call is its `action`: who it went to and what it
    /// said are in the others.
    #[test]
    fn every_argument_of_a_tool_call_is_kept_for_a_search() {
        let long = "x".repeat(300);
        let line = serde_json::json!({
            "type": "assistant", "timestamp": "2026-09-24T10:00:05Z", "cwd": "/work/a",
            "message": { "role": "assistant", "model": "m", "content": [{
                "type": "tool_use", "id": "t1", "name": "mcp__agentmux__Message",
                "input": { "action": "send", "to": "vera", "message": format!("{long} the \"glb\" file\nis at C:\\out"), "files": ["a.png", { "at": "b.png" }], "urgent": true }
            }] }
        });
        let session = parse(&format!("{line}\n"));
        let call = &session.messages[0].tool_uses[0];
        assert_eq!(call.argument_summary, "action: send");
        for part in ["to: vera", "the \"glb\" file\nis at C:\\out", "a.png", "at: b.png", "urgent: true"] {
            assert!(call.arguments.contains(part), "{part}: {}", call.arguments);
        }
        let sent = serde_json::to_value(&session).unwrap();
        assert!(sent.pointer("/messages/0/tool_uses/0/arguments").is_none(), "a session that is shown does not carry them");
    }

    fn parse(content: &str) -> HistorySession {
        let tmp = tempfile::TempDir::new().unwrap();
        let file = tmp.path().join("s.jsonl");
        fs::write(&file, content).unwrap();
        ClaudeHistoryAdapter::with_roots(None, None, None)
            .parse_file(&file.to_string_lossy())
            .unwrap()
            .unwrap()
    }

    /// A record that can't be parsed used to be skipped in silence, so a
    /// search counted the session as fully read and could call a word that
    /// appeared only in that record definitively absent (Codex P1 on #3693).
    #[test]
    fn a_malformed_record_is_counted_not_silently_skipped() {
        let session = parse(&format!("{USER_LINE}\n{{\"type\":\"assistant\",\"mess\n{ASSISTANT_LINE}\n"));
        assert_eq!(session.messages.len(), 2);
        assert_eq!(session.skipped_records, 1);
    }

    /// The CLI appends while the agent runs, so a live session's last line
    /// may be half-written when it's read. That's not corruption — counting
    /// it would make every search that includes the searcher's own session
    /// incomplete.
    #[test]
    fn an_unterminated_last_line_is_an_append_in_progress_not_corruption() {
        let session = parse(&format!("{USER_LINE}\n{{\"type\":\"assistant\",\"message\":{{\"con"));
        assert_eq!(session.messages.len(), 1);
        assert_eq!(session.skipped_records, 0);
    }

    /// The parse must not ask for the whole file at once: a transcript can be
    /// hundreds of MB, and this runs when a conversation is opened or searched.
    /// The reader records the largest buffer it is asked to fill, so a regression
    /// back to one whole-file read shows up as a buffer the size of the input.
    #[test]
    fn a_large_transcript_is_streamed_not_read_whole() {
        use std::io::Read;

        struct LargestRead<'a> {
            inner: std::io::Cursor<Vec<u8>>,
            largest: &'a std::cell::Cell<usize>,
        }
        impl Read for LargestRead<'_> {
            fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
                self.largest.set(self.largest.get().max(buf.len()));
                self.inner.read(buf)
            }
        }

        let mut body = String::new();
        for _ in 0..20_000 {
            body.push_str(USER_LINE);
            body.push('\n');
        }
        body.push_str(ASSISTANT_LINE);
        body.push('\n');
        assert!(body.len() > 2 * 1024 * 1024, "the input must be larger than any read buffer");

        let largest = std::cell::Cell::new(0usize);
        let reader = std::io::BufReader::new(LargestRead { inner: std::io::Cursor::new(body.into_bytes()), largest: &largest });
        let (messages, skipped_records) = super::parse_messages_from(reader).unwrap();

        assert_eq!(messages.len(), 20_001);
        assert_eq!(skipped_records, 0);
        assert!(
            largest.get() <= 64 * 1024,
            "the parse asked for {} bytes at once; it must stream, not read the whole file",
            largest.get()
        );
    }

    /// An account with no Claude home yet, or a root that doesn't exist, is
    /// nothing missed — only an unreadable directory is.
    #[test]
    fn a_missing_directory_is_not_a_discovery_problem() {
        let tmp = tempfile::TempDir::new().unwrap();
        let shared = tmp.path().join("shared");
        fs::create_dir_all(shared.join("identities").join("bundle-without-claude")).unwrap();
        let adapter = ClaudeHistoryAdapter::with_roots(
            Some(tmp.path().join("no-such-user-home")),
            Some(shared),
            Some(tmp.path().join("no-such-agentmux-home")),
        );
        let found = adapter.discover().unwrap();
        assert!(found.problems.is_empty(), "{:?}", found.problems);
    }

    /// A directory that exists but can't be read may hold the session being
    /// searched for, so it's reported rather than skipped (Codex P1 on
    /// #3693).
    #[cfg(unix)]
    #[test]
    fn an_unreadable_project_directory_is_a_discovery_problem() {
        use std::os::unix::fs::PermissionsExt;
        let tmp = tempfile::TempDir::new().unwrap();
        let shared = tmp.path().join("shared");
        let project = shared.join("providers").join("claude").join("projects").join("-work-locked");
        fs::create_dir_all(&project).unwrap();
        fs::set_permissions(&project, fs::Permissions::from_mode(0o000)).unwrap();
        let readable_anyway = fs::read_dir(&project).is_ok(); // root ignores modes
        let found = ClaudeHistoryAdapter::with_roots(None, Some(shared), None).discover().unwrap();
        fs::set_permissions(&project, fs::Permissions::from_mode(0o755)).unwrap();
        if readable_anyway {
            return;
        }
        assert!(found.problems.iter().any(|p| p.contains("-work-locked")), "{:?}", found.problems);
    }

    /// An account's home or a channel created after the adapter is built —
    /// an account added or switched while srv runs — must still be found.
    /// The adapter used to list these directories once, when srv started, so
    /// a session under a later account's home stayed invisible until a restart: on
    /// 2026-09-24 both of an agent's account homes post-dated srv start and
    /// SearchHistory answered "no history" with `truncated: false`.
    #[test]
    fn a_bundle_created_after_the_adapter_is_built_is_discovered() {
        let tmp = tempfile::TempDir::new().unwrap();
        let shared = tmp.path().join("shared");
        let agentmux_home = tmp.path().join("agentmux");
        fs::create_dir_all(&shared).unwrap();
        fs::create_dir_all(agentmux_home.join("channels")).unwrap();
        let adapter = ClaudeHistoryAdapter::with_roots(
            None,
            Some(shared.clone()),
            Some(agentmux_home.clone()),
        );

        let global = shared.join("identities").join("late-bundle").join("claude").join("projects").join("-work");
        let channel = agentmux_home
            .join("channels")
            .join("late-channel")
            .join("identities")
            .join("channel-bundle")
            .join("claude")
            .join("projects")
            .join("-work");
        for dir in [&global, &channel] {
            fs::create_dir_all(dir).unwrap();
        }
        fs::write(global.join("in-global-bundle.jsonl"), "{}\n").unwrap();
        fs::write(channel.join("in-channel-bundle.jsonl"), "{}\n").unwrap();

        let found: Vec<String> = adapter
            .discover_files()
            .unwrap()
            .into_iter()
            .map(|f| f.file_path)
            .collect();
        assert!(found.iter().any(|p| p.ends_with("in-global-bundle.jsonl")), "{found:?}");
        assert!(found.iter().any(|p| p.ends_with("in-channel-bundle.jsonl")), "{found:?}");
    }

    #[test]
    fn push_deduped_dir_skips_a_path_that_is_not_a_real_directory() {
        let tmp = tempfile::TempDir::new().unwrap();
        let mut dirs = Vec::new();
        let mut seen = HashSet::new();
        ClaudeHistoryAdapter::push_deduped_dir(&mut dirs, &mut seen, tmp.path().join("does-not-exist"));
        assert!(dirs.is_empty());
    }

    #[test]
    fn push_deduped_dir_pushes_a_real_directory_once() {
        let tmp = tempfile::TempDir::new().unwrap();
        let dir = tmp.path().join("real");
        std::fs::create_dir_all(&dir).unwrap();
        let mut dirs = Vec::new();
        let mut seen = HashSet::new();
        ClaudeHistoryAdapter::push_deduped_dir(&mut dirs, &mut seen, dir.clone());
        ClaudeHistoryAdapter::push_deduped_dir(&mut dirs, &mut seen, dir);
        assert_eq!(dirs.len(), 1, "calling twice with the identical path must not duplicate it");
    }

    // The actual motivating case: after Step 3
    // (SPEC_AGENT_IDENTITY_HISTORY_PERSISTENCE_PROTOCOL_2026_08_16.md §4.1),
    // an isolated account home's projects/ is a junction pointing at the exact
    // global path this adapter also scans directly — without dedup by
    // canonical path, every session under it would appear twice.
    #[cfg(windows)]
    #[test]
    fn push_deduped_dir_treats_a_junction_and_its_target_as_the_same_entry() {
        let tmp = tempfile::TempDir::new().unwrap();
        let target = tmp.path().join("global").join("projects");
        let link = tmp.path().join("isolated").join("projects");
        agentmux_common::ensure_history_link(&link, &target).unwrap();

        let mut dirs = Vec::new();
        let mut seen = HashSet::new();
        ClaudeHistoryAdapter::push_deduped_dir(&mut dirs, &mut seen, target.clone());
        ClaudeHistoryAdapter::push_deduped_dir(&mut dirs, &mut seen, link);
        assert_eq!(
            dirs.len(),
            1,
            "the junction and its target must be recognized as the same physical location, not scanned twice"
        );
    }

    #[test]
    fn scan_isolated_identities_finds_a_channel_scoped_projects_dir_at_depth_one() {
        let tmp = tempfile::TempDir::new().unwrap();
        let projects = tmp
            .path()
            .join("local-main-abc123")
            .join("identities")
            .join("bundle-1")
            .join("claude")
            .join("projects");
        std::fs::create_dir_all(&projects).unwrap();

        let mut dirs = Vec::new();
        let mut seen = HashSet::new();
        ClaudeHistoryAdapter::scan_isolated_identities_under(tmp.path(), &mut dirs, &mut seen, 2, &mut Vec::new());
        assert_eq!(dirs, vec![projects]);
    }

    #[test]
    fn scan_isolated_identities_finds_a_dev_clone_scoped_projects_dir_at_depth_two() {
        let tmp = tempfile::TempDir::new().unwrap();
        let projects = tmp
            .path()
            .join("main")
            .join("a1b2c3d4")
            .join("identities")
            .join("bundle-2")
            .join("claude")
            .join("projects");
        std::fs::create_dir_all(&projects).unwrap();

        let mut dirs = Vec::new();
        let mut seen = HashSet::new();
        ClaudeHistoryAdapter::scan_isolated_identities_under(tmp.path(), &mut dirs, &mut seen, 2, &mut Vec::new());
        assert_eq!(dirs, vec![projects]);
    }

    #[test]
    fn scan_isolated_identities_does_not_descend_past_max_depth() {
        let tmp = tempfile::TempDir::new().unwrap();
        // Three levels deep -- depth 2 must not find this.
        let projects = tmp
            .path()
            .join("main")
            .join("a1b2c3d4")
            .join("extra-nesting")
            .join("identities")
            .join("bundle-3")
            .join("claude")
            .join("projects");
        std::fs::create_dir_all(&projects).unwrap();

        let mut dirs = Vec::new();
        let mut seen = HashSet::new();
        ClaudeHistoryAdapter::scan_isolated_identities_under(tmp.path(), &mut dirs, &mut seen, 2, &mut Vec::new());
        assert!(dirs.is_empty(), "must not walk past the bounded depth");
    }

    #[test]
    fn scan_isolated_identities_ignores_directories_with_no_identities_subdir() {
        let tmp = tempfile::TempDir::new().unwrap();
        std::fs::create_dir_all(tmp.path().join("some-channel").join("data")).unwrap();

        let mut dirs = Vec::new();
        let mut seen = HashSet::new();
        ClaudeHistoryAdapter::scan_isolated_identities_under(tmp.path(), &mut dirs, &mut seen, 2, &mut Vec::new());
        assert!(dirs.is_empty());
    }
}
