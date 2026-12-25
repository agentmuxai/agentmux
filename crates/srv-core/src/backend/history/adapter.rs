// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! History adapter trait and shared types.

use serde::{Deserialize, Serialize};

/// Error type for history operations.
#[derive(Debug)]
pub enum HistoryError {
    Io(std::io::Error),
    Json(serde_json::Error),
    Other(String),
}

impl std::fmt::Display for HistoryError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            HistoryError::Io(e) => write!(f, "IO error: {}", e),
            HistoryError::Json(e) => write!(f, "JSON error: {}", e),
            HistoryError::Other(s) => write!(f, "{}", s),
        }
    }
}

impl From<std::io::Error> for HistoryError {
    fn from(e: std::io::Error) -> Self {
        HistoryError::Io(e)
    }
}

impl From<serde_json::Error> for HistoryError {
    fn from(e: serde_json::Error) -> Self {
        HistoryError::Json(e)
    }
}

/// A discovered file on disk (path + modification time).
pub struct DiscoveredFile {
    pub file_path: String,
    pub mtime_ms: i64,
}

/// Lightweight metadata for the session list — extracted without full parsing.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SessionMeta {
    pub session_id: String,
    pub file_path: String,
    pub provider: String,
    pub model: String,
    pub slug: String,
    pub working_directory: String,
    pub created_at: i64,
    pub modified_at: i64,
    pub message_count: u32,
    pub first_user_message: String,
    pub file_size_bytes: u64,
    pub git_branch: String,
    pub total_tokens: u64,
    pub subagent_count: u32,
    /// The account id (`db_accounts.id` / the `<account_id>` path
    /// segment under `identities/`) this session was discovered under, if
    /// any. Empty for sessions found not under an account's home (personal
    /// `~/.claude`, the default `<shared>/providers/claude/projects`, or
    /// legacy `~/.config/claude-*`) — those aren't attributable to a
    /// specific identity. Lets `SessionIndex` answer "this agent's
    /// sessions" in O(sessions for this identity) instead of a full scan;
    /// see `docs/specs/SPEC_AGENT_IDENTITY_HISTORY_PERSISTENCE_PROTOCOL_2026_08_16.md`
    /// §4.4. An agent's own id is resolved from this via
    /// `db_agent_identity_links` (`Store::agent_identity_list_for_agent`),
    /// not stored here directly — the same account can in principle be
    /// shared, and this field reflects the filesystem fact (which account),
    /// not a specific agent's claim on it.
    #[serde(default)]
    pub identity_id: String,
    /// A conversation record with no timestamp comes before the first dated
    /// one, so `created_at` (the first timestamp) isn't when the session
    /// started — a time-window search can't rule the session out by it.
    #[serde(default)]
    pub starts_undated: bool,
}

/// What a discovery walk found, and what it should have looked at but
/// couldn't (an unreadable directory, a file whose metadata failed). A
/// search over a snapshot with problems can't claim to be complete: the
/// session it's looking for may be exactly what was missed.
#[derive(Default)]
pub struct Discovery {
    pub files: Vec<DiscoveredFile>,
    pub problems: Vec<String>,
}

/// Full parsed session — produced on demand when user opens a conversation.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HistorySession {
    pub meta: SessionMeta,
    pub messages: Vec<HistoryMessage>,
    /// Records in the transcript that could not be read, so `messages` may be
    /// missing some. A search over this session is then not a complete one.
    #[serde(default)]
    pub skipped_records: u32,
}

/// A single message in a conversation.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HistoryMessage {
    pub role: String,
    pub content: String,
    pub timestamp: i64,
    pub tool_uses: Vec<ToolUseSummary>,
    /// Where srv recorded the message came from, for a user message whose record carried an origin
    /// that verified (`transcript::origin_sig`). `None` for everything else: a provider's own
    /// session file never gives one, and neither does a record nobody signed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin: Option<crate::backend::blockcontroller::health::TriggerKind>,
}

/// Summary of a tool call within an assistant message.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolUseSummary {
    pub name: String,
    /// The first argument, cut: what a list of messages shows.
    pub argument_summary: String,
    /// Every argument, whole, as text: what a search reads. It can hold a file's content, so it is not sent with a session.
    #[serde(skip)]
    pub arguments: String,
}

/// One implementation per CLI provider.
pub trait HistoryAdapter: Send + Sync {
    /// Provider identifier (e.g., "claude", "codex", "gemini", "kimi", "openclaw", "pi").
    fn provider(&self) -> &str;

    /// Discover all session file paths on disk.
    /// Returns (file_path, mtime_ms) pairs, sorted by mtime descending.
    fn discover_files(&self) -> Result<Vec<DiscoveredFile>, HistoryError>;

    /// [`Self::discover_files`], plus what the walk couldn't read. An adapter
    /// whose discovery can't fail part-way keeps this default.
    fn discover(&self) -> Result<Discovery, HistoryError> {
        Ok(Discovery { files: self.discover_files()?, problems: Vec::new() })
    }

    /// Extract lightweight metadata without full parsing.
    fn extract_meta(&self, file_path: &str) -> Result<Option<SessionMeta>, HistoryError>;

    /// Parse a single session file into a full HistorySession.
    fn parse_file(&self, file_path: &str) -> Result<Option<HistorySession>, HistoryError>;
}
