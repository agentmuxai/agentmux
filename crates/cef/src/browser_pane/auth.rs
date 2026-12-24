// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! HTTP Basic / Digest auth callback registry.
//!
//! When CEF fires `RequestHandler::get_auth_credentials` for a browser
//! pane, the host returns `1` (will-async-respond), parks the
//! `AuthCallback` in this registry keyed by a generated `request_id`,
//! and broadcasts a `browser-pane-auth-required` event to the renderer.
//! The renderer prompts the user and replies via the
//! `browser_pane_auth_submit` / `browser_pane_auth_cancel` IPC
//! commands, which resolve the callback here and complete the CEF
//! flow.
//!
//! An entry whose box is on screen also says which site and realm it asks
//! for ([`Space`]), so that an answer given elsewhere settles it too.
//!
//! Phase α of SPEC_BROWSER_PANE_HTTP_BASIC_AUTH_2026_05_18.md.

use cef::{AuthCallback, ImplAuthCallback};
use parking_lot::Mutex;
use std::collections::HashMap;
use std::sync::OnceLock;
use std::time::{Duration, Instant};
use tokio::runtime::Handle;

/// The site and realm a sign-in box on screen asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Space {
    pub origin: String,
    pub realm: String,
    pub is_proxy: bool,
}

/// One parked auth challenge — the CEF callback plus the block_id
/// owning it (so pane-close can clean up just its entries) and a
/// monotonically-increasing arming epoch (so a delayed timeout task
/// can detect "this request was already resolved + re-registered
/// under the same id" and bail). The epoch is a defensive guard;
/// uuid request_ids shouldn't collide.
struct Entry<C> {
    block_id: String,
    callback: C,
    epoch: u64,
    /// Set once the person's box shows this challenge.
    shown: Option<Space>,
}

/// The parked challenges by request id, and when each pane's last one ended. Generic over the callback so that
/// what it does can be tested.
struct Parked<C>(HashMap<String, Entry<C>>, HashMap<String, Instant>);

impl<C> Parked<C> {
    /// `false` when a challenge already held this id (it is replaced).
    fn insert(&mut self, request_id: String, block_id: String, callback: C, epoch: u64) -> bool {
        self.0.insert(request_id, Entry { block_id, callback, epoch, shown: None }).is_none()
    }

    /// Every way a challenge ends goes through here.
    fn take(&mut self, request_id: &str) -> Option<C> {
        let entry = self.0.remove(request_id)?;
        self.1.insert(entry.block_id, Instant::now());
        Some(entry.callback)
    }

    fn take_epoch(&mut self, request_id: &str, epoch: u64) -> Option<C> {
        match self.0.get(request_id) {
            Some(entry) if entry.epoch == epoch => self.take(request_id),
            _ => None,
        }
    }

    fn take_block(&mut self, block_id: &str) -> Vec<(String, C)> {
        let ids: Vec<String> = self.0.iter().filter(|(_, e)| e.block_id == block_id).map(|(k, _)| k.clone()).collect();
        ids.into_iter().filter_map(|id| self.take(&id).map(|callback| (id, callback))).collect()
    }

    /// Whether a challenge of `block_id` waits for its answer, and when the last one that ended did.
    fn waiting(&self, block_id: &str) -> (bool, Option<Instant>) {
        (self.0.values().any(|e| e.block_id == block_id), self.1.get(block_id).copied())
    }

    /// The box shows `request_id` now. `false` when the challenge is gone: there is nothing to show.
    fn show(&mut self, request_id: &str, space: Space) -> bool {
        let Some(entry) = self.0.get_mut(request_id) else { return false };
        entry.shown = Some(space);
        true
    }

    fn shown(&self, request_id: &str) -> Option<(String, Space)> {
        self.0.get(request_id).and_then(|e| e.shown.clone().map(|space| (e.block_id.clone(), space)))
    }

    /// `(request_id, block_id)` of every box that asks for `space` in a pane where one of the requests `asked` still waits.
    /// A pane that has loaded another page since has none waiting: a box there is the new page's own.
    fn boxes(&self, asked: &[&str], space: &Space) -> Vec<(String, String)> {
        let blocks: Vec<&str> = asked.iter().filter_map(|id| self.0.get(*id)).map(|e| e.block_id.as_str()).collect();
        self.0
            .iter()
            .filter(|(_, e)| e.shown.as_ref() == Some(space) && blocks.contains(&e.block_id.as_str()))
            .map(|(id, e)| (id.clone(), e.block_id.clone()))
            .collect()
    }
}

