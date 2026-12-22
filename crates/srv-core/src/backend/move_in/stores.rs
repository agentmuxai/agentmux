// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The history stores Move in knows, per operating system, and what each can give (§6 of the spec).
//!
//! This is an allow-list. Discovery opens these paths and the folders the person adds, nothing else: no
//! walk of the home folder, no log or cache folder, no secrets store. A tool may keep its store in two
//! places on one system (an XDG or Electron alternative); both are listed, and the inventory says which
//! one answered.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// The operating system a path table applies to. Settable, so every system's table is testable from any
/// host: the discovery logic must not depend on the one it runs on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Os {
    Windows,
    Macos,
    Linux,
}

impl Os {
    /// The system `name` (as `std::env::consts::OS` writes it), or `None` for a name this build does not
    /// know.
    pub fn of(name: &str) -> Option<Os> {
        match name {
            "windows" => Some(Os::Windows),
            "macos" => Some(Os::Macos),
            "linux" => Some(Os::Linux),
            _ => None,
        }
    }

    /// The system this process runs on.
    pub fn current() -> Os {
        Os::of(std::env::consts::OS).unwrap_or(Os::Linux)
    }

    pub fn name(self) -> &'static str {
        match self {
            Os::Windows => "windows",
            Os::Macos => "macos",
            Os::Linux => "linux",
        }
    }
}

/// What a tool's store can give (§6.3). The inventory's per-tool line says which applies and why, and a
/// partial store is never counted as if it were full.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Capability {
    /// Every session and its text can be read.
    Full,
    /// Readable, but the format changes between releases: the parser records the version and refuses an
    /// unknown shape with a report instead of guessing.
    Pinned,
    /// Best-effort: part of the record is recovered, or only a text transcript the tool wrote itself.
    Partial,
    /// A binary format with no readable transcript: counted, listed, not imported.
    Binary,
}

impl Capability {
    pub fn name(self) -> &'static str {
        match self {
            Capability::Full => "full",
            Capability::Pinned => "pinned",
            Capability::Partial => "partial",
            Capability::Binary => "binary",
        }
    }

    /// Whether a session can be imported at all. A binary store cannot: its bytes are not text, so the
    /// secret scan cannot read them (§7.5).
    pub fn importable(self) -> bool {
        matches!(self, Capability::Full | Capability::Pinned | Capability::Partial)
    }
}

/// A tool Move in knows how to look for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Tool {
    ClaudeCode,
    Codex,
    Gemini,
    Copilot,
    OpenCode,
    Cursor,
    Windsurf,
    Aider,
    Antigravity,
    Exports,
}

impl Tool {
    /// Every tool, in the order the inventory panel lists them.
    pub const ALL: [Tool; 10] = [
        Tool::ClaudeCode,
        Tool::Codex,
        Tool::Gemini,
        Tool::Copilot,
        Tool::OpenCode,
        Tool::Cursor,
        Tool::Windsurf,
        Tool::Aider,
        Tool::Antigravity,
        Tool::Exports,
    ];

    /// The stable id used in the plan, the store and the UI (`claude_code`, ...). Never renamed: an
    /// existing plan keys its rows by it.
    pub fn id(self) -> &'static str {
        match self {
            Tool::ClaudeCode => "claude_code",
            Tool::Codex => "codex",
            Tool::Gemini => "gemini",
            Tool::Copilot => "copilot",
            Tool::OpenCode => "opencode",
            Tool::Cursor => "cursor",
            Tool::Windsurf => "windsurf",
            Tool::Aider => "aider",
            Tool::Antigravity => "antigravity",
            Tool::Exports => "exports",
        }
    }

    /// The tool's name as a person reads it.
    pub fn label(self) -> &'static str {
        match self {
            Tool::ClaudeCode => "Claude Code",
            Tool::Codex => "Codex CLI",
            Tool::Gemini => "Gemini CLI",
            Tool::Copilot => "GitHub Copilot CLI",
            Tool::OpenCode => "OpenCode",
            Tool::Cursor => "Cursor",
            Tool::Windsurf => "Windsurf",
            Tool::Aider => "Aider",
            Tool::Antigravity => "Antigravity",
            Tool::Exports => "ChatGPT / Claude export",
        }
    }

    /// What this tool's store can give (§6.3).
    pub fn capability(self) -> Capability {
        match self {
            Tool::ClaudeCode | Tool::Codex | Tool::Gemini | Tool::Aider | Tool::Exports => Capability::Full,
            Tool::Cursor | Tool::Copilot => Capability::Pinned,
            Tool::Antigravity => Capability::Partial,
            Tool::OpenCode => Capability::Pinned,
            Tool::Windsurf => Capability::Binary,
        }
    }

    /// Why the capability is what it is, for the panel's per-tool line.
    pub fn limit_note(self) -> &'static str {
        match self {
            Tool::ClaudeCode | Tool::Codex | Tool::Gemini | Tool::Aider | Tool::Exports => "",
            Tool::Cursor => "the composer and search formats change between releases",
            Tool::Copilot => "read from events.jsonl; the session event format is versioned",
            Tool::OpenCode => "the database schema is read as this build knows it",
            Tool::Antigravity => "read from the transcript the app writes, not its protobuf state",
            Tool::Windsurf => "protobuf with no public schema: counted and listed, not imported",
        }
    }

    /// The tool whose sessions ran in a repository folder, or `None` for one that is only per tool
    /// (Aider keeps its transcript in the repository itself).
    pub fn repo_level(self) -> bool {
        matches!(self, Tool::Aider | Tool::Exports)
    }

    /// The tool a stored id names (`claude_code`, ...), or `None` for one this build does not know.
    pub fn of_id(id: &str) -> Option<Tool> {
        Tool::ALL.into_iter().find(|tool| tool.id() == id)
    }
}

