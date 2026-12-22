// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The handover between two AgentMux on one computer (task #49563): the desktop app quits and AgentMux Headless starts.
//!
//! Restart resume reads what `this` channel left running (its own folder), and brings back the blocks `this` channel
//! has. A Headless that was never run before has none of the desktop's blocks (the pane layouts, the parked blocks and
//! each block's `desired` state all live in a channel's own database), so an agent the desktop had running came back
//! stopped, and an agent's `auto_start` was read by nothing. Agent definitions, sessions and transcripts are shared
//! between channels; what was missing is only the fact *which agents were running when the other app quit*.
//!
//! So every channel, at exit, writes the agents it had running into one small file in the shared folder, under its
//! own name, with the time. A start of a server with no window (Headless, Web) takes the entries of desktop servers
//! that were written after this channel last exited, and starts those agents with no pane, the way a restart would.
//! Taking an entry marks this channel's own entry, so the next restart does not take it again, and a person's stop
//! in between is not undone. One live copy per agent stays the job of the start itself (the agent's lease: an agent a
//! desktop still runs is refused there and logged).

use std::collections::BTreeMap;
use std::path::Path;

use serde::{Deserialize, Serialize};

/// The file, in the shared folder.
pub(super) const FILE: &str = "agents-running-at-exit.json";

/// A handover older than this is not taken: a desktop that quit a week ago is not what the person means by "the switch".
const MAX_AGE_MS: u64 = 7 * 24 * 60 * 60 * 1000;

/// The server kind a desktop app runs as, in an entry.
pub(super) const DESKTOP: &str = "desktop";

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Entry {
    /// When this channel last exited (or last took a handover), epoch ms.
    pub at_ms: u64,
    /// The server kind that wrote it (`desktop`, `headless`, `web`).
    pub kind: String,
    /// The agents (definition ids) that were running then.
    pub uids: Vec<String>,
}

type Book = BTreeMap<String, Entry>;

fn read(dir: &Path) -> Book {
    std::fs::read(dir.join(FILE)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

fn write(dir: &Path, book: &Book) {
    let path = dir.join(FILE);
    let tmp = path.with_extension("json.tmp");
    let written = serde_json::to_vec(book)
        .map_err(|e| e.to_string())
        .and_then(|bytes| std::fs::create_dir_all(dir).and_then(|()| std::fs::write(&tmp, bytes)).map_err(|e| e.to_string()))
        .and_then(|()| std::fs::rename(&tmp, &path).map_err(|e| e.to_string()));
    if let Err(e) = written {
        tracing::warn!(path = %path.display(), error = %e, "restart resume: could not save the agents running at exit for the other channels");
    }
}

/// At exit: this channel's entry is the agents it had running, now. Other channels' entries are kept.
pub(super) fn record_exit(dir: &Path, channel: &str, kind: &str, now_ms: u64, uids: &[String]) {
    let mut book = read(dir);
    let mut uids = uids.to_vec();
    uids.sort();
    uids.dedup();
    book.insert(channel.to_string(), Entry { at_ms: now_ms, kind: kind.to_string(), uids });
    write(dir, &book);
}

/// At start of a server with no window: the agents the desktop servers of other channels left running since this
/// channel last exited, each once. This channel's own entry is then marked as taken (no agents, now), so a restart does
/// not take the same list again and a crash before the next exit does not either.
pub(super) fn take(dir: &Path, channel: &str, kind: &str, now_ms: u64) -> Vec<String> {
    let mut book = read(dir);
    let since = book.get(channel).map_or(0, |own| own.at_ms);
    let mut taken: Vec<String> = book
        .iter()
        .filter(|(other, entry)| other.as_str() != channel && entry.kind == DESKTOP && entry.at_ms > since && now_ms.saturating_sub(entry.at_ms) <= MAX_AGE_MS)
        .flat_map(|(_, entry)| entry.uids.iter().cloned())
        .collect();
    taken.sort();
    taken.dedup();
    if taken.is_empty() && book.contains_key(channel) {
        return taken;
    }
    // Marked when something was taken, and at this channel's first start: later desktop exits are the ones that count.
    book.insert(channel.to_string(), Entry { at_ms: now_ms, kind: kind.to_string(), uids: Vec::new() });
    write(dir, &book);
    taken
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn a_headless_takes_what_the_desktop_left_running_and_not_twice() {
        let dir = tempfile::tempdir().unwrap();
        record_exit(dir.path(), "stable", DESKTOP, 1_000, &ids(&["clare", "masty", "maop", "masty"]));
        assert_eq!(take(dir.path(), "headless", "headless", 2_000), ids(&["clare", "maop", "masty"]));
        // The restart of the Headless: the desktop has not exited since, so nothing is taken again.
        assert_eq!(take(dir.path(), "headless", "headless", 3_000), Vec::<String>::new());
        // The desktop runs again and exits with one agent up: the next Headless start takes that one.
        record_exit(dir.path(), "stable", DESKTOP, 4_000, &ids(&["clare"]));
        assert_eq!(take(dir.path(), "headless", "headless", 5_000), ids(&["clare"]));
    }

    #[test]
    fn a_headless_that_exited_after_the_desktop_does_not_take_its_old_list() {
        let dir = tempfile::tempdir().unwrap();
        record_exit(dir.path(), "stable", DESKTOP, 1_000, &ids(&["masty"]));
        record_exit(dir.path(), "headless", "headless", 2_000, &[]);
        assert!(take(dir.path(), "headless", "headless", 3_000).is_empty(), "the person's own Headless is the later word");
    }

    #[test]
    fn only_desktop_entries_of_other_channels_and_not_old_ones_are_taken() {
        let dir = tempfile::tempdir().unwrap();
        record_exit(dir.path(), "headless", "headless", 1_000, &ids(&["own"]));
        record_exit(dir.path(), "web", "web", 1_000, &ids(&["web-agent"]));
        record_exit(dir.path(), "old-desktop", DESKTOP, 1_000, &ids(&["too-old"]));
        record_exit(dir.path(), "stable", DESKTOP, MAX_AGE_MS + 5_000, &ids(&["recent"]));
        assert_eq!(take(dir.path(), "dev-headless", "headless", MAX_AGE_MS + 6_000), ids(&["recent"]));
    }

    #[test]
    fn a_missing_or_damaged_file_is_nothing_taken_and_never_an_error() {
        let dir = tempfile::tempdir().unwrap();
        assert!(take(dir.path(), "headless", "headless", 1_000).is_empty());
        std::fs::write(dir.path().join(FILE), b"not json").unwrap();
        assert!(take(dir.path(), "headless", "headless", 2_000).is_empty());
        record_exit(dir.path(), "stable", DESKTOP, 3_000, &ids(&["a"]));
        assert_eq!(take(dir.path(), "headless", "headless", 4_000), ids(&["a"]));
    }

    #[test]
    fn one_channels_exit_keeps_the_others_entries() {
        let dir = tempfile::tempdir().unwrap();
        record_exit(dir.path(), "stable", DESKTOP, 1_000, &ids(&["a"]));
        record_exit(dir.path(), "headless", "headless", 2_000, &ids(&["b"]));
        let book = read(dir.path());
        assert_eq!(book["stable"].uids, ids(&["a"]));
        assert_eq!(book["headless"].uids, ids(&["b"]));
    }
}
