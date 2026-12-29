// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! RequestHandler crash / auth methods for `AgentMuxHandler` — renderer crash
//! budgets, gated memory-pause recovery, and HTTP-basic auth registry.
//! Extracted verbatim from client/mod.rs.

use crate::browser_pane::identity::address_for_log;
use cef::*;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use super::host_page::data_url;
use super::frontend_stalled::take_marked_hung;
use super::recovery_pages::{
    crash_loop_terminal_page, crash_recovery_page, memory_paused_page, record_memory_pause, recovery_navigation_url,
    web_page_crash_page,
};
use super::{AgentMuxHandler, CRASH_BUDGET, CRASH_BUDGET_WINDOW, MEMORY_PAUSE_WINDOW, RESUME_FLOOR_MB};

impl AgentMuxHandler {
    /// Render-process terminated — typically OOM, a renderer-side panic, or
    /// some native bug inside CEF/Chromium. Without this hook the window
    /// just turns white. We log the cause and replace the white page with
    /// a recovery HTML page that offers Reload / Quit buttons.
    ///
    /// See docs/specs/SPEC_GRACEFUL_CRASH_HANDLING_2026_04_13.md (PR 1).
    pub(crate) fn on_render_process_terminated(
        &mut self,
        browser: Option<&mut Browser>,
        status: TerminationStatus,
        error_code: i32,
        error_string: Option<&CefString>,
    ) {
        // The host itself killed this renderer for hanging (unresponsive.rs).
        // It still goes through the crash budget below like any other
        // termination; only the reported reason differs.
        let killed_for_hang = browser.as_ref().is_some_and(|b| {
            self.terminated_unresponsive.remove(&b.identifier()) || take_marked_hung(b.identifier())
        });
        let reason = if killed_for_hang {
            "renderer stopped responding"
        } else if status == TerminationStatus::PROCESS_OOM {
            "out of memory"
        } else if status == TerminationStatus::PROCESS_CRASHED {
            "renderer process crashed"
        } else if status == TerminationStatus::ABNORMAL_TERMINATION {
            "abnormal termination"
        } else {
            "renderer process terminated"
        };

        let detail = error_string.map(CefString::to_string).unwrap_or_default();
        // The user is told afterwards, once the window is back (commands::incidents).
        if let Some(b) = browser.as_ref() {
            let oom = status == TerminationStatus::PROCESS_OOM;
            crate::commands::incidents::renderer_terminated(&self.state, b.identifier(), killed_for_hang, oom, &detail);
        }
        // Rate-limit the renderer_terminated event on the `crash`
        // target. The crash budget below caps per-browser crashes at
        // CRASH_BUDGET within CRASH_BUDGET_WINDOW, but if many
        // browsers crash simultaneously the aggregate write rate to
        // the host log can still spike. RENDERER_TERMINATED_LOG_MIN_GAP
        // throttles to at most one full log line per 100 ms across
        // the whole process; suppressed events are counted and the
        // count is emitted as a `suppressed` field on the next
        // un-throttled event so no information is lost. See
        // docs/retro/retro-portable-rm-running-install-2026-05-28.md
        // for the original 884 MB / 22 min log spam that motivated
        // both this and the per-browser budget.
        const RENDERER_TERMINATED_LOG_MIN_GAP: Duration = Duration::from_millis(100);
        static LAST_LOGGED_AT_MS: AtomicU64 = AtomicU64::new(0);
        static SUPPRESSED_SINCE: AtomicU64 = AtomicU64::new(0);
        let now_ms = agentmux_common::time::now_ms_u64();
        let last_ms = LAST_LOGGED_AT_MS.load(Ordering::Relaxed);
        if now_ms.saturating_sub(last_ms) < RENDERER_TERMINATED_LOG_MIN_GAP.as_millis() as u64 {
            SUPPRESSED_SINCE.fetch_add(1, Ordering::Relaxed);
        } else {
            let suppressed = SUPPRESSED_SINCE.swap(0, Ordering::Relaxed);
            LAST_LOGGED_AT_MS.store(now_ms, Ordering::Relaxed);
            tracing::error!(
                target: "crash",
                kind = "renderer_terminated",
                reason,
                error_code,
                detail = %detail,
                suppressed_since_last = suppressed,
                "{}", reason,
            );
        }

        // On Windows, a crash that also takes the HWND down is caught by
        // WRR's native WM_DESTROY hook, which re-emits HostShouldQuit and
        // wakes the orphan reconciler (see orphan_reconcile.rs's own module
        // doc). There's no equivalent native hook on macOS/Linux, so a
        // renderer crash there previously left the reconciler un-triggered
        // until the NEXT normal last-window-close — this call closes that
        // gap directly from the one cross-platform signal CEF already gives
        // us for an unexpected termination. Not needed on Windows, where
        // the WRR path already covers this (#1569,
        // SPEC_ORPHAN_RECONCILER_CROSS_PLATFORM_LIVENESS_2026_09_20.md).
        //
        // Placed here, before every branch below (not at the function's
        // end), on purpose: the memory-paused-OOM, crash-budget-exceeded
        // "give up", and frontend-assets-missing paths all `return` early
        // (reagent P1, PR #3458 — a first attempt at the end of this
        // function silently never ran for any of those three cases,
        // including the crash-budget "abandon auto-recovery" path, which
        // is arguably the case most likely to correlate with a genuinely
        // torn-down host window). This call doesn't depend on anything
        // those branches compute — CEF only calls this handler at all for
        // an unexpected termination (no "clean exit" TerminationStatus
        // variant exists), so it's correct to fire unconditionally, this
        // early. Safe to call with `browser` unresolved either —
        // reconcile_and_drain re-derives its plan from the whole reducer
        // snapshot, not from whichever browser crashed.
        #[cfg(not(target_os = "windows"))]
        crate::commands::orphan_reconcile::reconcile_and_drain(&self.state);

        if browser.as_deref().is_some_and(|b| self.recover_not_a_window(b, reason, error_code)) {
            return;
        }

        // ── Gated renderer recovery (SPEC_GATED_RENDERER_RECOVERY §6.B) ──
        // A renderer OOM while the system commit limit is exhausted is
        // transient OS pressure, NOT a broken renderer — no amount of retrying
        // helps until memory frees, and the standard 3-crashes-in-10s budget
        // would wrongly declare "give up" on a window that is fully recoverable
        // once commit drops. So: if the termination is PROCESS_OOM and
        // commit-free is below RESUME_FLOOR_MB, do NOT consume the crash
        // budget; show a recoverable "low memory" page (state is durable in
        // srv, so Resume re-projects everything). Bounded separately by
        // MEMORY_PAUSE_BUDGET so that *total* exhaustion — where even this tiny
        // page can't render and re-fires the handler — still converges on the
        // give-up page rather than looping. (Auto-resume + a renderer-free
        // native overlay for total exhaustion are Phase 1b.)
        if status == TerminationStatus::PROCESS_OOM {
            let commit_free = crate::memory_heartbeat::commit_free_mb();
            if commit_free < RESUME_FLOOR_MB {
                if let Some(bid) = browser.as_ref().map(|b| b.identifier()) {
                    // Resolve the live app URL up front: if the frontend assets
                    // are unavailable that's a *different* failure (the
                    // 2026-05-28 rm-while-running pattern), so leave the
                    // memory-pause history untouched and fall through to the
                    // normal path, which has the assets-missing handling.
                    if let Ok(base_url) =
                        crate::commands::window::resolve_frontend_base_url(self.resolved_ipc_port())
                    {
                        let now = Instant::now();
                        let hist = self.memory_pause_history.entry(bid).or_default();
                        let within_budget = record_memory_pause(hist, now);
                        let pauses_in_window = hist.len();
                        if within_budget {
                            // Clone to an owned Browser (mirrors on_before_close)
                            // for the label lookup + navigation; the original
                            // `browser` Option stays intact for the fall-through
                            // paths below. as_deref().cloned() borrows, not moves.
                            if let Some(mut owned) = browser.as_deref().cloned() {
                                let app_url = self.recovery_target_url(&mut owned, &base_url);
                                tracing::warn!(
                                    target: "crash",
                                    kind = "renderer_memory_paused",
                                    browser_id = bid,
                                    commit_free_mb = commit_free,
                                    resume_floor_mb = RESUME_FLOOR_MB,
                                    pauses_in_window,
                                    "renderer OOM under low system commit — paused (NOT counted against the crash budget)",
                                );
                                let html = memory_paused_page(reason, error_code, commit_free, &app_url);
                                let data_uri = data_url(&html);
                                let uri = CefString::from(data_uri.as_str());
                                if let Some(frame) = owned.main_frame() {
                                    frame.load_url(Some(&uri));
                                }
                                return;
                            }
                            // browser was None (unusual on this path) — fall
                            // through to the normal crash-budget handling below.
                        } else {
                            tracing::error!(
                                target: "crash",
                                kind = "memory_pause_budget_exceeded",
                                browser_id = bid,
                                pauses_in_window,
                                window_secs = MEMORY_PAUSE_WINDOW.as_secs(),
                                "memory-pause budget exceeded (commit totally exhausted) — falling through to the give-up page",
                            );
                            // fall through to the crash-budget path below.
                        }
                    }
                }
            }
        }

        // Crash budget — if this browser has crashed more than
        // CRASH_BUDGET times in CRASH_BUDGET_WINDOW, abandon
        // auto-recovery and load a terminal "give up" page that does
        // NOT call frame.load_url again. This breaks the loop the
        // 2026-05-28 incident produced: a wedged renderer slot meant
        // every recovery-page load itself terminated, re-firing this
        // handler at ~108 events/sec for 22 minutes (139k crashes,
        // 884 MB log). See SPEC_SERVICE_SUPERVISION prime directive
        // ("bounded recovery; never an infinite restart loop") and
        // docs/retro/retro-portable-rm-running-install-2026-05-28.md.
        //
        // Pre-budget-check is cheap and runs on every crash; the work
        // it gates (resolve_frontend_base_url + format! + base64 +
        // load_url) is several orders of magnitude more expensive,
        // so even N crashes within budget incur no measurable
        // overhead from this block.
        let browser_id = browser.as_ref().map(|b| b.identifier());
        if let Some(bid) = browser_id {
            let crashes_in_window = self.count_crash(bid);
            if crashes_in_window > CRASH_BUDGET {
                tracing::error!(
                    target: "crash",
                    kind = "crash_loop_aborted",
                    browser_id = bid,
                    crashes_in_window,
                    window_secs = CRASH_BUDGET_WINDOW.as_secs(),
                    "crash budget exceeded — abandoning auto-recovery for this browser",
                );
                let html = crash_loop_terminal_page(reason, error_code, crashes_in_window);
                let data_uri = data_url(&html);
                let uri = CefString::from(data_uri.as_str());
                if let Some(b) = browser {
                    if let Some(frame) = b.main_frame() {
                        frame.load_url(Some(&uri));
                    }
                }
                return;
            }
        }

        // Resolve the real frontend URL so the Reload button can navigate
        // back to the live app instead of reloading the recovery page
        // itself. Matches the format used by
        // commands::window::resolve_frontend_base_url (window/creation.rs)
        // and its callers (see window/creation.rs's open_window_with_kind,
        // drag.rs's open_window_at_position — all use the same ipc_port query param).
        //
        // If the resolver returns Err (frontend assets missing — the
        // 2026-05-28 incident pattern where an external `rm -rf` of a
        // running portable left current_exe()'s parent dir empty),
        // short-circuit to the "install broken" static page instead of
        // pointing the Reload button at a URL that would itself crash.
        // See docs/retro/retro-portable-rm-running-install-2026-05-28.md.
        // Reload must bring a recovered window back as ITSELF — preserving
        // windowLabel and (for tear-off / floating-pane windows) workspaceId /
        // floatingPaneId. recovery_target_url reuses the window's own pre-crash
        // URL when possible. as_deref().cloned() borrows browser (a clone),
        // leaving the original intact for the load below. (codex P2 #1229.)
        let mut recovery_owned = browser.as_deref().cloned();
        let app_url = match crate::commands::window::resolve_frontend_base_url(self.resolved_ipc_port()) {
            Ok(base_url) => match recovery_owned.as_mut() {
                Some(owned) => self.recovery_target_url(owned, &base_url),
                None => recovery_navigation_url(&base_url, self.resolved_ipc_port(), None),
            },
            Err(e) => {
                tracing::error!(
                    target: "crash",
                    error = %e,
                    "renderer crash recovery: frontend assets unavailable — loading static install-broken page instead of an unresolvable network URL",
                );
                let url = crate::commands::window::assets_missing_data_url(&e);
                if let Some(b) = browser {
                    if let Some(frame) = b.main_frame() {
                        let uri = CefString::from(url.as_str());
                        frame.load_url(Some(&uri));
                    }
                }
                return;
            }
        };

        let html = crash_recovery_page(reason, error_code, &detail, &app_url);

        // Load the recovery page in the main frame of the dead browser.
        // The renderer subprocess will be re-spawned by CEF when we
        // navigate, so the new page mounts in a fresh process.
        if let Some(b) = browser {
            if let Some(frame) = b.main_frame() {
                let data_uri = data_url(&html);
                let uri = CefString::from(data_uri.as_str());
                frame.load_url(Some(&uri));
            }
        }
    }