/// The folders a person's stores hang from, resolved once and passed to the table.
#[derive(Debug, Clone)]
pub struct Home {
    pub os: Os,
    /// `$HOME` / `%USERPROFILE%`.
    pub home: PathBuf,
    /// The per-user application data folder: `%APPDATA%` on Windows, `~/Library/Application Support` on
    /// macOS, `$XDG_CONFIG_HOME` or `~/.config` on Linux.
    pub appdata: PathBuf,
}

impl Home {
    /// The folders of the system `name`, from `home`, or `None` for an unknown system.
    pub fn of(os: &str, home: &Path) -> Option<Home> {
        Some(Home::for_os(Os::of(os)?, home))
    }

    /// The folders of `os` under `home`, following that system's own conventions whatever this process
    /// runs on. Used by the discovery tests for all three systems.
    pub fn for_os(os: Os, home: &Path) -> Home {
        let appdata = match os {
            Os::Windows => home.join("AppData").join("Roaming"),
            Os::Macos => home.join("Library").join("Application Support"),
            Os::Linux => home.join(".config"),
        };
        Home { os, home: home.to_path_buf(), appdata }
    }

    /// The folders of this process's system, from the environment (a variable that is unset falls back to
    /// `home`'s convention).
    pub fn current() -> Home {
        let os = Os::current();
        let home = std::env::var_os("USERPROFILE")
            .or_else(|| std::env::var_os("HOME"))
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("."));
        let mut h = Home::for_os(os, &home);
        if os == Os::Linux {
            if let Some(config) = std::env::var_os("XDG_CONFIG_HOME").filter(|v| !v.is_empty()) {
                h.appdata = PathBuf::from(config);
            }
        }
        if os == Os::Windows {
            if let Some(appdata) = std::env::var_os("APPDATA").filter(|v| !v.is_empty()) {
                h.appdata = PathBuf::from(appdata);
            }
        }
        h
    }
}

/// A store the discovery found (or looked for): the tool, the paths its history may be at, and whether
/// anything is there. `paths` holds the paths that exist; when none does, the table's first path, so the
/// panel can show where it looked.
#[derive(Debug, Clone)]
pub struct Store {
    pub tool: Tool,
    pub paths: Vec<PathBuf>,
    /// At least one of `paths` exists.
    pub found: bool,
}

/// The paths `tool` may keep its history at on this system, in the order the table prefers them.
pub fn paths_of(tool: Tool, home: &Home) -> Vec<PathBuf> {
    let h = &home.home;
    let a = &home.appdata;
    match (tool, home.os) {
        (Tool::ClaudeCode, _) => vec![h.join(".claude").join("projects")],
        (Tool::Codex, _) => vec![h.join(".codex").join("sessions"), h.join(".codex").join("archived_sessions")],
        (Tool::Gemini, _) => vec![h.join(".gemini").join("tmp")],
        (Tool::Copilot, _) => vec![h.join(".copilot").join("session-state")],
        (Tool::OpenCode, _) => vec![h.join(".local").join("share").join("opencode")],
        (Tool::Cursor, Os::Windows) => vec![a.join("Cursor").join("User").join("globalStorage")],
        (Tool::Cursor, Os::Macos) => vec![a.join("Cursor").join("User").join("globalStorage")],
        (Tool::Cursor, Os::Linux) => vec![a.join("Cursor").join("User").join("globalStorage")],
        (Tool::Windsurf, Os::Windows) => vec![
            h.join(".codeium").join("windsurf").join("cascade"),
            a.join("Codeium").join("Windsurf"),
        ],
        (Tool::Windsurf, Os::Macos) => vec![
            h.join(".codeium").join("windsurf").join("cascade"),
            a.join("Codeium").join("Windsurf"),
        ],
        (Tool::Windsurf, Os::Linux) => vec![h.join(".codeium").join("windsurf").join("cascade"), a.join("Codeium").join("Windsurf")],
        (Tool::Aider, _) => Vec::new(),
        (Tool::Antigravity, _) => vec![
            h.join(".gemini").join("antigravity"),
            h.join(".gemini").join("antigravity-cli"),
            a.join("Antigravity"),
        ],
        (Tool::Exports, _) => Vec::new(),
    }
}

