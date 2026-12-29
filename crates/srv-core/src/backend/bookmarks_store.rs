// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Browser-pane bookmarks — a flat list of saved URLs, deliberately stored
//! under `shared_dir` (`~/.agentmux/shared/browser-bookmarks.json`) rather
//! than `settings.json`. `settings.json` isolation is whole-file only (see
//! `docs/specs/SPEC_SETTINGS_ISOLATED_BY_CHANNEL_2026_08_19.md` §6 — per-key
//! tiering was considered and rejected there), so a key inside it can't stay
//! global while the rest of the file is channel-isolated. `shared_dir` is
//! this codebase's existing mechanism for data that must always be global
//! regardless of channel/isolation flags — the same directory already backs
//! the agent registry, transcripts, and `provider_auth_dir()`. See
//! `docs/specs/SPEC_BROWSER_PANE_BOOKMARKS_AND_GO_ICON_2026_08_22.md`.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// One saved bookmark. `favicon_url` and `created_at` are best-effort —
/// absent on any record written before a field was added, so both default
/// on deserialize rather than failing the whole list over one old entry.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct BrowserBookmark {
    pub id: String,
    pub title: String,
    pub url: String,
    #[serde(default)]
    pub favicon_url: String,
    // #[ts(type = "number")]: ts-rs maps i64 -> `bigint` by default, which is
    // not assignable to `number` in TypeScript. Every consumer of this field
    // treats it as a JS millisecond timestamp (`ToggleBookmarkInput.now: () =>
    // number`), and ms-since-epoch stays exactly representable in an f64 until
    // the year 275760 — so `number` is both correct and required for the
    // frontend to compile. Any future rpc_types field with an i64 timestamp
    // needs this same annotation; see SPEC_RPC_BINDINGS_CODEGEN_2026_09_07.md.
    #[serde(default)]
    #[ts(type = "number")]
    pub created_at: i64,
}

const BOOKMARKS_FILE_NAME: &str = "browser-bookmarks.json";

/// Resolves the shared, cross-channel bookmarks file path. Returns `None`
/// when `DataPaths` can't resolve (CI / unusual env) — mirrors
/// `providers_handlers.rs`'s own `DataPaths::from_env()` best-effort
/// fallback, so callers stay best-effort too rather than erroring the whole
/// nav bar over an environment that never has this info anyway.
pub fn bookmarks_file_path() -> Option<PathBuf> {
    crate::registry::shared_guard::state_dir().map(|dir| dir.join(BOOKMARKS_FILE_NAME))
}

/// Read the bookmarks list. A missing file is "no bookmarks yet", not an
/// error — every fresh install/environment starts here. A present-but-
/// unparseable file IS an error: silently resetting to an empty list would
/// look exactly like the user's saved bookmarks vanished, so this fails
/// loud instead (matches this codebase's general preference for warning
/// over silent data loss, e.g. the ABF import path's warning-budget
/// conventions).
pub fn read_bookmarks(path: &Path) -> Result<Vec<BrowserBookmark>, String> {
    let content = match std::fs::read_to_string(path) {
        Ok(content) => content,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(format!("read bookmarks: {e}")),
    };
    if content.trim().is_empty() {
        return Ok(Vec::new());
    }
    serde_json::from_str(&content).map_err(|e| format!("parse bookmarks: {e}"))
}

/// Save the page at `url`, unless it is saved already (one bookmark per URL).
/// The list as it is saved now. A page without a title yet is listed by its URL.
pub fn add_bookmark(path: &Path, url: &str, title: &str, favicon_url: &str) -> Result<Vec<BrowserBookmark>, String> {
    change_bookmarks(path, |list| {
        if list.iter().any(|b| b.url == url) {
            return;
        }
        list.push(BrowserBookmark {
            id: uuid::Uuid::new_v4().to_string(),
            title: if title.is_empty() { url } else { title }.to_string(),
            url: url.to_string(),
            favicon_url: favicon_url.to_string(),
            created_at: agentmux_common::time::now_ms(),
        });
    })
}

/// Take the bookmark for `url` off the list. The list as it is saved now.
pub fn remove_bookmark(path: &Path, url: &str) -> Result<Vec<BrowserBookmark>, String> {
    change_bookmarks(path, |list| list.retain(|b| b.url != url))
}

/// One change to the saved list, made to what is stored at that moment. The
/// file is shared by every pane, window and install on the computer, so an OS
/// file lock on `browser-bookmarks.json.lock` (never removed: that would give
/// two writers two locks) spans the read and the write. A list that can't be
/// read is an error and stays as it is.
fn change_bookmarks(path: &Path, change: impl FnOnce(&mut Vec<BrowserBookmark>)) -> Result<Vec<BrowserBookmark>, String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("mkdir: {e}"))?;
    }
    let turn = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(path.with_file_name(format!("{BOOKMARKS_FILE_NAME}.lock")))
        .map_err(|e| format!("lock bookmarks: {e}"))?;
    turn.lock().map_err(|e| format!("lock bookmarks: {e}"))?;
    let mut list = read_bookmarks(path)?;
    let before = list.len();
    change(&mut list);
    if list.len() != before {
        write_bookmarks(path, &list)?;
    }
    Ok(list)
}

