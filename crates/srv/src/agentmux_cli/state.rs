// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Where `agentmux` finds the server it manages, whatever version it runs: one small file in the
//! channel's folder, `server.json`, written by `agentmux run` just before it becomes the server
//! (the server keeps the same process id). It is a hint, never an authority: a file left by a server
//! that crashed names a process that is gone, or one that is not the server any more, and every use
//! checks the process (`process::is_server`) and asks the server's `/health` before it trusts it.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

pub const STATE_FILE: &str = "server.json";
pub const LOG_FILE: &str = "server.log";
/// A log larger than this is moved to `server.log.1` when the server starts.
const LOG_ROTATE_BYTES: u64 = 8 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServerState {
    pub pid: u32,
    pub version: String,
    pub channel: String,
    pub web_port: u16,
    pub ws_port: u16,
    /// Seconds since the Unix epoch.
    pub started_unix: u64,
    /// The key file `agentmux-srv open` proves the key from.
    pub key_file: PathBuf,
    pub data_dir: PathBuf,
    /// The server binary, so `open` and `logout` run the one that belongs to this install.
    pub srv: PathBuf,
    /// What the server runs with, which a `restart` keeps as it keeps the port.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub secret_store: Option<crate::settings::SecretStore>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub public_origin: Option<String>,
    /// Where the server cannot take the place of `agentmux run` (Windows has no `exec`), the process that runs it and
    /// ends with it; `pid` is always the server's. `start` finds its own server by either.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub supervisor: Option<u32>,
}

impl ServerState {
    /// The one address the person opens.
    pub fn url(&self) -> String {
        format!("http://127.0.0.1:{}/", self.web_port)
    }
}

pub fn state_path(channel_dir: &Path) -> PathBuf {
    channel_dir.join(STATE_FILE)
}

/// The server's record the client follows after an upgrade, when the client's target came from that record. The server writes a new key
/// at every start, in its own version's folder, so the client re-reads the record to find the new one. A target that came from
/// elsewhere (a Windows service's) is not the record's: a stale record left by another server must not replace it.
pub fn client_state_file(target_is_the_live_record: bool, channel_dir: &Path) -> Option<PathBuf> {
    target_is_the_live_record.then(|| state_path(channel_dir))
}

pub fn log_path(channel_dir: &Path) -> PathBuf {
    channel_dir.join(LOG_FILE)
}

/// The state file, when there is one and it reads.
pub fn read(channel_dir: &Path) -> Option<ServerState> {
    let text = std::fs::read_to_string(state_path(channel_dir)).ok()?;
    serde_json::from_str(&text).ok()
}

/// Write the state file owner-only, by a temporary file and a rename, so a reader never sees half of it.
pub fn write(channel_dir: &Path, state: &ServerState) -> std::io::Result<()> {
    let path = state_path(channel_dir);
    let tmp = path.with_extension("json.tmp");
    let _ = std::fs::remove_file(&tmp);
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    use std::io::Write;
    let mut file = opts.open(&tmp)?;
    file.write_all(serde_json::to_string_pretty(state).map_err(std::io::Error::other)?.as_bytes())?;
    drop(file);
    std::fs::rename(&tmp, &path)
}

pub fn remove(channel_dir: &Path) {
    let _ = std::fs::remove_file(state_path(channel_dir));
}

/// Written when the server was not started because another AgentMux of a different version holds the shared folder
/// (`blocked.json`). It lets `start`, `setup`, `status` and `doctor` say so, where the server's own log is the only other place.
pub const BLOCKED_FILE: &str = "blocked.json";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Blocked {
    /// Who holds the folder, for example `AgentMux 0.60.27 (stable)`.
    pub owner: String,
    /// Why this version's data cannot be used as it is.
    pub reason: String,
    /// The version that was refused.
    pub version: String,
    pub since_unix: u64,
    /// The refusal is that the AgentMux desktop app (`owner`) runs on this computer: one AgentMux per machine. Notes written before
    /// this field existed are about the shared folder.
    #[serde(default)]
    pub desktop: bool,
}

impl Blocked {
    /// One sentence: what happened, and what to do about it.
    pub fn sentence(&self) -> String {
        if self.desktop {
            return format!(
                "AgentMux Headless did not start: the AgentMux desktop app ({}) is running on this computer, and there is one AgentMux per computer. Quit the desktop app, then run `agentmux start`.",
                self.owner
            );
        }
        format!(
            "AgentMux Headless did not start: {} is using the shared folder (your agents, accounts and history), and this version's data needs preparing first. Close {} and run `agentmux start`, or update one of the two so both are the same version.",
            self.owner, self.owner
        )
    }
}

pub fn blocked_path(channel_dir: &Path) -> PathBuf {
    channel_dir.join(BLOCKED_FILE)
}

pub fn read_blocked(channel_dir: &Path) -> Option<Blocked> {
    serde_json::from_str(&std::fs::read_to_string(blocked_path(channel_dir)).ok()?).ok()
}

pub fn write_blocked(channel_dir: &Path, blocked: &Blocked) -> std::io::Result<()> {
    let path = blocked_path(channel_dir);
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, serde_json::to_string_pretty(blocked).map_err(std::io::Error::other)?)?;
    std::fs::rename(&tmp, &path)
}

pub fn clear_blocked(channel_dir: &Path) {
    let _ = std::fs::remove_file(blocked_path(channel_dir));
}