/// HashMap::new is not const-fn so the static needs lazy init.
fn pending() -> &'static Mutex<Parked<AuthCallback>> {
    static CELL: OnceLock<Mutex<Parked<AuthCallback>>> = OnceLock::new();
    CELL.get_or_init(|| Mutex::new(Parked(HashMap::new(), HashMap::new())))
}

static NEXT_EPOCH: std::sync::atomic::AtomicU64 =
    std::sync::atomic::AtomicU64::new(0);

/// Tokio runtime Handle captured from `main.rs` so `register()` can
/// schedule the TTL timer from any thread — CEF invokes
/// `get_auth_credentials` on its IO thread, which has no
/// `Handle::current()`, so a bare `tokio::spawn(...)` would panic
/// with "there is no reactor running".
static TOKIO_HANDLE: OnceLock<Handle> = OnceLock::new();

/// Install the Tokio runtime Handle. Called once from `main.rs` after
/// `Runtime::new()` and before CEF starts dispatching callbacks.
pub fn set_runtime_handle(h: Handle) {
    let _ = TOKIO_HANDLE.set(h);
}

/// The Tokio runtime, for other CEF callbacks that park something and need a
/// timer (`client::jsdialog`). None before `set_runtime_handle`.
pub(crate) fn runtime() -> Option<&'static Handle> {
    TOKIO_HANDLE.get()
}

/// Maximum time a callback can sit parked before we cancel it
/// automatically. Bounds the leak if the renderer never replies
/// (background tab + suspended JS, hung modal). 5 minutes is well
/// above any realistic credential-entry time and well below "user
/// noticed and wondered what happened."
const PARKED_TTL: Duration = Duration::from_secs(5 * 60);

/// Park a CEF auth callback under `request_id`. The renderer will
/// resolve it shortly via `submit` / `cancel`. A 5-minute timeout
/// task is armed alongside so the entry can't leak indefinitely if
/// the renderer never replies. Replaces any prior entry for the same
/// id (shouldn't happen — ids are uuid4).
///
/// `on_expired` runs when the timeout cancels the challenge (not when it was answered or the pane
/// closed), so whoever waited on the person can be told it ended.
pub fn register(request_id: String, block_id: String, cb: AuthCallback, on_expired: Box<dyn FnOnce() + Send>) {
    use std::sync::atomic::Ordering;
    let epoch = NEXT_EPOCH.fetch_add(1, Ordering::Relaxed);
    if !pending().lock().insert(request_id.clone(), block_id, cb, epoch) {
        tracing::warn!(
            "[browser-pane-auth] duplicate request_id {} — overwriting",
            request_id
        );
    }
    // Arm the TTL. A delayed task that runs `cancel + remove` if the
    // entry's epoch still matches when the timeout fires. If the
    // renderer resolved the request before the timeout, the epoch
    // check fails and the task is a no-op.
    //
    // Spawn via the stored Handle — `tokio::spawn` would panic here
    // because CEF calls this from its IO thread, which has no
    // current runtime. If the handle isn't installed (init order
    // bug), log and skip the TTL rather than crash the host.
    let rid = request_id;
    match TOKIO_HANDLE.get() {
        Some(handle) => {
            handle.spawn(async move {
                tokio::time::sleep(PARKED_TTL).await;
                let to_cancel = pending().lock().take_epoch(&rid, epoch);
                if let Some(cb) = to_cancel {
                    tracing::warn!(
                        "[browser-pane-auth] request_id {} timed out after {:?} — auto-cancel",
                        rid, PARKED_TTL
                    );
                    cb.cancel();
                    on_expired();
                }
            });
        }
        None => {
            tracing::error!(
                "[browser-pane-auth] tokio handle not installed; TTL timer skipped for request_id {} \
                 — callback will leak if the renderer never replies. Did main.rs call set_runtime_handle?",
                rid
            );
        }
    }
}

/// Pop the callback for `request_id`. Returns None if it was already
/// resolved (e.g. submit + cancel race) or never existed.
pub fn take(request_id: &str) -> Option<AuthCallback> {
    pending().lock().take(request_id)
}

/// Whether the challenge `request_id` still waits for an answer.
pub fn is_parked(request_id: &str) -> bool {
    pending().lock().0.contains_key(request_id)
}

/// The box shows `request_id` now. `false` when the challenge is gone.
pub fn show(request_id: &str, space: Space) -> bool {
    pending().lock().show(request_id, space)
}

/// The pane and site of the box showing `request_id`.
pub fn shown(request_id: &str) -> Option<(String, Space)> {
    pending().lock().shown(request_id)
}