    /// Records a crash of browser `id` and answers how many it has had within `CRASH_BUDGET_WINDOW`.
    fn count_crash(&mut self, id: i32) -> usize {
        let now = Instant::now();
        let history = self.crash_history.entry(id).or_default();
        // Prune entries outside the window before counting.
        while history.front().is_some_and(|t| now.duration_since(*t) > CRASH_BUDGET_WINDOW) {
            history.pop_front();
        }
        history.push_back(now);
        history.len()
    }

    /// The crashes that aren't a user window's own page: a spare window's and a web page's. True when dealt with here.
    /// Otherwise the window's page is noted as gone: what loads until the app registers again can't answer a close.
    fn recover_not_a_window(&mut self, browser: &Browser, reason: &str, error_code: i32) -> bool {
        if self.recover_spare_window(browser, reason) || self.recover_web_page(browser, reason, error_code) {
            return true;
        }
        if let Some(label) = self.window_label_for(&mut browser.clone()) {
            crate::commands::window::close_ask::page_gone(&label);
        }
        false
    }

    /// A hidden spare window of either pool. Left in the queue it would be handed to the next tear-off, dead: it comes
    /// out and loads its pool page again, and goes back in when that page reports ready. No crash page: nobody sees it,
    /// and its Reload would wait for a promotion that has passed. False for any other window.
    fn recover_spare_window(&mut self, browser: &Browser, reason: &str) -> bool {
        let Some(label) = self.window_label_for(&mut browser.clone()) else { return false };
        if !crate::commands::pane_pool::is_spare_window(&self.state, &label) {
            return false;
        }
        // One that keeps dying, or that memory pressure would not let be spawned, is left unloaded.
        let reload = self.count_crash(browser.identifier()) <= CRASH_BUDGET
            && crate::memory_pressure::pool_spawn_allowed(crate::memory_pressure::current_level());
        let died = crate::reducer::HostCommand::SparePoolPageDied { label: label.clone(), reload };
        if !self.state.host_dispatch(died).was_spare_pool {
            return false;
        }
        tracing::warn!(target: "crash", kind = "spare_window_died", label = %label, reason, reload, "a spare window's renderer died");
        if reload {
            let url = crate::commands::pane_pool::spare_page_url(&self.state, &label);
            if let Some(frame) = browser.main_frame() {
                frame.load_url(Some(&CefString::from(url.as_str())));
            }
        }
        true
    }

