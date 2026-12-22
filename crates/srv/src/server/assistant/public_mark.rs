// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Public-only assistants (SPEC_CONNECT_AN_ASSISTANT_REMOTE_MCP_2026_12_15.md, "The per-vendor privacy rule").
//!
//! What an assistant reads through its tools goes to its vendor, under the vendor's terms. Two vendors, Grok and Meta Muse, are
//! limited to public work until someone has read their data terms. The limit is enforced here, not advised: a connection of such
//! a vendor sees no task until the **person** has marked the connection's board as holding public work only, in Connectors,
//! Assistants. The mark is theirs to give because it widens what the vendor sees; taking it away is anyone's.
//!
//! The marks are kept per connection in a file in the config folder, so a restart keeps them. A file that cannot be read holds
//! no marks: unreadable means closed, never open.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, OnceLock};

const FILE_NAME: &str = "assistant-public-boards.json";

/// The vendors limited to public work, by the ids AgentMux Cloud's vendor profiles give them. Meta Muse's id is `muse`;
/// `meta-muse`, which an earlier build's token command sent, stays listed so that the rule holds under either.
const PUBLIC_ONLY_VENDORS: &[&str] = &["grok", "muse", "meta-muse"];

pub(super) fn vendor_is_public_only(vendor: &str) -> bool {
    PUBLIC_ONLY_VENDORS.contains(&vendor)
}

fn path() -> PathBuf {
    crate::backend::base::get_mux_config_dir().join(FILE_NAME)
}

/// The marks `path` holds; none when there is no file or it cannot be read.
fn read_file(path: &Path) -> BTreeSet<String> {
    let Ok(bytes) = std::fs::read(path) else { return BTreeSet::new() };
    let v = serde_json::from_slice::<serde_json::Value>(&bytes).ok();
    v.as_ref()
        .and_then(|v| v.get("ids"))
        .and_then(|ids| ids.as_array())
        .map(|ids| ids.iter().filter_map(|id| id.as_str().map(str::to_string)).collect())
        .unwrap_or_default()
}

fn slot() -> MutexGuard<'static, BTreeSet<String>> {
    static S: OnceLock<Mutex<BTreeSet<String>>> = OnceLock::new();
    // A test never reads or writes the real config folder.
    S.get_or_init(|| Mutex::new(if cfg!(test) { BTreeSet::new() } else { read_file(&path()) })).lock().unwrap_or_else(|p| p.into_inner())
}

/// Whether the person marked this connection's board as holding public work only.
pub(super) fn is_marked(connection_id: &str) -> bool {
    slot().contains(connection_id)
}

/// Marks the board, or takes the mark away. Kept before it is applied: a mark that could not be written is not given.
pub(super) fn set_marked(connection_id: &str, on: bool) -> Result<(), String> {
    let mut marks = slot();
    let mut next = marks.clone();
    if on {
        next.insert(connection_id.to_string());
    } else {
        next.remove(connection_id);
    }
    if !cfg!(test) {
        let body = serde_json::json!({ "ids": next.iter().collect::<Vec<_>>() });
        std::fs::write(path(), body.to_string()).map_err(|e| format!("could not keep the setting: {e}"))?;
    }
    *marks = next;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_grok_and_muse_are_public_only() {
        for v in ["grok", "muse", "meta-muse"] {
            assert!(vendor_is_public_only(v), "{v}");
        }
        for v in ["claude", "chatgpt", "gemini", "other", "", "Grok"] {
            assert!(!vendor_is_public_only(v), "{v}");
        }
    }

    #[test]
    fn a_mark_is_given_and_taken_away_for_one_connection() {
        assert!(!is_marked("conn_MarkTest1"));
        set_marked("conn_MarkTest1", true).unwrap();
        assert!(is_marked("conn_MarkTest1") && !is_marked("conn_MarkTest2"));
        set_marked("conn_MarkTest1", false).unwrap();
        assert!(!is_marked("conn_MarkTest1"));
    }

    #[test]
    fn an_unreadable_or_missing_file_holds_no_marks() {
        let dir = std::env::temp_dir().join(format!("assistant-marks-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert!(read_file(&dir.join("missing.json")).is_empty());
        let bad = dir.join("bad.json");
        std::fs::write(&bad, "not json").unwrap();
        assert!(read_file(&bad).is_empty());
        let good = dir.join("good.json");
        std::fs::write(&good, r#"{"ids":["conn_a","conn_b",3]}"#).unwrap();
        assert_eq!(read_file(&good), ["conn_a".to_string(), "conn_b".to_string()].into_iter().collect());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
