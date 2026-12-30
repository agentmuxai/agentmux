// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Pane-specific CEF callback bodies.
//!
//! Extracted from `client.rs` in Phase 4 of the modularization split
//! (see `docs/specs/SPEC_BROWSER_PANE_MODULARIZATION.md` §6). `AgentMuxHandler`
//! still owns the CEF callback plumbing; this module holds the pane-branch
//! bodies so pane-specific logic lives in one place instead of threaded
//! through `if self.is_browser_pane` branches in `client.rs`.
//!
//! Notable: this is where `install_browser_pane_subclass` actually gets wired
//! in. Before this phase the function existed in `browser_pane::hwnd` but had zero
//! callers (see `SPEC_BROWSER_PANE_LIFECYCLE.md` §5 race #5). Now
//! `on_after_created_browser_pane` and `on_load_end_browser_pane` both reinstall the focus
//! subclass — required because Chromium recreates the
//! `Chrome_RenderWidgetHostHWND` child on every navigation, stranding the
//! old subclass on a destroyed HWND.

use crate::browser_pane::identity::address_for_log;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use cef::*;

use crate::state::AppState;

/// How long a browser pane's top-level navigation may sit in CEF's real
/// "still loading" state before we give up on it ourselves and show a
/// synthetic `ERR_CONNECTION_TIMED_OUT` page. Chromium's actual TCP
/// connect-timeout ceiling (`net::TransportConnectJob::ConnectionTimeout()`)
/// is 4 minutes — the SAME code Chrome itself runs, so there is no CEF
/// setting that makes "our" timeout longer than Chrome's; they share it.
/// This is a deliberate product choice to bound a floating pane's UX well
/// below that ceiling instead of leaving it blank for up to 4 minutes on a
/// silently-dropped connection.
const PANE_LOAD_WATCHDOG_TIMEOUT_MS: i64 = 20_000;

/// Monotonic arm counter for the pane load watchdog — mirrors
/// `client::navigation`'s `PAINT_GATE_NEXT_EPOCH` pattern. Each arm
/// (navigation start) gets a fresh epoch; the delayed watchdog task captures
/// it and only fires if it's still current when the deadline elapses, so a
/// navigation that finishes — or a NEW navigation that starts — before the
/// deadline can't have a stale watchdog fire over unrelated content.
static PANE_LOAD_WATCHDOG_NEXT_EPOCH: AtomicU64 = AtomicU64::new(0);

wrap_task! {
    struct PaneLoadWatchdogTask {
        state: Arc<AppState>,
        block_id: String,
        epoch: u64,
    }
    impl Task { fn execute(&self) {
        fire_pane_load_watchdog(&self.state, &self.block_id, self.epoch);
    }}
}

/// Arm a FRESH pane load watchdog — new epoch, new `PANE_LOAD_WATCHDOG_TIMEOUT_MS`
/// deadline — for a main-frame browser-pane navigation that's about to
/// start. Called from `client::lifecycle::on_before_browse` for a genuinely
/// new navigation (`is_redirect == 0`), NOT from the loading-state-change
/// handler — `on_before_browse` hands us the navigation's own target URL via
/// CEF's `Request` object, which is the only reliable source for "what is
/// this navigation actually trying to reach." (`Frame::url()` reflects the
/// last COMMITTED document; for a navigation that's still pending — and a
/// watchdog exists purely to handle the case where a navigation stays
/// pending forever — that's still the PREVIOUS page.) `url` is stored
/// alongside the arm so `fire_pane_load_watchdog` never has to re-derive it.
///
/// A redirect hop of an ALREADY-armed navigation must NOT call this — see
/// `update_pane_load_watchdog_url` for why.
///
/// A navigation whose `method` has no limit (`load_wait::has_limit`) only ends the limit of the load it replaces.
pub(crate) fn arm_pane_load_watchdog(state: &Arc<AppState>, block_id: &str, browser: Browser, url: String, method: &str) {
    // A fresh navigation of the pane starts here too: its timing (browser_pane::open_timing).
    crate::browser_pane::open_timing::begin_navigation(block_id);
    if !crate::browser_pane::load_wait::has_limit(method) {
        state.browser_pane_load_watchdog.lock().remove(block_id);
        return;
    }
    let epoch = PANE_LOAD_WATCHDOG_NEXT_EPOCH.fetch_add(1, Ordering::Relaxed);
    state
        .browser_pane_load_watchdog
        .lock()
        .insert(block_id.to_string(), (Instant::now(), epoch, browser, url));
    let mut task = PaneLoadWatchdogTask::new(state.clone(), block_id.to_string(), epoch);
    post_delayed_task(ThreadId::UI, Some(&mut task), PANE_LOAD_WATCHDOG_TIMEOUT_MS);
}