    /// A browser pane or a popup shows someone else's page, and AgentMux's own pages can't load there. Its crash page
    /// reloads the address it was on and carries it (`failed_url_fragment`), so the pane goes on showing and saving that
    /// address. False for any other browser, which the recovery below brings back to the app: its window's browser
    /// panes are hidden first.
    fn recover_web_page(&mut self, browser: &Browser, reason: &str, error_code: i32) -> bool {
        let id = browser.identifier();
        let pane = crate::browser_pane::callbacks::resolve_pane_block_id(&self.state, browser).is_some();
        if !pane && !self.popup_browser_ids.contains(&id) {
            // A window's own page, and every page shown in its place sits under the window's panes.
            if let Some(window) = self.window_label_for(&mut browser.clone()) {
                self.state.browser_panes.hide_window_panes(&self.state, &window);
            }
            return false;
        }
        // Once past the budget the crash page is loaded; past that, it is what keeps dying, so it isn't loaded again.
        let crashes = self.count_crash(id);
        if crashes > CRASH_BUDGET + 1 {
            tracing::error!(target: "crash", kind = "crash_loop_aborted", browser_id = id, crashes, "web page keeps crashing — left as it is");
            return true;
        }
        let address = crate::browser_pane::callbacks::main_frame_url(browser);
        if let Some(mut frame) = browser.main_frame() {
            let html = web_page_crash_page(reason, error_code, &address);
            super::navigation::load_html_page(&mut frame, &html, &address);
        }
        true
    }

