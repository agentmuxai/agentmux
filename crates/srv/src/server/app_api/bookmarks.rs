// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `bookmarks.list` / `.add` / `.remove` — the browser pane's saved-URL list.
//! Deliberately a thin wrapper over `backend::bookmarks_store`: no `Store`/
//! sqlite involvement, no per-agent scoping — see
//! `docs/specs/SPEC_BROWSER_PANE_BOOKMARKS_AND_GO_ICON_2026_08_22.md` for why
//! this is a dedicated `shared_dir` file instead of the ABF/`db_bundles`
//! pattern the rest of this directory mostly follows.

use super::*;
use crate::backend::bookmarks_store::{self, BrowserBookmark};

pub fn register(engine: &Arc<WshRpcEngine>, _state: &AppState) {
    register_bookmarks_list(engine);
    register_bookmarks_changes(engine);
}

/// `None` from `bookmarks_file_path()` means `DataPaths` couldn't resolve
/// (unusual/CI env, same fallback `providers_handlers.rs` already accepts
/// for `provider_auth_dir()`) — best-effort empty list rather than an RPC
/// error, so a missing data-dir environment doesn't break the whole nav bar.
fn bookmarks_list_impl() -> Result<Vec<BrowserBookmark>, String> {
    let Some(path) = bookmarks_store::bookmarks_file_path() else {
        return Ok(Vec::new());
    };
    bookmarks_store::read_bookmarks(&path)
}

fn register_bookmarks_list(engine: &Arc<WshRpcEngine>) {
    // Typed registration (SPEC_RPC_BINDINGS_CODEGEN_2026_09_07.md §3.1) — the
    // request/response shapes are named types carrying `#[derive(ts_rs::TS)]`,
    // so the frontend consumes generated bindings and drift fails the build.
    // `()` is a legal Req for a command that takes no arguments.
    engine.register_typed(COMMAND_BOOKMARKS_LIST, move |_req: CommandBookmarksListData, _ctx| async move {
        Ok(BookmarksResult { bookmarks: bookmarks_list_impl()? })
    });
}

/// `bookmarks.add` and `bookmarks.remove`: srv changes the stored list itself, so what a pane doesn't
/// know of stays. Unlike bookmarks.list's best-effort empty fallback, a save with nowhere to durably
/// land fails loudly (the spec's "shared_dir can't be resolved" entry).
fn register_bookmarks_changes(engine: &Arc<WshRpcEngine>) {
    engine.register_typed(COMMAND_BOOKMARKS_ADD, move |req: CommandBookmarksAddData, _ctx| {
        change(move |path| bookmarks_store::add_bookmark(path, &req.url, &req.title, &req.favicon_url))
    });
    engine.register_typed(COMMAND_BOOKMARKS_REMOVE, move |req: CommandBookmarksRemoveData, _ctx| {
        change(move |path| bookmarks_store::remove_bookmark(path, &req.url))
    });
}

/// Off the async workers: it waits for a file lock.
async fn change(
    apply: impl FnOnce(&std::path::Path) -> Result<Vec<BrowserBookmark>, String> + Send + 'static,
) -> Result<BookmarksResult, String> {
    let path = bookmarks_store::bookmarks_file_path().ok_or_else(|| "bookmarks: could not resolve the shared data directory".to_string())?;
    let bookmarks = tokio::task::spawn_blocking(move || apply(&path)).await.map_err(|e| e.to_string())??;
    Ok(BookmarksResult { bookmarks })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Pins the payload shape the FRONTEND actually sends for bookmarks.list.
    /// The stub's `data` defaults to `{}`, and serde accepts `()` only from
    /// `null` — so typing the handler's Req as `()` broke every list call at
    /// runtime while compiling cleanly (codex P1 on PR #3293). This test fails
    /// if anyone narrows the Req back to a unit type.
    #[test]
    fn list_req_accepts_the_empty_object_the_stub_sends() {
        let sent_by_stub = json!({});
        serde_json::from_value::<CommandBookmarksListData>(sent_by_stub)
            .expect("bookmarks.list must accept the {} payload the frontend sends");
        // and a unit Req would NOT have:
        assert!(serde_json::from_value::<()>(json!({})).is_err());
    }

    #[test]
    fn a_change_must_name_its_page() {
        assert!(serde_json::from_value::<CommandBookmarksAddData>(json!({ "title": "T" })).is_err());
        assert!(serde_json::from_value::<CommandBookmarksRemoveData>(json!({})).is_err());
    }
}