/// Update the STORED target URL for an already-armed watchdog, without
/// touching its epoch or deadline. Called from `on_before_browse` for
/// REDIRECT hops (`is_redirect != 0`) of a navigation that's already armed.
///
/// Calling `arm_pane_load_watchdog` instead (an earlier version of this fix
/// did) hands out a fresh `PANE_LOAD_WATCHDOG_TIMEOUT_MS` deadline on EVERY
/// hop of a redirect chain, so a site that redirects a handful of times
/// before its final hop hangs could push the actual wait arbitrarily far
/// past the intended 20s bound before the watchdog ever fires — defeating
/// its whole purpose (reagentx P1 on PR #2593). The error page should still
/// report the LATEST hop being attempted if the watchdog does eventually
/// fire, though, so the URL itself is still updated — just not the timer.
///
/// No-ops if nothing is currently armed for `block_id` — e.g. a redirect
/// notification arriving after the watchdog already fired/disarmed. Whichever
/// of those already ran owns the outcome; there's nothing to update.
pub(crate) fn update_pane_load_watchdog_url(state: &Arc<AppState>, block_id: &str, url: String) {
    if let Some(entry) = state.browser_pane_load_watchdog.lock().get_mut(block_id) {
        entry.3 = url;
    }
}

/// Runs on the CEF UI thread when a pane's load-watchdog deadline elapses.
/// No-ops if the navigation already finished (disarmed by
/// `on_loading_state_change_browser_pane`) or a newer navigation re-armed
/// the same pane (epoch mismatch) — both mean this specific timeout is
/// stale and must not act. A load that waits on a sign-in question, or had one
/// answered within the timeout, is looked at again later (`load_wait`).
fn fire_pane_load_watchdog(state: &Arc<AppState>, block_id: &str, epoch: u64) {
    let entry = state.browser_pane_load_watchdog.lock().remove(block_id);
    let Some((armed_at, armed_epoch, browser, target_url)) = entry else { return };
    if armed_epoch != epoch {
        // A newer navigation re-armed this pane after this timeout was
        // scheduled — put the newer entry back (we shouldn't have taken it)
        // and let its OWN watchdog, or normal load completion, own the
        // outcome instead of forcing a timeout over content that isn't even
        // the navigation this timeout was scheduled for.
        state
            .browser_pane_load_watchdog
            .lock()
            .insert(block_id.to_string(), (armed_at, armed_epoch, browser, target_url));
        return;
    }
    let timeout = Duration::from_millis(PANE_LOAD_WATCHDOG_TIMEOUT_MS as u64);
    let question = crate::browser_pane::auth::waiting(block_id);
    if let Some(left) = crate::browser_pane::load_wait::time_left(Instant::now(), armed_at, timeout, question) {
        state
            .browser_pane_load_watchdog
            .lock()
            .insert(block_id.to_string(), (armed_at, armed_epoch, browser, target_url));
        let mut task = PaneLoadWatchdogTask::new(state.clone(), block_id.to_string(), epoch);
        // Rounded up, so the task does not come back a fraction of a millisecond early.
        post_delayed_task(ThreadId::UI, Some(&mut task), left.as_millis() as i64 + 1);
        return;
    }
    let Some(mut frame) = browser.main_frame() else { return };
    tracing::warn!(
        "[pane-load-watchdog] navigation still loading after {}ms, forcing timeout: block_id={} url={:?}",
        PANE_LOAD_WATCHDOG_TIMEOUT_MS,
        block_id,
        address_for_log(&block_id, &target_url),
    );
    crate::browser_pane::trace::pane_trace(
        block_id,
        "load-watchdog-timeout",
        &format!("url={} after {}ms", address_for_log(&block_id, &target_url), PANE_LOAD_WATCHDOG_TIMEOUT_MS),
    );
    crate::client::navigation::show_load_error_page(
        &mut frame,
        &target_url,
        sys::cef_errorcode_t::ERR_CONNECTION_TIMED_OUT as i32,
        "ERR_CONNECTION_TIMED_OUT",
        true,
    );
}

