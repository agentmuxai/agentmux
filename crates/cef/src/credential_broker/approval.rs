// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Parked credential-approval registry.
//!
//! Mirrors [`crate::browser_pane::auth`]'s TTL/epoch/HashMap shape, but is
//! a distinct registry, not a shared one — the two have different
//! cleanup triggers (this one's entries die with the *question on screen*;
//! `browser_pane::auth`'s entries die with the *pane*), and a
//! forced-generic registry covering both would be worse than two small
//! ones. See `docs/status/majestic-painting-minsky` plan, "Why this
//! shape."
//!
//! One entry here represents one *decision* pending human input — not one
//! CEF auth challenge. Multiple simultaneous challenges for the same
//! `(identity_id, origin, realm, is_proxy)` protection space coalesce
//! into a single entry (and a single question): see
//! [`reserve_or_join`].
//!
//! The actual parked CEF `AuthCallback`s stay in `browser_pane::auth`,
//! keyed by the `request_id`s this module only stores by string — this
//! module never touches a CEF type directly, so it has no IO-thread
//! affinity concerns of its own.

use cef::ImplAuthCallback;
use parking_lot::Mutex;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::OnceLock;
use std::time::Duration;

/// One `browser_pane::auth` request riding this approval — its
/// `request_id` (to resolve/cancel the parked `AuthCallback` later) and
/// the `block_id` of the pane that raised it (so a pane closing
/// independently of the approval window can be un-joined without
/// disturbing siblings still waiting on the same approval).
struct AuthRequest {
    request_id: String,
    block_id: String,
}

/// One parked request handed back to a caller that now has to resolve it
/// itself — on the abandon path (window creation failed) or the
/// post-approval `Fill`-failed path. Carries `block_id` as well as
/// `request_id` because coalesced requests can come from **different
/// panes**: a fall-through prompt emitted with the wrong `block_id` would
/// render in a pane that never raised the challenge (reagent P2 / codex P2
/// on PR #2824).
pub struct ParkedRequest {
    pub request_id: String,
    pub block_id: String,
}

impl From<AuthRequest> for ParkedRequest {
    fn from(r: AuthRequest) -> Self {
        Self { request_id: r.request_id, block_id: r.block_id }
    }
}

struct Entry {
    identity_id: String,
    origin: String,
    /// `host`/`port` are components of the protection space, identical for
    /// every coalesced request. Stored because a fall-through emitted after
    /// the entry is taken (post-approval `Fill` failure) still has to
    /// reproduce the full `browser-pane-auth-required` payload, and by then
    /// the original challenge's locals are long gone.
    host: String,
    port: i32,
    realm: String,
    is_proxy: bool,
    /// `None` until the question is on screen. A pane panel stores
    /// `panel:<approval_id>` here.
    window_id: Option<String>,
    /// Set once the question's words are known. Until then a pane that
    /// joins has nothing to draw.
    ask_ready: bool,
    masked_username: String,
    first_use: bool,
    saved_site: Option<String>,
    auth_requests: Vec<AuthRequest>,
    epoch: u64,
}

/// One question a pane can draw. The password is not here.
#[derive(Clone, Debug)]
pub struct Panel {
    pub approval_id: String,
    pub origin: String,
    pub realm: String,
    pub is_proxy: bool,
    pub masked_username: String,
    pub first_use: bool,
    /// The login's own site, when this one is one of its other sites: the question names both.
    pub saved_site: Option<String>,
}

fn pending() -> &'static Mutex<HashMap<String, Entry>> {
    static CELL: OnceLock<Mutex<HashMap<String, Entry>>> = OnceLock::new();
    CELL.get_or_init(|| Mutex::new(HashMap::new()))
}

static NEXT_EPOCH: AtomicU64 = AtomicU64::new(0);

/// A single click, not manual multi-field entry — shorter than
/// `browser_pane::auth`'s 5-minute TTL, but still generous for a human to
/// actually notice and act on an approval prompt.
const PARKED_TTL: Duration = Duration::from_secs(60);