/// Write the whole bookmarks list, replacing whatever was there before: only
/// for [`change_bookmarks`], which holds the lock. Writes to a per-call unique
/// temp file then renames over the real path, so a crash never leaves a
/// half-written, corrupt `browser-bookmarks.json` behind.
fn write_bookmarks(path: &Path, bookmarks: &[BrowserBookmark]) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("mkdir: {e}"))?;
    }
    let json = serde_json::to_string_pretty(bookmarks).map_err(|e| format!("serialize bookmarks: {e}"))?;
    let tmp = path.with_file_name(format!(
        ".{BOOKMARKS_FILE_NAME}.{}.tmp",
        uuid::Uuid::new_v4()
    ));
    std::fs::write(&tmp, &json).map_err(|e| format!("write bookmarks: {e}"))?;
    std::fs::rename(&tmp, path).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        format!("rename bookmarks: {e}")
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bookmark(id: &str, url: &str) -> BrowserBookmark {
        BrowserBookmark {
            id: id.to_string(),
            title: format!("Title for {id}"),
            url: url.to_string(),
            favicon_url: String::new(),
            created_at: 0,
        }
    }

    #[test]
    fn missing_file_reads_as_empty_list() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(BOOKMARKS_FILE_NAME);
        assert_eq!(read_bookmarks(&path).unwrap(), Vec::new());
    }

    #[test]
    fn empty_file_reads_as_empty_list() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(BOOKMARKS_FILE_NAME);
        std::fs::write(&path, "").unwrap();
        assert_eq!(read_bookmarks(&path).unwrap(), Vec::new());
    }

    #[test]
    fn write_then_read_round_trips() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(BOOKMARKS_FILE_NAME);
        let bookmarks = vec![
            bookmark("b1", "https://example.com"),
            bookmark("b2", "https://agentmux.ai"),
        ];
        write_bookmarks(&path, &bookmarks).unwrap();
        assert_eq!(read_bookmarks(&path).unwrap(), bookmarks);
    }

    fn urls(list: &[BrowserBookmark]) -> Vec<&str> {
        list.iter().map(|b| b.url.as_str()).collect()
    }

    #[test]
    fn a_change_keeps_every_other_bookmark() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("nested").join("dir").join(BOOKMARKS_FILE_NAME);
        add_bookmark(&path, "https://example.com", "Example", "https://example.com/f.ico").unwrap();
        let two = add_bookmark(&path, "https://agentmux.ai", "", "").unwrap();
        assert_eq!(urls(&two), ["https://example.com", "https://agentmux.ai"]);
        assert_eq!((two[0].title.as_str(), two[0].favicon_url.as_str()), ("Example", "https://example.com/f.ico"));
        assert_eq!(two[1].title, "https://agentmux.ai", "a page with no title yet");
        assert!(two[0].created_at > 0 && two[0].id != two[1].id);
        assert_eq!(add_bookmark(&path, "https://example.com", "Again", "").unwrap(), two, "one bookmark per URL");
        assert_eq!(urls(&remove_bookmark(&path, "https://example.com").unwrap()), ["https://agentmux.ai"]);
        assert_eq!(urls(&remove_bookmark(&path, "https://not.saved").unwrap()), ["https://agentmux.ai"]);
        assert_eq!(urls(&read_bookmarks(&path).unwrap()), ["https://agentmux.ai"]);
    }

    #[test]
    fn panes_that_add_at_the_same_time_all_keep_theirs() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(BOOKMARKS_FILE_NAME);
        std::thread::scope(|scope| {
            for pane in 0..8 {
                let path = &path;
                scope.spawn(move || {
                    for page in 0..5 {
                        add_bookmark(path, &format!("https://example.com/{pane}/{page}"), "", "").unwrap();
                    }
                });
            }
        });
        assert_eq!(read_bookmarks(&path).unwrap().len(), 40);
    }

    #[test]
    fn a_list_that_can_not_be_read_is_never_replaced() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(BOOKMARKS_FILE_NAME);
        for unreadable in [&b"[{\"id\":\"b1\""[..], &b"[\"caf\xe9\"]"[..]] {
            std::fs::write(&path, unreadable).unwrap();
            assert!(add_bookmark(&path, "https://example.com", "", "").is_err());
            assert!(remove_bookmark(&path, "https://example.com").is_err());
            assert_eq!(std::fs::read(&path).unwrap(), unreadable);
        }
    }

    #[test]
    fn corrupt_json_fails_loud_instead_of_silently_resetting_to_empty() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(BOOKMARKS_FILE_NAME);
        std::fs::write(&path, "{not valid json").unwrap();
        let err = read_bookmarks(&path).unwrap_err();
        assert!(err.contains("parse bookmarks"));
    }

    #[test]
    fn old_record_missing_favicon_and_created_at_still_parses() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(BOOKMARKS_FILE_NAME);
        std::fs::write(&path, r#"[{"id":"b1","title":"T","url":"https://example.com"}]"#).unwrap();
        let bookmarks = read_bookmarks(&path).unwrap();
        assert_eq!(
            bookmarks,
            vec![BrowserBookmark {
                id: "b1".to_string(),
                title: "T".to_string(),
                url: "https://example.com".to_string(),
                favicon_url: String::new(),
                created_at: 0,
            }]
        );
    }
}