/// Set (or clear) the main-frame-loading tracker for `block_id` and, if the
/// tracked state actually changed, emit a `browser-pane-nav-state` event
/// carrying the corrected `is_loading` for the frontend spinner.
///
/// `url` is supplied by the caller rather than re-derived here — but,
/// unlike `arm_pane_load_watchdog`'s `url` (which deliberately wants the
/// navigation's own PENDING request target), every caller here should pass
/// the frame's CURRENT/already-committed URL, never a pending target. Every
/// `browser-pane-nav-state` event's `url` field unconditionally drives the
/// frontend's `UrlConfirmed` dispatch (`browser-model.ts`), regardless of
/// this event's actual purpose being only the loading-spinner signal — an
/// earlier version of `on_before_browse`'s call site passed the pending
/// target here, which jumped the address bar to where a navigation was
/// headed before it committed, and got the bar stuck on a redirect chain's
/// first hop for the whole chain (reagent P2 on PR #2642). Passing the
/// current URL instead keeps the bar on the page shown —
/// `on_load_end_browser_pane`/`on_load_error` pass the frame's committed or
/// failed URL, and `on_before_browse` the page still on screen.
///
/// No epoch/generation guard is needed for the `false` case (unlike
/// `browser_pane_load_watchdog`'s epoch): a `false` call only ever
/// originates from `on_load_end_browser_pane` or a main-frame `on_load_error`
/// that already survived the `ERR_ABORTED` filter — i.e. a navigation that
/// was genuinely superseded by a newer one is reported as `ERR_ABORTED` and
/// filtered out before reaching this function, so a real (non-aborted)
/// completion/error for `block_id` can't race a newer navigation that's
/// already `true` in the tracker. The `true` case DOES need the
/// owning-label check below — see `resolve_pane_label`'s doc comment and
/// `browser_pane_main_frame_loading`'s own doc comment on `AppState` for
/// why (cross-window redock, reagent P1 on PR #2642).
///
/// See `docs/specs/SPEC_BROWSER_PANE_LOADING_INDICATOR_FLICKER_2026_08_17.md`
/// layer 1.
pub(crate) fn set_pane_main_frame_loading(
    state: &Arc<AppState>,
    block_id: &str,
    browser: &Browser,
    url: &str,
    loading: bool,
) {
    let changed = {
        let mut map = state.browser_pane_main_frame_loading.lock();
        if loading {
            // Record which LABEL owns this loading episode — a fresh
            // navigation (this pane's first load, a reload, back/forward,
            // or a redock's brand-new browser instance's first load) always
            // gets ITS OWN label recorded here, so it's always treated as
            // "changed" (and emits) even if a stale entry for the same
            // block_id was left behind by a not-yet-cleaned-up predecessor.
            // A redirect hop of an already-loading navigation (same
            // browser, same label) leaves the owner unchanged: the same
            // loading episode, so there is no state to tell.
            let owner = resolve_pane_label(state, browser).unwrap_or_default();
            map.insert(block_id.to_string(), owner.clone())
                .as_deref()
                != Some(owner.as_str())
        } else {
            map.remove(block_id).is_some()
        }
    };
    if !changed {
        // A navigation that starts while another is loading: the bar may hold the address just typed, so say again
        // which page is on screen. Otherwise the state is as it was, and there is nothing to tell.
        if loading {
            emit_address(state, block_id, url);
        }
        return;
    }
    tracing::info!(
        "[browser-pane:diag][{}] main-frame-loading={} url={:?}",
        block_id.chars().take(7).collect::<String>(),
        loading,
        address_for_log(&block_id, &url),
    );
    crate::events::emit_browser_pane_event(
        state,
        block_id,
        "browser-pane-nav-state",
        &serde_json::json!({
            "block_id": block_id,
            "url": url,
            "is_loading": loading,
        }),
    );
}

/// Tell pane `block_id`'s address bar which page it shows, and nothing else: the loading state and back/forward come
/// from their own callbacks.
fn emit_address(state: &Arc<AppState>, block_id: &str, url: &str) {
    let block_id_short: String = block_id.chars().take(7).collect();
    tracing::debug!("[browser-pane:diag][{}] emit-nav-state url={:?} url_only=true", block_id_short, address_for_log(&block_id, url));
    crate::events::emit_browser_pane_event(state, block_id, "browser-pane-nav-state", &serde_json::json!({ "block_id": block_id, "url": url, "url_only": true }));
}

/// A pane's main frame shows another address: a page just shown, or a move within one. The bar follows now rather than
/// when the load ends.
pub(crate) fn on_address_change_browser_pane(state: &Arc<AppState>, browser: &Browser) {
    if let Some(block_id) = resolve_pane_block_id(state, browser) {
        emit_address(state, &block_id, &main_frame_url(browser));
    }
}

/// Current value of the main-frame-loading tracker for `block_id`. Read by
/// `on_loading_state_change_browser_pane` so its own emitted `is_loading`
/// field (that event also legitimately carries `can_go_back`/
/// `can_go_forward`, so it can't simply stop emitting `is_loading`
/// altogether) reflects this corrected, main-frame-scoped signal instead of
/// forwarding CEF's raw frame-blind parameter a second time.
pub(crate) fn is_pane_main_frame_loading(state: &Arc<AppState>, block_id: &str) -> bool {
    state.browser_pane_main_frame_loading.lock().contains_key(block_id)
}