pub enum Reservation {
    /// Joined an already-pending approval for the same protection space —
    /// caller must NOT open a second approval subwindow. When the existing
    /// approval resolves, this request resolves with it.
    Joined,
    /// No existing approval for this protection space; caller now owns
    /// creating the subwindow and must call [`finalize_window`] with the
    /// resulting `window_id` once it exists (or [`abandon`] if window
    /// creation fails, so this one request can fall through to the normal
    /// prompt instead of hanging until TTL).
    New { approval_id: String },
}

/// Reserve (or join) a pending approval for `(identity_id, origin, realm,
/// is_proxy)`. Reservation happens BEFORE the subwindow actually exists —
/// opening a CEF window is itself async, and if a second challenge for the
/// same protection space arrived in that gap, it would otherwise miss the
/// yet-to-be-registered entry and open a redundant second window. Callers
/// must always resolve a `New` reservation via `finalize_window` or
/// `abandon`.
pub fn reserve_or_join(
    identity_id: &str,
    origin: &str,
    host: &str,
    port: i32,
    realm: &str,
    is_proxy: bool,
    request_id: String,
    block_id: String,
) -> Reservation {
    let mut g = pending().lock();
    if let Some(entry) = g.values_mut().find(|e| {
        e.identity_id == identity_id && e.origin == origin && e.realm == realm && e.is_proxy == is_proxy
    }) {
        entry.auth_requests.push(AuthRequest { request_id, block_id });
        return Reservation::Joined;
    }

    let approval_id = uuid::Uuid::new_v4().to_string();
    let epoch = NEXT_EPOCH.fetch_add(1, Ordering::Relaxed);
    g.insert(
        approval_id.clone(),
        Entry {
            identity_id: identity_id.to_string(),
            origin: origin.to_string(),
            host: host.to_string(),
            port,
            realm: realm.to_string(),
            is_proxy,
            window_id: None,
            ask_ready: false,
            masked_username: String::new(),
            first_use: false,
            saved_site: None,
            auth_requests: vec![AuthRequest { request_id, block_id }],
            epoch,
        },
    );
    arm_ttl(approval_id.clone(), epoch);
    Reservation::New { approval_id }
}

/// Record where the question is on screen (`window_id`, a pane panel's `panel:<approval_id>`).
/// Returns `false` when the approval was already gone (the pane closed or it timed out while the
/// question was being drawn), so **the caller must take the question down**. `#[must_use]` because
/// ignoring that answer leaves a question on screen that no answer reaches.
#[must_use]
pub fn finalize_window(approval_id: &str, window_id: String) -> bool {
    let mut g = pending().lock();
    if let Some(e) = g.get_mut(approval_id) {
        e.window_id = Some(window_id);
        true
    } else {
        tracing::warn!(
            "[credential-broker] finalize_window: approval {} no longer pending \
             (already resolved or timed out): taking the just-drawn question down",
            approval_id
        );
        false
    }
}

/// A resolved approval — every parked auth request that was riding it,
/// the window that should now be closed (its job is done), and the
/// protection-space fields the caller needs to make the `credential.Fill`
/// call on approve (this registry never holds the password itself — only
/// enough to ask srv for it once a human has said yes).
pub struct ResolvedApproval {
    pub identity_id: String,
    pub origin: String,
    pub host: String,
    pub port: i32,
    pub realm: String,
    pub is_proxy: bool,
    /// A first use is allow-once: the yes is not remembered.
    pub first_use: bool,
    /// Every parked request riding this approval, each with its own
    /// `block_id` — see [`ParkedRequest`]. Needed in full (not just the
    /// ids) because the post-approval `Fill`-failure path has to emit a
    /// per-pane fall-through prompt rather than cancelling.
    pub auth_requests: Vec<ParkedRequest>,
    pub window_id: Option<String>,
}