/// [`Parked::boxes`] of the parked challenges.
pub fn boxes(asked: &[&str], space: &Space) -> Vec<(String, String)> {
    pending().lock().boxes(asked, space)
}

/// [`Parked::waiting`] of the parked challenges, for the pane load watchdog.
pub(crate) fn waiting(block_id: &str) -> (bool, Option<Instant>) {
    pending().lock().waiting(block_id)
}

/// Cancel every callback parked for `block_id` — called when the pane
/// closes or goes on to another page, so a prompt left behind doesn't
/// leak CEF refcounts. Returns the ids cancelled.
pub fn cancel_for_block(block_id: &str) -> Vec<String> {
    let to_cancel = pending().lock().take_block(block_id);
    let n = to_cancel.len();
    let mut ids = Vec::with_capacity(n);
    for (id, cb) in to_cancel {
        cb.cancel();
        ids.push(id);
    }
    if n > 0 {
        tracing::info!(
            "[browser-pane-auth] cancelled {} pending auth(s) for block {}",
            n,
            block_id.chars().take(7).collect::<String>(),
        );
    }
    ids
}

#[cfg(test)]
mod tests {
    use super::*;

    fn space(origin: &str) -> Space {
        Space { origin: origin.to_string(), realm: "staging".to_string(), is_proxy: false }
    }

    fn parked() -> Parked<u32> {
        let mut p = Parked(HashMap::new(), HashMap::new());
        assert!(p.insert("r1".into(), "block-1".into(), 1, 1));
        assert!(p.insert("r2".into(), "block-1".into(), 2, 2));
        assert!(p.insert("r3".into(), "block-2".into(), 3, 3));
        p
    }

    #[test]
    fn only_a_box_on_screen_for_the_same_site_in_the_same_pane_matches() {
        let mut p = parked();
        assert!(p.boxes(&["r2", "r3"], &space("https://a.example")).is_empty(), "nothing is shown yet");
        assert!(p.show("r1", space("https://a.example")));
        assert!(p.show("r3", space("https://a.example")));
        assert_eq!(p.boxes(&["r2"], &space("https://a.example")), [("r1".to_string(), "block-1".to_string())]);
        assert!(p.boxes(&["r2"], &space("https://b.example")).is_empty());
        assert!(p.boxes(&["r2"], &Space { realm: "other".to_string(), ..space("https://a.example") }).is_empty());
        assert!(p.boxes(&["r2"], &Space { is_proxy: true, ..space("https://a.example") }).is_empty());
        assert_eq!(p.shown("r3"), Some(("block-2".to_string(), space("https://a.example"))));
        assert_eq!(p.shown("r2"), None);
    }

    #[test]
    fn a_pane_that_loaded_another_page_keeps_its_new_box_for_the_person() {
        let mut p = parked();
        // The approved request went with the page it came from, and the new page asks the same site.
        assert_eq!(p.take_block("block-1").len(), 2);
        assert!(p.insert("r4".into(), "block-1".into(), 4, 4));
        assert!(p.show("r4", space("https://a.example")));
        assert!(p.boxes(&["r2"], &space("https://a.example")).is_empty());
    }

    #[test]
    fn a_pane_moving_on_takes_its_own_prompts_and_no_others() {
        let mut p = parked();
        let mut taken = p.take_block("block-1");
        taken.sort();
        assert_eq!(taken, [("r1".to_string(), 1), ("r2".to_string(), 2)]);
        assert_eq!(p.take("r3"), Some(3));
        assert!(!p.show("r1", space("https://a.example")), "a challenge that is gone is not shown");
    }

    #[test]
    fn a_pane_waits_until_its_last_question_has_ended() {
        let mut p = parked();
        assert_eq!(p.waiting("block-1"), (true, None));
        let before = Instant::now();
        assert_eq!(p.take("r1"), Some(1));
        let (open, ended) = p.waiting("block-1");
        assert!(open, "its other question still waits");
        assert!(ended.is_some_and(|at| at >= before));
        assert_eq!(p.take_block("block-1").len(), 1);
        assert!(!p.waiting("block-1").0);
        assert_eq!(p.waiting("block-2"), (true, None), "another pane's question is its own");
        assert_eq!(p.waiting("block-3"), (false, None));
    }

    #[test]
    fn a_timeout_takes_only_the_challenge_it_was_armed_for() {
        let mut p = parked();
        assert_eq!(p.take_epoch("r1", 2), None);
        assert_eq!(p.take_epoch("r1", 1), Some(1));
        assert!(!p.insert("r2".into(), "block-1".into(), 4, 4), "the id was held");
    }
}