/// Resolve the full pane LABEL (`browser-pane-<block_id>-<seq>`) for a
/// browser — same lookup as `resolve_pane_block_id` below, but keeps the
/// `-<seq>` suffix instead of stripping it. The suffix is what makes this
/// useful: it uniquely identifies THIS specific browser INSTANCE, whereas
/// `block_id` alone is shared across a close+recreate (redock reuses the
/// same block_id under a fresh label with a bumped seq). Used by
/// `set_pane_main_frame_loading` to record which instance owns a loading
/// episode, so `on_before_close_browser_pane`'s cleanup can tell whether
/// it's still the owner before removing the entry.
pub(crate) fn resolve_pane_label(state: &Arc<AppState>, browser: &Browser) -> Option<String> {
    state
        .list_browsers()
        .into_iter()
        .find(|(_k, b)| {
            let b_clone = b.clone();
            let mut browser_clone: cef::Browser = browser.clone();
            b_clone.is_same(Some(&mut browser_clone)) != 0
        })
        .map(|(label, _)| label)
}

/// Called from `AgentMuxHandler::on_after_created` when the browser being
/// registered is a pane (label prefix `browser-pane-*`).
///
/// Responsibilities:
/// 1. Raise the pane's outer HWND to the top of its parent's Z-order so
///    mouse-wheel events reach the pane renderer rather than main's.
/// 2. Subclass the pane's HWND tree so clicks and focus reach the input owner
///    (`crate::input_owner`), and tell it the pane is live.
pub fn on_after_created_browser_pane(state: &Arc<AppState>, browser: &Browser) {
    let views = browser_is_views_pane(state, browser);
    #[cfg(target_os = "windows")]
    if !views && end_if_unwanted(state, browser) {
        return;
    }
    #[cfg(target_os = "windows")]
    if !views {
        if let Some(host) = browser.host() {
            let wh = host.window_handle();
            if !wh.0.is_null() {
                let hwnd = wh.0 as *mut std::ffi::c_void;

                // Z-order: bring pane above main's widget.
                unsafe {
                    windows_sys::Win32::UI::WindowsAndMessaging::SetWindowPos(
                        hwnd as _,
                        std::ptr::null_mut(), // HWND_TOP
                        0, 0, 0, 0,
                        0x0001 | 0x0002 | 0x0010, // SWP_NOSIZE | SWP_NOMOVE | SWP_NOACTIVATE
                    );
                }
                tracing::info!("[pane-zorder] raised pane to top of Z-order");

                // Subclass the pane HWND + its descendants so clicks and
                // focus reach the input owner. The state
                // and block_id let the subclass emit `browser-pane-clicked`
                // directly on WM_LBUTTONDOWN without relying on CEF focus
                // callbacks (which don't fire for clicks inside an already-
                // focused pane).
                let block_id = resolve_pane_block_id(state, browser).unwrap_or_default();
                unsafe {
                    crate::browser_pane::hwnd::install_browser_pane_subclass(
                        hwnd,
                        state.clone(),
                        block_id.clone(),
                    );
                }
                crate::input_owner::windows::pane_live(state, &block_id);

                // A pane made while something covers its window (the window-tab switch cover) is born shown at its
                // rect, above the app page, and the clip that went up before it existed never reached it: cut it
                // here, from the overlays its window last sent (task #50045). The window label is read out before the
                // clip work, which locks the same host state (the reducer mutex is not reentrant).
                if let Some(label) = resolve_pane_label_and_block(state, browser).map(|(label, _)| label) {
                    let window_label = state.host_state.lock().window_label_of_pane(&label);
                    if let Some(window_label) = window_label {
                        crate::browser_panes::apply_published_overlays(state, &window_label);
                    }
                }
            }
        }
    }
    // The pane's isolated world: the sign-in listener, and off Windows the mouse
    // side buttons (no window procedure to take them in).
    crate::browser_pane::side_button_cdp::install(state, browser);
    crate::browser_pane::client_hints::install(state, browser);
    crate::browser_pane::signin_notice::password_manager_off(browser);
    if views {
        // CEF's on_after_created fires from inside add_overlay_view
        // (when the BrowserView is added to the widget hierarchy) and gives
        // focus to the new pane browser. creation_views::create_browser_pane_view
        // immediately returns focus to the main window after add_overlay_view
        // returns — this callback is an additional safety net for any navigation-
        // driven focus steals that bypass that initial return (e.g. cross-origin
        // redirects that recreate the renderer, hitting on_after_created again).
        //
        // Only refocus if we can identify the parent window; don't do a blanket
        // "focus main" that would disrupt multi-window setups.
        if let Some(block_id) = resolve_pane_block_id(state, browser) {
            let parent_window_label = state
                .browser_pane_overlays
                .lock()
                .iter()
                .find(|(lbl, _)| crate::browser_pane::label::is_pane_label_of(lbl, &block_id))
                .map(|(_, (win_lbl, _))| win_lbl.clone());

            if let Some(win_label) = parent_window_label {
                if let Some(main_browser) = state.get_browser(&win_label) {
                    if let Some(host) = main_browser.host() {
                        host.set_focus(1);
                        tracing::info!(
                            block_id = %block_id, window_label = %win_label,
                            "[browser-pane] macOS/Linux on_after_created: returned focus to main window"
                        );
                    }
                }
            }
            // Linux: the pane can take focus now; a selection waiting for it is
            // applied. macOS waits for its overlay window (SetPaneBoundsViewsTask).
            #[cfg(not(target_os = "macos"))]
            crate::input_owner::views::pane_live(state, &block_id);
        }
    }
}

