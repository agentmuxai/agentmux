// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A connection ended in AgentMux Cloud, or from another computer, never reaches this computer's own revoke, so its tasks
//! would stay taken. Each connection listed is kept with the account it was listed for, in a file in the config folder so a
//! restart keeps it; one of that account which a later list no longer has is gone, and its tasks go back. A connection of
//! another account is only out of sight.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, OnceLock};

use serde::{Deserialize, Serialize};

use super::entry::Entry;
use crate::server::AppState;

const FILE_NAME: &str = "assistant-connections.json";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Seen {
    account: String,
    name: String,
    vendor: String,
}

/// By connection id.
type AllSeen = BTreeMap<String, Seen>;

fn path() -> PathBuf {
    crate::backend::base::get_mux_config_dir().join(FILE_NAME)
}

/// What `path` holds; nothing when there is no file or it cannot be read.
fn read_file(path: &Path) -> AllSeen {
    std::fs::read(path).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

fn slot() -> MutexGuard<'static, AllSeen> {
    static S: OnceLock<Mutex<AllSeen>> = OnceLock::new();
    // A test never reads or writes the real config folder.
    S.get_or_init(|| Mutex::new(if cfg!(test) { AllSeen::new() } else { read_file(&path()) })).lock().unwrap_or_else(|p| p.into_inner())
}

/// Notes the connections `list` has for `account`, and returns those of the account that are ended: seen before and not in
/// it, or in it as revoked.
fn note(seen: &mut AllSeen, account: &str, list: &[Entry]) -> Vec<Entry> {
    for e in list {
        seen.insert(e.id.clone(), Seen { account: account.to_string(), name: e.name.clone(), vendor: e.vendor.clone() });
    }
    seen.iter()
        .filter(|(id, s)| s.account == account && !list.iter().any(|e| &e.id == *id && e.status != "revoked"))
        .map(|(id, s)| Entry { id: id.clone(), name: s.name.clone(), vendor: s.vendor.clone(), ..Default::default() })
        .collect()
}

/// Gives back, with `give`, the tasks of each ended connection, and forgets those it managed. One whose tasks may not all
/// have gone back is kept, so the next list tries again.
fn settle(seen: &mut AllSeen, account: &str, list: &[Entry], mut give: impl FnMut(&Entry) -> bool) {
    for entry in note(seen, account, list) {
        if give(&entry) {
            seen.remove(&entry.id);
        }
    }
}

/// Gives back the tasks of the connections of `account` that are ended, going by `list`, a list that was read whole.
pub(super) fn give_back_gone(state: &AppState, account: &str, list: &[Entry]) {
    if account.is_empty() {
        return;
    }
    let mut seen = slot();
    let before = seen.clone();
    settle(&mut seen, account, list, |entry| super::manage::give_back(state, entry, "AgentMux", "system"));
    if *seen != before && !cfg!(test) {
        let written = serde_json::to_vec(&*seen).map_err(|e| e.to_string()).and_then(|b| std::fs::write(path(), b).map_err(|e| e.to_string()));
        if let Err(e) = written {
            tracing::warn!(error = %e, "assistant: the connections seen could not be kept");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::entry::read_list;
    use super::*;

    fn listed(id: &str, status: &str) -> Entry {
        Entry { id: id.into(), status: status.into(), ..Default::default() }
    }

    fn ids(entries: Vec<Entry>) -> Vec<String> {
        entries.into_iter().map(|e| e.id).collect()
    }

    #[test]
    fn only_a_connection_the_same_account_no_longer_has_is_ended() {
        let mut seen = AllSeen::new();
        assert!(note(&mut seen, "me", &[listed("a", "active"), listed("b", "paused")]).is_empty());
        assert_eq!(ids(note(&mut seen, "me", &[listed("b", "paused")])), ["a"]);
        // Signed in to another account: nothing of the first one's is ended, only out of sight.
        assert!(note(&mut seen, "other", &[]).is_empty());
        assert_eq!(ids(note(&mut seen, "me", &[listed("b", "revoked")])), ["a", "b"]);
    }

    #[test]
    fn a_connection_is_kept_until_its_tasks_went_back() {
        let mut seen = AllSeen::new();
        settle(&mut seen, "me", &[listed("a", "active")], |_| panic!("nothing is ended"));
        settle(&mut seen, "me", &[], |_| false);
        let mut tried = Vec::new();
        settle(&mut seen, "me", &[], |e| {
            tried.push(e.id.clone());
            true
        });
        assert_eq!(tried, ["a"], "tried again after the failure");
        assert!(seen.is_empty(), "forgotten once it worked");
    }

    #[test]
    fn an_answer_that_is_not_a_list_is_not_an_empty_one() {
        assert_eq!(read_list("<html>"), None);
        assert_eq!(read_list("{}"), None);
        assert_eq!(read_list(r#"{"connections":[{"name":"no id"}]}"#), None);
        assert_eq!(read_list(r#"{"connections":[]}"#), Some(Vec::new()));
    }
}