/// Every store the table knows, resolved under `home` and checked for existence. A tool with no fixed
/// path (Aider, exports) is returned with no paths: the person adds the repositories and folders it may
/// read.
pub fn discover(home: &Home) -> Vec<Store> {
    Tool::ALL
        .into_iter()
        .map(|tool| {
            let candidates = paths_of(tool, home);
            let existing: Vec<PathBuf> = candidates.iter().filter(|p| p.exists()).cloned().collect();
            match (existing.is_empty(), candidates.is_empty()) {
                (true, false) => Store { tool, paths: vec![candidates[0].clone()], found: false },
                _ => {
                    let found = !existing.is_empty();
                    Store { tool, paths: existing, found }
                }
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The three systems' tables, from one home: the paths a person would see, whatever host this runs on.
    fn shown(p: &Path) -> String {
        p.to_string_lossy().replace('\\', "/")
    }

    #[test]
    fn every_system_gets_its_own_paths_for_the_same_home() {
        let home = Path::new("/u/me");
        let win = Home::for_os(Os::Windows, home);
        let mac = Home::for_os(Os::Macos, home);
        let lin = Home::for_os(Os::Linux, home);

        assert_eq!(shown(&paths_of(Tool::ClaudeCode, &win)[0]), "/u/me/.claude/projects");
        assert_eq!(shown(&paths_of(Tool::Codex, &win)[0]), "/u/me/.codex/sessions");
        assert_eq!(shown(&paths_of(Tool::Gemini, &lin)[0]), "/u/me/.gemini/tmp");
        assert_eq!(shown(&paths_of(Tool::Copilot, &mac)[0]), "/u/me/.copilot/session-state");
        assert_eq!(shown(&paths_of(Tool::OpenCode, &lin)[0]), "/u/me/.local/share/opencode");

        assert_eq!(shown(&paths_of(Tool::Cursor, &win)[0]), "/u/me/AppData/Roaming/Cursor/User/globalStorage");
        assert_eq!(
            shown(&paths_of(Tool::Cursor, &mac)[0]),
            "/u/me/Library/Application Support/Cursor/User/globalStorage"
        );
        assert_eq!(shown(&paths_of(Tool::Cursor, &lin)[0]), "/u/me/.config/Cursor/User/globalStorage");

        // Two places on one system: the tool's own folder, then the Electron one.
        assert_eq!(paths_of(Tool::Windsurf, &win).len(), 2);
        assert_eq!(shown(&paths_of(Tool::Windsurf, &lin)[1]), "/u/me/.config/Codeium/Windsurf");
        assert_eq!(paths_of(Tool::Antigravity, &lin).len(), 3);
        // A repository store and an export have no fixed path.
        assert!(paths_of(Tool::Aider, &win).is_empty());
        assert!(paths_of(Tool::Exports, &lin).is_empty());
    }

    #[test]
    fn a_tool_with_nothing_there_still_names_where_it_looked() {
        let dir = tempfile::tempdir().unwrap();
        let stores = discover(&Home::for_os(Os::Linux, dir.path()));
        let claude = stores.iter().find(|s| s.tool == Tool::ClaudeCode).unwrap();
        assert!(!claude.found);
        assert_eq!(claude.paths.len(), 1, "the panel shows the path it looked at");
        assert_eq!(stores.len(), Tool::ALL.len());
        let aider = stores.iter().find(|s| s.tool == Tool::Aider).unwrap();
        assert!(aider.paths.is_empty() && !aider.found, "no fixed path: the person adds the repositories");
    }

    #[test]
    fn a_store_that_exists_is_found_at_the_path_that_answers() {
        let dir = tempfile::tempdir().unwrap();
        let home = Home::for_os(Os::Windows, dir.path());
        // The second Windsurf location answers; the first does not exist.
        std::fs::create_dir_all(home.appdata.join("Codeium").join("Windsurf")).unwrap();
        let stores = discover(&home);
        let windsurf = stores.iter().find(|s| s.tool == Tool::Windsurf).unwrap();
        assert!(windsurf.found);
        assert_eq!(windsurf.paths.len(), 1);
        assert!(shown(&windsurf.paths[0]).ends_with("AppData/Roaming/Codeium/Windsurf"));
    }

    #[test]
    fn capabilities_and_ids_are_the_ones_the_plan_and_the_panel_use() {
        assert_eq!(Tool::ClaudeCode.id(), "claude_code");
        assert_eq!(Tool::Cursor.capability(), Capability::Pinned);
        assert_eq!(Tool::Copilot.capability(), Capability::Pinned, "the event format is pinned to version 1");
        assert_eq!(Tool::Windsurf.capability(), Capability::Binary);
        assert!(!Tool::Windsurf.capability().importable(), "binary bytes are never stored unread");
        assert!(Capability::Partial.importable());
        assert_eq!(Tool::ALL.len(), 10);
    }
}