/// A pane that closed, or was made again, while CEF was making this browser: its window is destroyed (once CEF's
/// creation has returned), which ends the browser. True when it was such a pane's.
#[cfg(target_os = "windows")]
fn end_if_unwanted(state: &Arc<AppState>, browser: &Browser) -> bool {
    let Some((label, block_id)) = resolve_pane_label_and_block(state, browser) else {
        return false;
    };
    if state.live_browser_pane_label(&block_id).as_deref() == Some(label.as_str()) {
        return false;
    }
    tracing::info!(block_id = %block_id, label = %label, "[browser-pane] registered after its pane closed; ending it");
    crate::browser_panes::destroy_window_of(&label);
    true
}

/// Called from `AgentMuxHandler::on_before_close` after the browser has
/// been removed from `state.browsers` and the label has been identified
/// as a pane label (prefix `browser-pane-*`).
///
/// On Linux/macOS, runs the deferred `OverlayController::destroy()` for
/// any controller that `detach_browser_pane_view` stashed — see the long
/// comment on `state.pending_overlay_destroy` for why destroy can't run
/// synchronously with the close request. Drains the reducer entry next so
/// a re-create with the same block_id gets a fresh Live state. Idempotent
/// — if the explicit `close()` path already drained the reducer, the
/// drain is a no-op; if no controller was stashed (Windows or already
/// destroyed), the destroy step is a no-op.
pub fn on_before_close_browser_pane(state: &Arc<AppState>, label: &str, browser_id: i32) {
    // Its hidden mark (hibernation closes hidden panes, so these would pile up).
    crate::browser_panes::bounds::forget_hidden(browser_id);
    // The close it was marked for is done.
    crate::browser_pane::leaving::forget(browser_id);
    // A page it was still waiting for never comes.
    crate::credential_broker::challenge_kind::load_ended(browser_id);

    // Step 1 (Linux/macOS): destroy the deferred OverlayController.
    // Safe now because the Browser is fully torn down and Chromium has
    // drained any queued tasks holding `WeakPtr<View>` to its BrowserView.
    {
        let stashed = state.pending_overlay_destroy.lock().remove(label);
        if let Some((_, controller)) = stashed {
            controller.destroy();
            tracing::info!(
                label = %label,
                "[browser-pane] views: deferred OverlayController destroyed at on_before_close"
            );
        }
    }

    // Step 2: drain the reducer's pane entry (idempotent).
    state.browser_panes.drain_closed_label(state, label);

    let block_id = crate::browser_pane::label::pane_block_id(label);

    // Cross-platform: drop the stashed context-menu frame
    // (SPEC_BROWSER_PANE_UNIFIED_CONTEXT_MENU_2026_08_15.md) — also holds a
    // cloned `Frame` that must not outlive the closing browser.
    if let Some(block_id) = block_id {
        state.browser_pane_context_menu_frame.lock().remove(block_id);
        // Drop the main-frame-loading tracker entry too — otherwise a pane
        // closed mid-navigation leaves a stale entry behind. ONLY if we're
        // still the recorded OWNER (see `browser_pane_main_frame_loading`'s
        // doc comment on `AppState`): on a cross-window redock, the target
        // window's `close()` synchronously replays the deferred create — a
        // NEW browser, same block_id, a fresh label — well before THIS
        // (possibly much-delayed) async CEF close callback runs. An
        // unconditional remove here would delete the NEW pane's legitimate
        // entry out from under it, reporting `is_loading:false` while the
        // redocked page is still genuinely loading (reagent P1 on PR #2642).
        {
            let mut map = state.browser_pane_main_frame_loading.lock();
            if map.get(block_id).map(String::as_str) == Some(label) {
                map.remove(block_id);
            }
        }
        // The icon list is dropped by the browser that reported it, whether or not its page had finished loading (the
        // loading entry above is gone by then); a replacement browser's own list stays.
        {
            let mut map = state.browser_pane_favicons.lock();
            if map.get(block_id).map(|(owner, _, _)| owner.as_str()) == Some(label) {
                map.remove(block_id);
            }
        }

        // If this pane closes mid-navigation, its load watchdog is still
        // armed holding a cloned `Browser`. Without this removal,
        // `fire_pane_load_watchdog` fires up to PANE_LOAD_WATCHDOG_TIMEOUT_MS
        // later and calls `main_frame()`/`load_url()` on a browser that's
        // already torn down (reagentx P1 on PR #2593).
        if state.browser_pane_load_watchdog.lock().remove(block_id).is_some() {
            tracing::debug!(
                block_id = %block_id,
                "[pane-load-watchdog] pane closed mid-navigation, watchdog disarmed"
            );
        }
    }

    // Windows only:
    //   1. Restore WndProcs for all subclassed HWNDs (must run first, before
    //      remove_contexts_for_block wipes the outer-HWND lookup).
    //   2. Wipe BROWSER_PANE_HWND_CONTEXT entries for the block.
    #[cfg(target_os = "windows")]
    {
        if let Some(block_id) = block_id {
            crate::browser_pane::hwnd::uninstall_pane_subclass_for_block(block_id);
            crate::browser_pane::hwnd::remove_contexts_for_block(block_id);
        }
    }
}