    /// [DIAG] Top-of-`on_auth_credentials` entry log — fires unconditionally before every early-return
    /// so we can confirm whether CEF is invoking the callback at all for a given URL. The reagent-merged
    /// browser-pane auth flow (#906) appeared to fail silently for some sites in dev mode (e.g.
    /// https://protected.example.com returns ERR_INVALID_AUTH_CREDENTIALS without `[browser-pane-auth]`
    /// ever logging). This entry log narrows the diagnosis:
    ///   - Visible → CEF is calling the callback; early return below OR downstream path is the problem.
    ///   - Not visible → CEF is suppressing the call entirely (caching, security policy, missing vtable
    ///     wire-up).
    fn log_auth_entry(port: ::std::os::raw::c_int, is_proxy: bool, has_browser: bool, has_callback: bool) {
        tracing::info!(
            "[browser-pane-auth][ENTRY] port={} is_proxy={} has_browser={} has_callback={}",
            port, is_proxy, has_browser, has_callback,
        );
    }

    /// CEF asks the embedder for HTTP Basic / Digest credentials on a
    /// 401/407. Browser-pane requests get surfaced to the renderer via
    /// `browser-pane-auth-required` so the user can type credentials;
    /// non-browser-pane requests (the main host window's frontend
    /// load) are declined — those shouldn't hit auth-challenged
    /// resources, and silently failing matches the prior behavior.
    ///
    /// Returns 1 (async — we'll resolve the callback via
    /// `browser_pane_auth_submit` / `browser_pane_auth_cancel`) or 0
    /// (sync no — CEF aborts the request).
    ///
    /// Phase α of SPEC_BROWSER_PANE_HTTP_BASIC_AUTH_2026_05_18.md.
    pub(crate) fn on_auth_credentials(
        &mut self,
        browser: Option<&mut Browser>,
        origin_url: Option<&CefString>,
        is_proxy: ::std::os::raw::c_int,
        host: Option<&CefString>,
        port: ::std::os::raw::c_int,
        realm: Option<&CefString>,
        _scheme: Option<&CefString>,
        callback: Option<&mut AuthCallback>,
    ) -> ::std::os::raw::c_int {
        Self::log_auth_entry(port, is_proxy != 0, browser.is_some(), callback.is_some());

        // Resolve the pane block_id from the browser ref. If this isn't
        // a browser-pane browser (i.e. it's the host frontend's browser),
        // we have no UI to prompt — decline and let CEF fail the
        // request. The host frontend should never hit auth challenges.
        let Some(b) = browser.as_deref() else {
            tracing::warn!("[browser-pane-auth] no browser ref — declining");
            return 0;
        };
        let Some(block_id) =
            crate::browser_pane::callbacks::resolve_pane_block_id(&self.state, b)
        else {
            tracing::info!(
                "[browser-pane-auth] not a browser pane (host frontend?) — declining"
            );
            return 0;
        };
        let Some(cb) = callback else {
            // [DIAG] Previously silent. If we reach here CEF gave us a
            // browser + a resolvable pane block_id but no callback —
            // an unusual combination worth logging so the diagnosis
            // path doesn't have a blind spot.
            tracing::warn!(
                "[browser-pane-auth] callback is None (block={}) — declining",
                block_id,
            );
            return 0;
        };

        let request_id = uuid::Uuid::new_v4().to_string();
        let host_str = host.map(CefString::to_string).unwrap_or_default();
        // The server that answered 401, never the page that asked for the resource (see `challenger_origin`).
        let origin = crate::credential_broker::challenger_origin(&origin_url.map(CefString::to_string).unwrap_or_default(), &host_str, port, is_proxy != 0);
        let realm_str = realm.map(CefString::to_string).unwrap_or_default();
        let is_proxy_bool = is_proxy != 0;

        let block_id_short: String = block_id.chars().take(7).collect();
        tracing::info!(
            "[browser-pane-auth][{}] auth-required origin={:?} is_proxy={} request_id={}",
            block_id_short, address_for_log(&block_id, &origin), is_proxy_bool, request_id,
        );

        // Park the callback so the renderer's submit/cancel IPC can
        // resolve it. The callback IS reference-counted internally
        // (RefGuard) — `cb.clone()` bumps the refcount so the registry
        // can hold it after CEF's invocation returns. Pass block_id so
        // `cancel_for_block` can clean up when the pane closes.
        crate::browser_pane::auth::register(
            request_id.clone(),
            block_id.clone(),
            cb.clone(),
            {
                let told = super::agent_notice::on_auth_expired(&self.state, &block_id, &host_str);
                let (state, expired) = (self.state.clone(), request_id.clone());
                Box::new(move || {
                    crate::credential_broker::boxes_settled(&state, &[expired]);
                    told();
                })
            },
        );

        // A subresource is classified here, while the browser is still valid.
        let main_url = b.main_frame().map(|frame| CefString::from(&frame.url()).to_string());
        let page = crate::credential_broker::challenge_kind::page_for(b.identifier(), &host_str, main_url.as_deref());
        let subresource = crate::credential_broker::challenge_kind::is_subresource(is_proxy_bool, &host_str, &page);
        if !is_proxy_bool && page.own_document {
            crate::credential_broker::challenge_kind::note_page_challenge(&request_id);
        }
        crate::credential_broker::on_auth_challenge(
            self.state.clone(),
            request_id,
            block_id,
            origin,
            host_str,
            port,
            realm_str,
            is_proxy_bool,
            subresource,
        );

        1
    }
}
