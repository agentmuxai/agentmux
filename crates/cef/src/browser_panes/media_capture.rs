// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Which browser panes capture the camera, the microphone or the screen now, for the line the window shows
//! (docs/specs/SPEC_BROWSER_PANE_CAMERA_ACCESS_2026_09_01.md §4).
//!
//! CEF says when a page starts and stops (`OnMediaAccessChange`), but never for a page that goes away with its
//! browser: it drops what would report the end first. So a capture ends here in one of two ways, both CEF's own word:
//! that callback says off, or the browser is closed (`OnBeforeClose`). It is kept by browser, not by pane: a pane moved
//! to another window is closed there and made again here with the same block id, and the old page's end must not end
//! the new page's capture.
//!
//! CEF's "video" is a camera or a shared screen, and it is on from the moment a device is opened, not from its first
//! picture. Its "audio" is a microphone or the computer's own sound. Which it is comes from what the page was allowed.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use cef::*;
use parking_lot::Mutex;
use tokio::sync::oneshot;

use crate::state::AppState;

/// `cef_media_access_permission_types_t`.
const MICROPHONE: u32 = 1 << 0;
const CAMERA: u32 = 1 << 1;
const SYSTEM_AUDIO: u32 = 1 << 2;
const SCREEN: u32 = 1 << 3;

/// What the window shows for one pane. All false: it captures nothing any more.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Capture {
    pub block_id: String,
    pub has_video: bool,
    pub has_audio: bool,
    /// What the video and the sound are, or may be: both kinds when the page was allowed both.
    pub camera: bool,
    pub screen: bool,
    pub microphone: bool,
    pub system_audio: bool,
    /// The site that was allowed last; empty when it isn't known, or nothing is captured.
    pub origin: String,
}

/// A window and what it is to show.
pub type Notice = (String, Capture);

struct Live {
    block_id: String,
    window: String,
    video: bool,
    audio: bool,
    allowed: u32,
    origin: String,
}

#[derive(Default)]
struct Allowed {
    origin: String,
    /// Allowed since a capture of the pane last started.
    bits: u32,
}

#[derive(Default)]
pub struct CaptureStore {
    /// By browser identifier.
    live: HashMap<i32, Live>,
    /// By block id.
    allowed: HashMap<String, Allowed>,
}

impl CaptureStore {
    /// `origin` was just allowed `bits` in the pane: what a capture that starts now is.
    pub fn allow(&mut self, block_id: &str, origin: &str, bits: u32) -> Vec<Notice> {
        let allowed = self.allowed.entry(block_id.to_string()).or_default();
        allowed.origin = origin.to_string();
        allowed.bits |= bits;
        // A second device beside one already on may bring no new word from CEF: say more rather than less.
        for live in self.live.values_mut().filter(|l| l.block_id == block_id) {
            live.allowed |= bits;
            live.origin = origin.to_string();
        }
        self.notices_for(block_id)
    }

    /// The pane's page is going: what it was allowed goes with it. What it captures stays until CEF says it ended.
    pub fn forget_allowed(&mut self, block_id: &str) {
        self.allowed.remove(block_id);
    }

    /// CEF's word on `browser`. `pane` is its block and window while it is a live pane; a browser that is no pane's and
    /// never captured is not followed.
    pub fn change(&mut self, browser: i32, pane: Option<(String, String)>, video: bool, audio: bool) -> Option<Notice> {
        if !video && !audio {
            return self.end(browser);
        }
        if let Some((block_id, window)) = pane {
            let (bits, origin) = self.allowed.get_mut(&block_id).map(|a| (std::mem::take(&mut a.bits), a.origin.clone())).unwrap_or_default();
            let live = self.live.entry(browser).or_insert(Live { block_id, window, video, audio, allowed: 0, origin });
            live.allowed |= bits;
        }
        let live = self.live.get_mut(&browser)?;
        (live.video, live.audio) = (video, audio);
        let (block_id, window) = (live.block_id.clone(), live.window.clone());
        Some(self.notice(block_id, window))
    }

    /// `browser` captures nothing any more: CEF said so, or it is closed.
    pub fn end(&mut self, browser: i32) -> Option<Notice> {
        let live = self.live.remove(&browser)?;
        Some(self.notice(live.block_id, live.window))
    }

    /// What `window` shows now.
    pub fn in_window(&self, window: &str) -> Vec<Capture> {
        let mut blocks: Vec<&str> = self.live.values().filter(|l| l.window == window).map(|l| l.block_id.as_str()).collect();
        blocks.sort_unstable();
        blocks.dedup();
        blocks.into_iter().map(|b| self.notice(b.to_string(), window.to_string()).1).collect()
    }

    /// The browsers of the pane that capture.
    pub fn browsers_of(&self, block_id: &str) -> Vec<i32> {
        self.live.iter().filter(|(_, l)| l.block_id == block_id).map(|(id, _)| *id).collect()
    }

    fn notices_for(&self, block_id: &str) -> Vec<Notice> {
        let mut windows: Vec<&str> = self.live.values().filter(|l| l.block_id == block_id).map(|l| l.window.as_str()).collect();
        windows.sort_unstable();
        windows.dedup();
        windows.into_iter().map(|w| self.notice(block_id.to_string(), w.to_string())).collect()
    }