/// Called from `AgentMuxHandler::on_load_start` for a browser pane's MAIN
/// frame only (caller already filtered on `frame.is_main()`), i.e. the
/// moment a navigation actually COMMITS and starts loading its content —
/// disarms the pane-load-watchdog right here, rather than waiting for
/// `on_loading_state_change_browser_pane`'s `!is_loading` (which waits for
/// EVERY subresource too). Once the target document has committed, the
/// watchdog's whole purpose — catching a navigation that never resolves,
/// leaving the pane blank — no longer applies: the user is now looking at
/// real, committed content, even if a slow image/script/iframe keeps CEF's
/// `is_loading` true past the 20s deadline. Firing the watchdog after this
/// point would replace an already-successfully-loaded page with a synthetic
/// `ERR_CONNECTION_TIMED_OUT` (reagentx P1 on PR #2593, second pass; also
/// flagged inline by Codex on the same PR).
///
/// No-ops if nothing is armed for this block_id — e.g. a client-side (SPA)
/// route change, which doesn't re-arm the watchdog in the first place
/// (`arm_pane_load_watchdog` is only called from `on_before_browse` for a
/// genuine top-level navigation), or a commit arriving after the watchdog
/// already fired/disarmed via some other path.
pub fn on_load_start_browser_pane(state: &Arc<AppState>, browser: &Browser) {
    crate::credential_broker::challenge_kind::document_started(browser.identifier());
    if let Some(block_id) = resolve_pane_block_id(state, browser) {
        crate::browser_pane::open_timing::mark(&block_id, crate::browser_pane::open_timing::Phase::Committed);
        crate::browser_api::last_input::new_document(&block_id);
        if state.browser_pane_load_watchdog.lock().remove(&block_id).is_some() {
            crate::browser_pane::trace::pane_trace(
                &block_id,
                "load-watchdog-disarmed",
                "main frame committed — target document has content, watchdog no longer needed",
            );
        }
    }
}

/// Called from `AgentMuxHandler::on_load_end` when `is_browser_pane` is true.
///
/// Chromium creates a fresh `Chrome_RenderWidgetHostHWND` on every
/// navigation. The subclass installed at `on_after_created` is on the
/// OLD widget HWND, which was destroyed during navigation — so without
/// reinstalling here, clicks and focus in the new page don't reach the
/// window's input owner (`crate::input_owner`).
///
/// Does NOT force focus anywhere: the input owner decides whether focus the
/// page took stays (CEF's `on_got_focus` reports it too).
pub fn on_load_end_browser_pane(state: &Arc<AppState>, browser: &Browser, http_status: i32) {
    tracing::info!("[pane-load-end] pane page loaded; reinstalling focus subclass");
    let pane_block_id = resolve_pane_block_id(state, browser);
    if let Some(block_id) = &pane_block_id {
        let url = main_frame_url(browser);
        crate::browser_pane::trace::pane_trace(block_id, "load-end", &format!("url={}", address_for_log(&block_id, &url)));
        crate::browser_pane::open_timing::loaded(block_id, if browser_is_views_pane(state, browser) { "views" } else { "hwnd" });

        // Main-frame load actually finished — clear the loading-spinner
        // tracker (layer 1, SPEC_BROWSER_PANE_LOADING_INDICATOR_FLICKER_2026_08_17.md).
        // `on_load_end_browser_pane` is only ever called for the main frame
        // (filtered at the `client::navigation::on_load_end` call site).
        set_pane_main_frame_loading(state, block_id, browser, &url, false);

        crate::credential_broker::page_loaded(block_id, &url, http_status);
        crate::browser_pane::identity::flush_profile_of_block(block_id);
    }

    #[cfg(target_os = "windows")]
    if !browser_is_views_pane(state, browser) {
        if let Some(host) = browser.host() {
            let wh = host.window_handle();
            if !wh.0.is_null() {
                let block_id = pane_block_id.clone().unwrap_or_default();
                unsafe {
                    crate::browser_pane::hwnd::install_browser_pane_subclass(
                        wh.0 as *mut std::ffi::c_void,
                        state.clone(),
                        block_id,
                    );
                }
            }
        }
    }

    // Again at load end, for an address that changed without the address callback. `can_go_back` / `can_go_forward`
    // are not read here: `on_load_end` can fire before the history entry is committed, so they come from
    // `on_loading_state_change_browser_pane`.
    if let Some(block_id) = pane_block_id {
        emit_address(state, &block_id, &main_frame_url(browser));
    } else {
        tracing::warn!("[pane-load-end] couldn't resolve block_id for nav-state emit");
    }

    #[cfg(not(target_os = "windows"))]
    {
        let _ = browser;
    }
}