/// Take (remove) a pending approval, e.g. after the human clicks
/// Approve/Deny in the subwindow. `None` if it was already resolved or
/// timed out — the IPC handler treats that as "nothing to do, just close
/// the window."
pub fn take(approval_id: &str) -> Option<ResolvedApproval> {
    pending().lock().remove(approval_id).map(|e| ResolvedApproval {
        identity_id: e.identity_id,
        origin: e.origin,
        host: e.host,
        port: e.port,
        realm: e.realm,
        is_proxy: e.is_proxy,
        first_use: e.first_use,
        auth_requests: e.auth_requests.into_iter().map(Into::into).collect(),
        window_id: e.window_id,
    })
}

fn panel_of(approval_id: &str, e: &Entry) -> Panel {
    Panel {
        approval_id: approval_id.to_string(),
        origin: e.origin.clone(),
        realm: e.realm.clone(),
        is_proxy: e.is_proxy,
        masked_username: e.masked_username.clone(),
        first_use: e.first_use,
        saved_site: e.saved_site.clone(),
    }
}

/// The question's words are known. Returns the panel and every pane that
/// should draw it, or `None` when the reservation is already gone.
pub fn note_ask(approval_id: &str, masked_username: String, first_use: bool, saved_site: Option<String>) -> Option<(Panel, Vec<String>)> {
    let mut g = pending().lock();
    let e = g.get_mut(approval_id)?;
    e.masked_username = masked_username;
    e.first_use = first_use;
    e.saved_site = saved_site;
    e.ask_ready = true;
    let blocks = e.auth_requests.iter().map(|r| r.block_id.clone()).collect();
    Some((panel_of(approval_id, e), blocks))
}

/// The question `block_id` is riding, once its words are known.
pub fn panel_for_block(block_id: &str) -> Option<Panel> {
    let g = pending().lock();
    g.iter().find_map(|(id, e)| {
        (e.ask_ready && e.auth_requests.iter().any(|r| r.block_id == block_id)).then(|| panel_of(id, e))
    })
}

/// Every question `block_id` is riding.
pub fn panels_for_block(block_id: &str) -> Vec<Panel> {
    let g = pending().lock();
    g.iter().filter(|(_, e)| e.ask_ready && e.auth_requests.iter().any(|r| r.block_id == block_id)).map(|(id, e)| panel_of(id, e)).collect()
}

/// What one pane took off a question it was riding.
pub struct Left {
    pub approval_id: String,
    /// That pane's own requests.
    pub request_ids: Vec<String>,
    /// Set when no pane is left on the question, which is then gone.
    pub closed_window: Option<String>,
}

/// Take `block_id`'s requests off every pending approval `of` picks. A question other panes ride stays for them.
fn leave(block_id: &str, of: impl Fn(&Entry) -> bool) -> Vec<Left> {
    let mut left = Vec::new();
    pending().lock().retain(|approval_id, e| {
        if !of(e) || !e.auth_requests.iter().any(|r| r.block_id == block_id) {
            return true;
        }
        let (mine, others): (Vec<AuthRequest>, Vec<AuthRequest>) =
            std::mem::take(&mut e.auth_requests).into_iter().partition(|r| r.block_id == block_id);
        e.auth_requests = others;
        let keep = !e.auth_requests.is_empty();
        left.push(Left {
            approval_id: approval_id.clone(),
            request_ids: mine.into_iter().map(|r| r.request_id).collect(),
            closed_window: e.window_id.clone().filter(|_| !keep),
        });
        keep
    });
    left
}

/// The person answered the site's own box in `block_id`: that pane has nothing left to ask for this site and realm.
pub fn leave_for(block_id: &str, origin: &str, realm: &str, is_proxy: bool) -> Vec<Left> {
    leave(block_id, |e| e.origin == origin && e.realm == realm && e.is_proxy == is_proxy)
}

/// Pane `block_id` closed or went on to another page: it leaves every question.
pub fn leave_all(block_id: &str) -> Vec<Left> {
    leave(block_id, |_| true)
}