    /// The pane in that window, all its browsers there taken together.
    fn notice(&self, block_id: String, window: String) -> Notice {
        let (mut has_video, mut has_audio, mut bits, mut origin) = (false, false, 0, String::new());
        for live in self.live.values().filter(|l| l.block_id == block_id && l.window == window) {
            has_video |= live.video;
            has_audio |= live.audio;
            bits |= live.allowed;
            if !live.origin.is_empty() {
                origin.clone_from(&live.origin);
            }
        }
        let screen = has_video && bits & SCREEN != 0;
        let system_audio = has_audio && bits & SYSTEM_AUDIO != 0;
        // Not known to be the computer's own: call it the camera, or the microphone, which matter more.
        let camera = has_video && (bits & CAMERA != 0 || !screen);
        let microphone = has_audio && (bits & MICROPHONE != 0 || !system_audio);
        (window, Capture { block_id, has_video, has_audio, camera, screen, microphone, system_audio, origin })
    }
}

/// Tell the windows. The store's lock must not be held.
fn tell(state: &AppState, notices: impl IntoIterator<Item = Notice>) {
    for (window, capture) in notices {
        tracing::info!(
            target: "pane-media",
            block_id = %capture.block_id, %window,
            camera = capture.camera, screen = capture.screen, microphone = capture.microphone, system_audio = capture.system_audio,
            "pane media capture state changed"
        );
        let payload = serde_json::to_value(&capture).unwrap_or_default();
        crate::events::emit_event_to_window(state, &window, "pane-media-capture-changed", &payload);
    }
}

/// A page was allowed `bits`.
pub fn allowed(state: &AppState, block_id: &str, origin: &str, bits: u32) {
    let notices = state.media_captures.lock().allow(block_id, origin, bits);
    tell(state, notices);
}

/// `OnMediaAccessChange`.
pub fn changed(state: &AppState, browser: &mut Browser, video: bool, audio: bool) {
    let id = browser.identifier();
    let pane = state.block_id_for_browser(browser).map(|block_id| {
        let window = state.browser_pane_window_label(&block_id).unwrap_or_else(|| "main".to_string());
        (block_id, window)
    });
    let notice = state.media_captures.lock().change(id, pane, video, audio);
    tell(state, notice);
}

/// `OnBeforeClose`, for every browser however it was closed. By its id, not its label: a pane closed on Windows is out
/// of the `browsers` map by then.
pub fn browser_closed(state: &AppState, browser: i32) {
    let notice = state.media_captures.lock().end(browser);
    tell(state, notice);
}

/// The pane is closing, or its access is taken back: what it was allowed, and what it is still asking for, ends.
pub fn forget_pane(state: &AppState, block_id: &str) {
    state.media_grants.lock().clear_pane(block_id);
    state.media_captures.lock().forget_allowed(block_id);
    super::media_prompt::cancel_pane_any_thread(block_id);
}

/// Stop was clicked. Two steps, and both are required (§3.7):
///
/// 1. drop the grant, so the page can't silently acquire it again; and
/// 2. reload the pane, the only guaranteed way to stop a capture already in flight: CEF has no API that ends one, and
///    asking the page to stop its own tracks would make a security control depend on the page's cooperation.
///
/// In that order: the reloaded page would be allowed again by a grant that is about to go.
///
/// Answers whether the pane is there (`live`: its page is on its way out, and CEF says when its capture ended) and
/// whether anything of it captures still.
pub async fn revoke(state: &Arc<AppState>, block_id: &str) -> serde_json::Value {
    forget_pane(state, block_id);
    crate::client::downloads::forget_pane(block_id);
    tracing::info!(
        target: "pane-media",
        %block_id,
        "revoking media access — grants cleared, reloading pane to stop any live capture"
    );
    state.browser_panes.reload(block_id, state);
    let live = state.live_browser_pane_label(block_id).is_some();
    serde_json::json!({ "live": live, "capturing": still_capturing(state, block_id).await })
}

const UI_WAIT: Duration = Duration::from_secs(5);
type Reply = Arc<Mutex<Option<oneshot::Sender<()>>>>;

/// Whether the pane still captures, after asking CEF which of its browsers exist: one that is gone captures nothing.
async fn still_capturing(state: &Arc<AppState>, block_id: &str) -> bool {
    let (tx, rx) = oneshot::channel();
    let mut task = DropGoneBrowsersTask::new(state.clone(), block_id.to_string(), Arc::new(Mutex::new(Some(tx))));
    if post_task(ThreadId::UI, Some(&mut task)) != 0 {
        let _ = tokio::time::timeout(UI_WAIT, rx).await;
    }
    !state.media_captures.lock().browsers_of(block_id).is_empty()
}

wrap_task! {
    pub struct DropGoneBrowsersTask {
        state: Arc<AppState>,
        block_id: String,
        reply: Reply,
    }

    impl Task {
        fn execute(&self) {
            let ids = self.state.media_captures.lock().browsers_of(&self.block_id);
            for id in ids {
                if browser_host_get_browser_by_identifier(id).is_none() {
                    browser_closed(&self.state, id);
                }
            }
            if let Some(reply) = self.reply.lock().take() {
                let _ = reply.send(());
            }
        }
    }
}

#[cfg(test)]
#[path = "media_capture_tests.rs"]
mod tests;