/// Pane-specific `on_loading_state_change` body. Called from
/// `AgentMuxHandler::on_loading_state_change` when `is_browser_pane == true`.
///
/// CEF invokes `on_loading_state_change` whenever the navigation controller's
/// history state changes — navigation start, navigation commit, and after
/// back/forward. `can_go_back` / `can_go_forward` are provided as direct
/// parameters (not queried after the fact), so they're guaranteed to reflect
/// the real committed state rather than the pre-commit race window — those
/// are legitimately browser-level (not frame-specific) and still forwarded
/// verbatim.
///
/// `is_loading`, by contrast, is CEF's aggregate loading state across the
/// WHOLE frame tree (this callback carries no frame parameter at all — it
/// structurally can't distinguish which frame's load it's reporting), so a
/// sub-frame/subresource load (an ad iframe, a chat widget, an analytics
/// beacon) can flip it long after the main document is done — the loading
/// spinner used to trust it directly, which produced repeated
/// show/hide/show flicker (see
/// `docs/specs/SPEC_BROWSER_PANE_LOADING_INDICATOR_FLICKER_2026_08_17.md`
/// cause 1; supersedes SPEC_BROWSER_PANE_LOADING_BRAIN_INDICATOR_2026_07_11.md
/// §4.1's "forwarded verbatim" design, which never investigated sub-frame
/// aggregation). The EMITTED `is_loading` field now instead reads
/// `is_pane_main_frame_loading` — the dedicated, main-frame-only tracker
/// maintained by `set_pane_main_frame_loading` from `on_before_browse` /
/// `on_load_end_browser_pane` / a main-frame `on_load_error`. The raw
/// parameter is still used for the watchdog disarm below, unchanged — that
/// behavior isn't part of this fix.
pub fn on_loading_state_change_browser_pane(
    state: &Arc<AppState>,
    browser: &Browser,
    is_loading: bool,
    can_go_back: bool,
    can_go_forward: bool,
) {
    if !is_loading {
        crate::credential_broker::challenge_kind::load_ended(browser.identifier());
    }
    if let Some(block_id) = resolve_pane_block_id(state, browser) {
        if !is_loading {
            // Navigation settled — either it committed normally or CEF's own
            // `on_load_error` already showed a real error page. Either way
            // the watchdog no longer applies to it. (Arming happens earlier,
            // in `client::lifecycle::on_before_browse` — see
            // `arm_pane_load_watchdog`'s doc comment for why it can't happen
            // here.) Deliberately keyed on the RAW CEF `is_loading` param,
            // not `is_pane_main_frame_loading` — the watchdog's own
            // arm/disarm behavior is unchanged by this fix.
            state.browser_pane_load_watchdog.lock().remove(&block_id);
        }

        let url = main_frame_url(browser);
        let corrected_is_loading = is_pane_main_frame_loading(state, &block_id);
        let block_id_short: String = block_id.chars().take(7).collect();
        tracing::info!(
            "[browser-pane:diag][{}] emit-nav-state url={:?} url_only=false is_loading={} (raw_cef_is_loading={}) can_back={} can_forward={}",
            block_id_short, address_for_log(&block_id, &url), corrected_is_loading, is_loading, can_go_back, can_go_forward,
        );
        crate::events::emit_browser_pane_event(
            state,
            &block_id,
            "browser-pane-nav-state",
            &serde_json::json!({
                "block_id": block_id,
                "url": url,
                "can_go_back": can_go_back,
                "can_go_forward": can_go_forward,
                "is_loading": corrected_is_loading,
            }),
        );
    } else {
        tracing::warn!("[pane-loading-state] couldn't resolve block_id for nav-state emit");
    }
}

/// Tell a newly loaded frontend where an already-live pane is: its URL, loading
/// state and back/forward. A pane re-attached without navigating (a reload of
/// its window, `BrowserPaneManager::create`'s `AlreadyLive` arm) gets none of
/// the load callbacks that normally carry these.
pub(crate) fn emit_current_nav_state(state: &Arc<AppState>, block_id: &str, browser: &Browser) {
    crate::events::emit_browser_pane_event(
        state,
        block_id,
        "browser-pane-nav-state",
        &serde_json::json!({
            "block_id": block_id,
            "url": main_frame_url(browser),
            "can_go_back": browser.can_go_back() != 0,
            "can_go_forward": browser.can_go_forward() != 0,
            "is_loading": is_pane_main_frame_loading(state, block_id),
        }),
    );
    emit_current_favicons(state, block_id, browser);
}