/// Abandon a `New` reservation whose window creation failed — removes the
/// entry outright (there's no window to ever finalize) and returns **every**
/// parked request so the caller can fall each through to the normal prompt.
///
/// Returns [`ParkedRequest`]s, not bare ids: by the time window creation
/// fails, other challenges may have coalesced onto this reservation from
/// *other panes*, and each needs a prompt addressed to its own `block_id`.
/// Dropping this return value (or using only the caller's own request) is
/// the bug this shape exists to prevent — the joined requests would sit
/// parked with no prompt until `browser_pane::auth`'s own TTL fired.
pub fn abandon(approval_id: &str) -> Vec<ParkedRequest> {
    pending()
        .lock()
        .remove(approval_id)
        .map(|e| e.auth_requests.into_iter().map(Into::into).collect())
        .unwrap_or_default()
}

/// Un-join `block_id`'s auth request(s) from whichever pending approval(s)
/// they're riding — called when a pane closes independently of the
/// approval window (e.g. one of two coalesced panes closes while the
/// human hasn't decided yet). If removing them empties an entry
/// entirely, that whole approval is cancelled too (nothing left to
/// resolve) and its `window_id` (if the subwindow already exists) is
/// returned so the caller can close it.
/// Returns **every** emptied approval's `window_id`, not just the first.
///
/// The earlier cut `break`'d on the first entry that emptied, which silently
/// skipped the rest (reagent P2 on PR #2824). One pane can legitimately ride
/// two simultaneous approvals for *different* protection spaces — a
/// proxy-auth and an origin-auth challenge from the same page is the obvious
/// case — and `HashMap` iteration order decides which one the `break` lands
/// on. The others kept a stale `AuthRequest` for an already-closed pane, and
/// their subwindows stayed open, until the 60s TTL swept them.
pub fn cancel_for_block(block_id: &str) -> Vec<String> {
    leave_all(block_id).into_iter().filter_map(|left| left.closed_window).collect()
}

