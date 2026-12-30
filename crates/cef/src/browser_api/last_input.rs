// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! When the person last used a browser pane's page with their own hands, for srv's retake rule: an agent that lost a
//! pane to the person's takeover may drive it again once the person has been idle in it for 60 seconds
//! (docs/specs/SPEC_BROWSER_RETAKE_AND_COMMANDEER_2026_11_04.md §1.2). Only input that reaches the page through the
//! window system counts (a click, the wheel on Windows, a key); the agent's own input goes in over CDP and a click
//! on the pane's chrome (address bar, buttons) is the app's, so neither is the person using the page.

use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;
use std::time::{Duration, Instant};

use axum::http::StatusCode;
use axum::Json;
use parking_lot::Mutex;
use serde::Deserialize;
use serde_json::json;

use super::types::ApiResponse;

/// Panes kept before the oldest entries are dropped: an entry only matters for a minute.
const KEPT: usize = 256;
const STALE_AFTER: Duration = Duration::from_secs(3600);

static LAST_INPUT: LazyLock<Mutex<HashMap<String, Instant>>> = LazyLock::new(Default::default);

/// The person just used pane `block_id`'s page.
pub fn note(block_id: &str) {
    note_at(&mut LAST_INPUT.lock(), block_id, Instant::now());
}

fn note_at(map: &mut HashMap<String, Instant>, block_id: &str, now: Instant) {
    if map.len() >= KEPT && !map.contains_key(block_id) {
        map.retain(|_, at| now.saturating_duration_since(*at) < STALE_AFTER);
    }
    map.insert(block_id.to_string(), now);
}

/// When the person last drove each pane from its toolbar or menus. Kept apart from `LAST_INPUT`: the retake rule
/// asks about the page only.
static LAST_TOOLBAR: LazyLock<Mutex<HashMap<String, Instant>>> = LazyLock::new(Default::default);

/// The person drove pane `block_id` from its address bar, buttons, menu or a mouse's side button.
pub fn note_toolbar(block_id: &str) {
    note_at(&mut LAST_TOOLBAR.lock(), block_id, Instant::now());
}

/// When the person last used the pane at all, its page or its toolbar; `None` when they have not since the host
/// started.
pub fn used_at(block_id: &str) -> Option<Instant> {
    let page = LAST_INPUT.lock().get(block_id).copied();
    page.max(LAST_TOOLBAR.lock().get(block_id).copied())
}

/// Seconds since the person last used the pane's page; `None` when they have not since the host started.
pub fn idle_secs(block_id: &str) -> Option<u64> {
    LAST_INPUT.lock().get(block_id).map(|at| at.elapsed().as_secs())
}

/// Panes whose current document the person has typed into (`hibernation`: such a page is not put to sleep while
/// it holds text, whatever its fields' defaults say).
static TYPED: LazyLock<Mutex<HashSet<String>>> = LazyLock::new(Default::default);

/// Whether a key can put text into a field or take it out: characters, Space, Enter, the deleting keys, an input
/// method's key, and paste and cut. Keys that only move about don't, so reading a page with them keeps nothing
/// awake. `command`: Ctrl (not AltGr) or Cmd is held.
fn writes(vk: i32, command: bool) -> bool {
    if command {
        return matches!(vk, 0x56 | 0x58); // V, X
    }
    matches!(vk, 0x08 | 0x0D | 0x20 | 0x2E | 0x30..=0x5A | 0x60..=0x6F | 0xBA..=0xC0 | 0xDB..=0xDF | 0xE2 | 0xE5)
}

/// The person pressed the key `vk` (a Windows key code) in pane `block_id`'s page.
pub fn note_key(block_id: &str, vk: i32, command: bool) {
    if writes(vk, command) {
        TYPED.lock().insert(block_id.to_string());
    }
}

/// The pane loaded a new document: nothing has been typed into it yet.
pub fn new_document(block_id: &str) {
    TYPED.lock().remove(block_id);
}

/// Whether the person has typed into the pane's current document.
pub fn typed_since_load(block_id: &str) -> bool {
    TYPED.lock().contains(block_id)
}

#[derive(Debug, Deserialize)]
pub struct LastInputReq {
    pub block_id: String,
}

/// `POST /agentmux/browser/last_input` — `{ idle_secs }` for a pane: seconds since the person last used its page, or
/// null when they have not.
pub async fn last_input_route(Json(req): Json<LastInputReq>) -> (StatusCode, Json<ApiResponse<serde_json::Value>>) {
    (StatusCode::OK, Json(ApiResponse::ok(json!({ "idle_secs": idle_secs(&req.block_id) }))))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pane_never_used_has_no_idle_time_and_a_used_one_has() {
        let pane = uuid::Uuid::new_v4().to_string();
        assert_eq!(idle_secs(&pane), None);
        note(&pane);
        assert_eq!(idle_secs(&pane), Some(0));
    }

    #[test]
    fn only_a_key_that_writes_counts_and_a_new_document_starts_over() {
        let pane = uuid::Uuid::new_v4().to_string();
        // Page Down, Left, Escape, F5, Shift, Ctrl+C.
        for (vk, command) in [(0x22, false), (0x25, false), (0x1B, false), (0x74, false), (0x10, false), (0x43, true)] {
            note_key(&pane, vk, command);
        }
        assert!(!typed_since_load(&pane));
        note_key(&pane, 0x41, false);
        assert!(typed_since_load(&pane));
        new_document(&pane);
        assert!(!typed_since_load(&pane));
        note_key(&pane, 0x56, true);
        assert!(typed_since_load(&pane), "a paste writes");
    }

    #[test]
    fn old_entries_go_when_the_map_is_full_and_the_new_pane_stays() {
        let now = Instant::now();
        let Some(old) = now.checked_sub(STALE_AFTER + Duration::from_secs(1)) else { return };
        let mut map: HashMap<String, Instant> = (0..KEPT).map(|i| (format!("old-{i}"), old)).collect();
        note_at(&mut map, "fresh", now);
        assert_eq!(map.len(), 1);
        assert!(map.contains_key("fresh"));
    }
}