/// The icon URLs the page declares, for a view that attached to it without a load: CEF told the earlier view when the
/// list changed and will not say it again for the same page, so the new view would show the icon it derives from the
/// page's address (`/favicon.ico`, which a site that has changed its icon still serves from the browser's old cache).
/// Only while the list is for the page the pane shows now.
fn emit_current_favicons(state: &Arc<AppState>, block_id: &str, browser: &Browser) {
    let stored = state.browser_pane_favicons.lock().get(block_id).cloned();
    let current = browser
        .main_frame()
        .map(|f| cef::CefString::from(&cef::ImplFrame::url(&f)).to_string())
        .unwrap_or_default();
    let Some(urls) = favicons_to_replay(stored.as_ref().map(|(_, page, urls)| (page.as_str(), urls.as_slice())), &current)
    else {
        return;
    };
    crate::events::emit_browser_pane_event(
        state,
        block_id,
        "browser-pane-favicon-urls",
        &serde_json::json!({ "block_id": block_id, "page_url": current, "urls": urls }),
    );
}

/// The icon list to tell a view that attaches to the page at `current`: the stored list when it was reported for that very
/// page and is not empty; nothing for a list of an earlier page or an empty one (the view then derives its icon).
fn favicons_to_replay(stored: Option<(&str, &[String])>, current: &str) -> Option<Vec<String>> {
    let (page, urls) = stored?;
    (page == current && !urls.is_empty()).then(|| urls.to_vec())
}

#[cfg(test)]
mod favicon_replay_tests {
    use super::favicons_to_replay;

    fn stored(page: &str, urls: &[&str]) -> (String, Vec<String>) {
        (page.to_string(), urls.iter().map(|u| u.to_string()).collect())
    }

    fn view(s: &(String, Vec<String>)) -> Option<(&str, &[String])> {
        Some((s.0.as_str(), s.1.as_slice()))
    }

    #[test]
    fn a_view_attaching_to_the_page_gets_the_list_the_page_declared() {
        let s = stored("https://example.org/", &["https://example.org/icon.svg?v=4", "https://example.org/icon.ico?v=4"]);
        assert_eq!(
            favicons_to_replay(view(&s), "https://example.org/"),
            Some(vec!["https://example.org/icon.svg?v=4".to_string(), "https://example.org/icon.ico?v=4".to_string()])
        );
    }

    #[test]
    fn a_list_for_an_earlier_page_an_empty_list_or_no_list_is_not_replayed() {
        let s = stored("https://example.org/", &["https://example.org/icon.svg"]);
        assert_eq!(favicons_to_replay(view(&s), "https://example.org/other"), None);
        assert_eq!(favicons_to_replay(view(&stored("https://example.org/", &[])), "https://example.org/"), None);
        assert_eq!(favicons_to_replay(None, "https://example.org/"), None);
    }
}

/// The main frame's current URL, or empty when the browser has no main frame.
pub(crate) fn main_frame_url(browser: &Browser) -> String {
    let url = browser
        .main_frame()
        .map(|f| cef::CefString::from(&cef::ImplFrame::url(&f)).to_string())
        .unwrap_or_default();
    // On a load-error page: the address that failed, not the page's data: URI.
    crate::client::navigation::error_page_failed_url(&url).unwrap_or(url)
}

/// Resolve the `block_id` for a pane browser. Panes are registered in
/// `state.browsers` under labels like `browser-pane-<uuid>-<seq>`. Find the
/// label whose browser handle matches the given one by `is_same`, then
/// strip the prefix and the trailing `-<seq>` to recover the uuid.
pub(crate) fn resolve_pane_block_id(state: &Arc<AppState>, browser: &Browser) -> Option<String> {
    resolve_pane_label_and_block(state, browser).map(|(_, block_id)| block_id)
}

/// Whether pane browser `browser` is a Views overlay (`pane_backend`). A browser
/// that is no registered pane has the process's kind.
pub(crate) fn browser_is_views_pane(state: &Arc<AppState>, browser: &Browser) -> bool {
    match resolve_pane_label_and_block(state, browser) {
        Some((label, _)) => crate::pane_backend::label_is_views(&label),
        None => crate::pane_backend::views(),
    }
}

/// The host-state label (`browser-pane-<block_id>-<seq>`) and the block id of
/// the pane `browser` is.
pub(crate) fn resolve_pane_label_and_block(state: &Arc<AppState>, browser: &Browser) -> Option<(String, String)> {
    // Phase H.2.b — reducer-aware iteration with fallback.
    state
        .list_browsers()
        .into_iter()
        .find(|(_k, b)| {
            let b_clone = b.clone();
            let mut browser_clone: cef::Browser = browser.clone();
            b_clone.is_same(Some(&mut browser_clone)) != 0
        })
        .and_then(|(label, _)| {
            let block_id = crate::browser_pane::label::pane_block_id(&label)?.to_string();
            Some((label, block_id))
        })
}