/// Same rationale as `browser_pane::auth`'s own TTL timer — this can be
/// armed from CEF's IO thread (via `on_auth_credentials`'s spawned
/// orchestration task, which itself needed a handle to spawn from in the
/// first place), so a bare `tokio::spawn` is not guaranteed safe here
/// either. Shares the single runtime handle installed by
/// `super::set_runtime_handle` rather than keeping a second copy.
fn arm_ttl(approval_id: String, epoch: u64) {
    match super::runtime_handle() {
        Some(handle) => {
            handle.spawn(async move {
                tokio::time::sleep(PARKED_TTL).await;
                let expired: Option<Entry> = {
                    let mut g = pending().lock();
                    match g.get(&approval_id) {
                        Some(e) if e.epoch == epoch => g.remove(&approval_id),
                        _ => None,
                    }
                };
                if let Some(entry) = expired {
                    tracing::warn!(
                        "[credential-broker] approval {} timed out after {:?} — \
                         cancelling {} parked auth request(s)",
                        approval_id,
                        PARKED_TTL,
                        entry.auth_requests.len(),
                    );
                    for req in entry.auth_requests {
                        if let Some(cb) = crate::browser_pane::auth::take(&req.request_id) {
                            cb.cancel();
                        }
                    }
                    // Close the subwindow too. It used to be left for "the
                    // IPC decide-handler to close on the next interaction"
                    // — but that handler's `take` returns `None` for an
                    // already-expired approval and returns without closing
                    // anything, so a late Approve/Deny click did nothing
                    // and the window sat inert until closed by hand
                    // (reagent P2 on PR #2824). Routed through
                    // `super::close_approval_window` rather than calling
                    // `commands::window` here, so this registry keeps its
                    // design property of holding only `window_id` strings.
                    if let Some(window_id) = entry.window_id {
                        super::close_approval_window(&window_id);
                    }
                }
            });
        }
        None => {
            tracing::error!(
                "[credential-broker] tokio handle not installed; TTL timer skipped for \
                 approval {} — entry will leak if never resolved. Did main.rs call \
                 credential_broker::approval::set_runtime_handle?",
                approval_id
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // All tests mutate the same process-wide static registry — cargo runs
    // tests in a binary concurrently by default, so without serializing
    // them here two tests could interleave against the same HashMap and
    // produce flaky failures unrelated to the logic under test.
    static TEST_LOCK: Mutex<()> = Mutex::new(());

    fn drain() {
        pending().lock().clear();
    }

    #[test]
    fn reserve_creates_new_entry_for_first_request() {
        let _guard = TEST_LOCK.lock();
        drain();
        match reserve_or_join("id-a", "https://a", "host-a", 443, "realm", false, "req-1".into(), "block-1".into()) {
            Reservation::New { approval_id } => assert!(!approval_id.is_empty()),
            Reservation::Joined => panic!("expected New for first request"),
        }
        drain();
    }

    #[test]
    fn second_request_for_same_protection_space_joins() {
        let _guard = TEST_LOCK.lock();
        drain();
        let approval_id = match reserve_or_join("id-a", "https://a", "host-a", 443, "realm", false, "req-1".into(), "block-1".into())
        {
            Reservation::New { approval_id } => approval_id,
            Reservation::Joined => panic!("expected New for first request"),
        };
        match reserve_or_join("id-a", "https://a", "host-a", 443, "realm", false, "req-2".into(), "block-2".into()) {
            Reservation::Joined => {}
            Reservation::New { .. } => panic!("expected Joined for coalescing second request"),
        }
        let resolved = take(&approval_id).expect("entry should exist");
        assert_eq!(resolved.auth_requests.len(), 2);
        drain();
    }

    #[test]
    fn different_protection_spaces_do_not_coalesce() {
        let _guard = TEST_LOCK.lock();
        drain();
        reserve_or_join("id-a", "https://a", "host-a", 443, "realm", false, "req-1".into(), "block-1".into());
        match reserve_or_join("id-a", "https://b", "host-a", 443, "realm", false, "req-2".into(), "block-2".into()) {
            Reservation::New { .. } => {}
            Reservation::Joined => panic!("different origins must not coalesce"),
        }
        drain();
    }

    #[test]
    fn different_identities_do_not_coalesce_even_for_same_origin() {
        let _guard = TEST_LOCK.lock();
        drain();
        reserve_or_join("id-a", "https://a", "host-a", 443, "realm", false, "req-1".into(), "block-1".into());
        match reserve_or_join("id-b", "https://a", "host-a", 443, "realm", false, "req-2".into(), "block-2".into()) {
            Reservation::New { .. } => {}
            Reservation::Joined => panic!("different identities must not coalesce"),
        }
        drain();
    }

    #[test]
    fn take_removes_entry_and_returns_window_id() {
        let _guard = TEST_LOCK.lock();
        drain();
        let approval_id = match reserve_or_join("id-a", "https://a", "host-a", 443, "realm", false, "req-1".into(), "block-1".into())
        {
            Reservation::New { approval_id } => approval_id,
            Reservation::Joined => unreachable!(),
        };
        assert!(finalize_window(&approval_id, "win-1".into()));
        let resolved = take(&approval_id).expect("entry should exist");
        assert_eq!(resolved.window_id.as_deref(), Some("win-1"));
        assert!(take(&approval_id).is_none(), "take must remove the entry");
        drain();
    }

    #[test]
    fn cancel_for_block_unjoins_without_disturbing_sibling() {
        let _guard = TEST_LOCK.lock();
        drain();
        let approval_id = match reserve_or_join("id-a", "https://a", "host-a", 443, "realm", false, "req-1".into(), "block-1".into())
        {
            Reservation::New { approval_id } => approval_id,
            Reservation::Joined => unreachable!(),
        };
        reserve_or_join("id-a", "https://a", "host-a", 443, "realm", false, "req-2".into(), "block-2".into());
        let closed_window = cancel_for_block("block-1");
        assert!(closed_window.is_empty(), "sibling still pending — window must not close");
        let resolved = take(&approval_id).expect("entry should still exist for block-2's request");
        assert_eq!(
            resolved.auth_requests.iter().map(|r| r.request_id.as_str()).collect::<Vec<_>>(),
            vec!["req-2"],
        );
        drain();
    }

    #[test]
    fn cancel_for_block_closes_window_when_last_request_leaves() {
        let _guard = TEST_LOCK.lock();
        drain();
        let approval_id = match reserve_or_join("id-a", "https://a", "host-a", 443, "realm", false, "req-1".into(), "block-1".into())
        {
            Reservation::New { approval_id } => approval_id,
            Reservation::Joined => unreachable!(),
        };
        assert!(finalize_window(&approval_id, "win-1".into()));
        let closed_window = cancel_for_block("block-1");
        assert_eq!(closed_window, vec!["win-1".to_string()]);
        assert!(take(&approval_id).is_none());
        drain();
    }

    #[test]
    fn abandon_removes_entry_and_returns_request_ids() {
        let _guard = TEST_LOCK.lock();
        drain();
        let approval_id = match reserve_or_join("id-a", "https://a", "host-a", 443, "realm", false, "req-1".into(), "block-1".into())
        {
            Reservation::New { approval_id } => approval_id,
            Reservation::Joined => unreachable!(),
        };
        let parked = abandon(&approval_id);
        assert_eq!(
            parked.iter().map(|p| p.request_id.as_str()).collect::<Vec<_>>(),
            vec!["req-1"],
        );
        assert!(take(&approval_id).is_none());
        drain();
    }

    /// codex P2 / reagent P2 on PR #2824: `abandon` must hand back EVERY
    /// request riding the reservation, each with its own `block_id` — the
    /// window-creation-failure path falls them all through to the manual
    /// prompt, and coalesced challenges can come from different panes. The
    /// old signature returned bare request ids, so the caller had no way to
    /// address a joined request's prompt to the right pane even if it had
    /// used the return value (it discarded it, prompting only its own).
    #[test]
    fn abandon_returns_every_coalesced_request_with_its_own_block_id() {
        let _guard = TEST_LOCK.lock();
        drain();
        let approval_id =
            match reserve_or_join("id-a", "https://a", "host-a", 443, "realm", false, "req-1".into(), "block-1".into())
            {
                Reservation::New { approval_id } => approval_id,
                Reservation::Joined => unreachable!(),
            };
        // A second pane hits the same protection space while the window is
        // still being created.
        match reserve_or_join("id-a", "https://a", "host-a", 443, "realm", false, "req-2".into(), "block-2".into()) {
            Reservation::Joined => {}
            Reservation::New { .. } => unreachable!("same protection space must join"),
        }

        let parked = abandon(&approval_id);
        let pairs: Vec<(&str, &str)> =
            parked.iter().map(|p| (p.request_id.as_str(), p.block_id.as_str())).collect();
        assert_eq!(pairs, vec![("req-1", "block-1"), ("req-2", "block-2")]);
        assert!(take(&approval_id).is_none());
        drain();
    }

    /// The post-approval `Fill`-failure path re-emits the full
    /// `browser-pane-auth-required` payload, which needs `host`/`port` —
    /// by then the original challenge's locals are gone, so the entry has
    /// to have carried them (reagent P1 on PR #2824).
    #[test]
    fn take_carries_host_port_and_per_request_block_ids() {
        let _guard = TEST_LOCK.lock();
        drain();
        let approval_id =
            match reserve_or_join("id-a", "https://a", "host-a", 8443, "realm", false, "req-1".into(), "block-1".into())
            {
                Reservation::New { approval_id } => approval_id,
                Reservation::Joined => unreachable!(),
            };
        reserve_or_join("id-a", "https://a", "host-a", 8443, "realm", false, "req-2".into(), "block-2".into());

        let resolved = take(&approval_id).expect("approval still pending");
        assert_eq!(resolved.host, "host-a");
        assert_eq!(resolved.port, 8443);
        assert_eq!(resolved.origin, "https://a");
        assert_eq!(
            resolved.auth_requests.iter().map(|r| r.block_id.as_str()).collect::<Vec<_>>(),
            vec!["block-1", "block-2"],
        );
        drain();
    }

    /// reagent P2 on PR #2824: the old `cancel_for_block` `break`'d on the
    /// first entry that emptied, so a pane riding TWO approvals for different
    /// protection spaces (proxy-auth + origin-auth from the same page) left
    /// the second one's stale request registered — and its window open —
    /// until the 60s TTL swept it. Which one survived depended on HashMap
    /// iteration order, so this failed intermittently rather than never.
    #[test]
    fn cancel_for_block_empties_every_approval_the_block_was_riding() {
        let _guard = TEST_LOCK.lock();
        drain();

        let origin_approval = match reserve_or_join("id-a", "https://a", "host-a", 443, "realm", false, "req-1".into(), "block-1".into()) {
            Reservation::New { approval_id } => approval_id,
            Reservation::Joined => unreachable!("first request for this space"),
        };
        assert!(finalize_window(&origin_approval, "win-origin".into()));

        // Same block, DIFFERENT protection space (is_proxy) — a separate entry.
        let proxy_approval = match reserve_or_join("id-a", "https://a", "host-a", 443, "realm", true, "req-2".into(), "block-1".into()) {
            Reservation::New { approval_id } => approval_id,
            Reservation::Joined => unreachable!("different protection space must not coalesce"),
        };
        assert!(finalize_window(&proxy_approval, "win-proxy".into()));

        let mut closed = cancel_for_block("block-1");
        closed.sort();
        assert_eq!(
            closed,
            vec!["win-origin".to_string(), "win-proxy".to_string()],
            "both approvals emptied, so both windows must be returned for closing",
        );
        assert!(take(&origin_approval).is_none(), "origin approval must be gone");
        assert!(take(&proxy_approval).is_none(), "proxy approval must be gone");
        drain();
    }

    /// reagent P1 on PR #2824: no lock is held across `open_approval_window`,
    /// so the reservation can be cancelled in that gap. `finalize_window`
    /// must report that, or the caller leaves a window nothing will ever
    /// close — `cancel_for_window` can't match it, the decide-handler's
    /// `take` returns `None`, and the TTL entry is already gone.
    #[test]
    fn finalize_window_reports_a_reservation_that_vanished_during_the_gap() {
        let _guard = TEST_LOCK.lock();
        drain();

        let approval_id = match reserve_or_join("id-a", "https://a", "host-a", 443, "realm", false, "req-1".into(), "block-1".into()) {
            Reservation::New { approval_id } => approval_id,
            Reservation::Joined => unreachable!(),
        };
        // The pane closes while the subwindow is still being created.
        let closed = cancel_for_block("block-1");
        assert!(closed.is_empty(), "no window_id yet — nothing for the caller to close from here");

        assert!(
            !finalize_window(&approval_id, "win-orphan".into()),
            "the approval is gone, so the caller owns closing the window it just opened",
        );
        drain();
    }

    /// The ordinary path still reports success, so the caller doesn't close a
    /// window that is legitimately in use.
    #[test]
    fn finalize_window_reports_success_for_a_live_reservation() {
        let _guard = TEST_LOCK.lock();
        drain();
        let approval_id = match reserve_or_join("id-a", "https://a", "host-a", 443, "realm", false, "req-1".into(), "block-1".into()) {
            Reservation::New { approval_id } => approval_id,
            Reservation::Joined => unreachable!(),
        };
        assert!(finalize_window(&approval_id, "win-1".into()));
        assert_eq!(take(&approval_id).and_then(|r| r.window_id).as_deref(), Some("win-1"));
        drain();
    }

    #[test]
    fn an_answer_in_the_box_takes_the_question_for_that_pane_and_site_only() {
        let _guard = TEST_LOCK.lock();
        drain();
        reserve_or_join("id-a", "https://a", "host-a", 443, "realm", false, "req-1".into(), "block-1".into());
        assert!(leave_for("block-2", "https://a", "realm", false).is_empty());
        assert!(leave_for("block-1", "https://b", "realm", false).is_empty());
        assert!(leave_for("block-1", "https://a", "other", false).is_empty());
        assert!(leave_for("block-1", "https://a", "realm", true).is_empty());
        assert_eq!(leave_for("block-1", "https://a", "realm", false).len(), 1);
        assert!(leave_for("block-1", "https://a", "realm", false).is_empty(), "taken once");
        drain();
    }

    /// Two panes can ride one question. What the person types into one pane's box is for that pane only.
    #[test]
    fn an_answer_in_one_panes_box_leaves_the_other_pane_asking() {
        let _guard = TEST_LOCK.lock();
        drain();
        let approval_id = match reserve_or_join("id-a", "https://a", "host-a", 443, "realm", false, "req-1".into(), "block-1".into()) {
            Reservation::New { approval_id } => approval_id,
            Reservation::Joined => unreachable!(),
        };
        reserve_or_join("id-a", "https://a", "host-a", 443, "realm", false, "req-2".into(), "block-2".into());
        assert!(note_ask(&approval_id, "al***".into(), false, None).is_some());
        assert!(finalize_window(&approval_id, "win-1".into()));

        let left = leave_for("block-1", "https://a", "realm", false);
        assert_eq!(left.len(), 1);
        assert_eq!(left[0].approval_id, approval_id);
        assert_eq!(left[0].request_ids, vec!["req-1".to_string()], "only this pane's request takes the typed answer");
        assert!(left[0].closed_window.is_none(), "another pane still rides the question");
        assert!(panel_for_block("block-1").is_none());
        assert!(panel_for_block("block-2").is_some(), "the other pane's question stays up");

        let resolved = take(&approval_id).expect("still pending for the other pane");
        assert_eq!(resolved.auth_requests.iter().map(|r| r.request_id.as_str()).collect::<Vec<_>>(), vec!["req-2"]);
        drain();
    }

    #[test]
    fn the_last_pane_to_leave_closes_the_question() {
        let _guard = TEST_LOCK.lock();
        drain();
        let approval_id = match reserve_or_join("id-a", "https://a", "host-a", 443, "realm", false, "req-1".into(), "block-1".into()) {
            Reservation::New { approval_id } => approval_id,
            Reservation::Joined => unreachable!(),
        };
        reserve_or_join("id-a", "https://a", "host-a", 443, "realm", false, "req-2".into(), "block-2".into());
        assert!(finalize_window(&approval_id, "win-1".into()));
        assert!(leave_all("block-1")[0].closed_window.is_none());
        assert_eq!(leave_all("block-2")[0].closed_window.as_deref(), Some("win-1"));
        assert!(take(&approval_id).is_none());
        drain();
    }

    #[test]
    fn a_noted_ask_is_visible_to_its_pane_and_take_keeps_first_use() {
        let _guard = TEST_LOCK.lock();
        drain();
        let approval_id = match reserve_or_join("id-a", "https://pulse.example", "pulse.example", 443, "Secure Area", false, "req-1".into(), "block-1".into()) {
            Reservation::New { approval_id } => approval_id,
            Reservation::Joined => unreachable!(),
        };
        assert!(panel_for_block("block-1").is_none());
        let (panel, blocks) = note_ask(&approval_id, "al***".into(), true, None).expect("the reservation is live");
        assert_eq!(blocks, vec!["block-1".to_string()]);
        assert!(panel.first_use);
        assert_eq!(panel.origin, "https://pulse.example");
        reserve_or_join("id-a", "https://pulse.example", "pulse.example", 443, "Secure Area", false, "req-2".into(), "block-2".into());
        let joined = panel_for_block("block-2").expect("a joiner sees the question");
        assert_eq!(joined.approval_id, panel.approval_id);
        assert_eq!(panels_for_block("block-1").len(), 1);
        assert!(take(&approval_id).expect("still pending").first_use);
        drain();
    }
}