/// The server's log, opened for appending (owner-only), after moving a big one aside.
pub fn open_log(channel_dir: &Path) -> std::io::Result<std::fs::File> {
    let path = log_path(channel_dir);
    if std::fs::metadata(&path).is_ok_and(|m| m.len() > LOG_ROTATE_BYTES) {
        let _ = std::fs::rename(&path, path.with_extension("log.1"));
    }
    let mut opts = std::fs::OpenOptions::new();
    opts.create(true).append(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    opts.open(path)
}

/// The last `n` lines of `text`.
pub fn last_lines(text: &str, n: usize) -> Vec<&str> {
    let lines: Vec<&str> = text.lines().collect();
    lines[lines.len().saturating_sub(n)..].to_vec()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> ServerState {
        ServerState {
            pid: 4242,
            version: "0.60.26".into(),
            channel: "headless".into(),
            web_port: 7380,
            ws_port: 7381,
            started_unix: 1_794_600_000,
            key_file: "/h/data/srv-auth-key".into(),
            data_dir: "/h/data".into(),
            srv: "/i/bin/agentmux-srv".into(),
            secret_store: None,
            public_origin: None,
            supervisor: None,
        }
    }

    #[test]
    fn a_client_follows_the_servers_record_only_when_its_target_came_from_it() {
        let dir = Path::new("/c/channels/headless");
        assert_eq!(client_state_file(true, dir), Some(state_path(dir)));
        assert_eq!(client_state_file(false, dir), None, "a service's target is not replaced by a stale record");
    }

    #[test]
    fn the_state_round_trips_and_names_the_one_address() {
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), &sample()).unwrap();
        let back = read(dir.path()).unwrap();
        assert_eq!(back, sample());
        assert_eq!(back.url(), "http://127.0.0.1:7380/");
        assert!(!dir.path().join("server.json.tmp").exists(), "no temporary file is left");
    }

    #[test]
    fn a_missing_or_broken_file_is_no_state() {
        let dir = tempfile::tempdir().unwrap();
        assert!(read(dir.path()).is_none());
        std::fs::write(state_path(dir.path()), "{ not json").unwrap();
        assert!(read(dir.path()).is_none());
    }

    #[test]
    fn writing_again_replaces_the_state() {
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), &sample()).unwrap();
        let mut next = sample();
        next.pid = 7;
        write(dir.path(), &next).unwrap();
        assert_eq!(read(dir.path()).unwrap().pid, 7);
        remove(dir.path());
        assert!(read(dir.path()).is_none());
    }

    #[cfg(unix)]
    #[test]
    fn the_state_and_the_log_are_owner_only() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), &sample()).unwrap();
        open_log(dir.path()).unwrap();
        for name in [STATE_FILE, LOG_FILE] {
            let mode = std::fs::metadata(dir.path().join(name)).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600, "{name}");
        }
    }

    #[test]
    fn a_big_log_is_moved_aside_when_the_server_starts() {
        let dir = tempfile::tempdir().unwrap();
        let path = log_path(dir.path());
        std::fs::write(&path, vec![b'x'; (LOG_ROTATE_BYTES + 1) as usize]).unwrap();
        open_log(dir.path()).unwrap();
        assert_eq!(std::fs::metadata(&path).unwrap().len(), 0);
        assert!(dir.path().join("server.log.1").exists());
    }

    #[test]
    fn a_refusal_is_remembered_said_in_one_sentence_and_cleared() {
        let dir = tempfile::tempdir().unwrap();
        assert!(read_blocked(dir.path()).is_none());
        let b = Blocked { owner: "AgentMux 0.60.27 (stable)".into(), reason: "29 migration(s) pending".into(), version: "0.60.28".into(), since_unix: 1_794_600_000, desktop: false };
        write_blocked(dir.path(), &b).unwrap();
        assert_eq!(read_blocked(dir.path()).unwrap(), b);
        let said = b.sentence();
        assert!(said.contains("AgentMux 0.60.27 (stable)") && said.contains("Close") && said.contains("agentmux start") && said.contains("update"), "{said}");
        assert!(!said.contains('\n'), "one line");
        clear_blocked(dir.path());
        assert!(read_blocked(dir.path()).is_none());
    }

    #[test]
    fn a_desktop_that_runs_is_said_in_one_sentence_and_an_old_note_still_reads() {
        let b = Blocked { owner: "AgentMux 0.60.65 (stable)".into(), reason: String::new(), version: "0.60.65".into(), since_unix: 1, desktop: true };
        let said = b.sentence();
        assert!(said.contains("AgentMux 0.60.65 (stable)") && said.contains("desktop app") && said.contains("Quit") && said.contains("agentmux start"), "{said}");
        assert!(!said.contains('\n'), "one line");
        let old: Blocked = serde_json::from_str(r#"{"owner":"AgentMux 0.60.27 (stable)","reason":"x","version":"0.60.28","since_unix":1}"#).unwrap();
        assert!(!old.desktop, "a note written before the field is about the shared folder");
    }

    #[test]
    fn the_last_lines_are_the_last() {
        assert_eq!(last_lines("a\nb\nc\nd\n", 2), vec!["c", "d"]);
        assert_eq!(last_lines("a\nb\n", 10), vec!["a", "b"]);
        assert!(last_lines("", 3).is_empty());
    }
}
