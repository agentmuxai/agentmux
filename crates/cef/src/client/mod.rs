// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// CefClient and associated handler implementations.
// Manages browser lifecycle, display updates, and load errors.
//
// Phase 2: Stores browser ref in AppState and injects IPC port on page load.

use cef::*;
use std::collections::{HashMap, VecDeque};
use std::sync::Arc;
use std::time::{Duration, Instant};
use parking_lot::Mutex;

use crate::state::AppState;

/// Maximum number of renderer crashes per browser within `CRASH_BUDGET_WINDOW`
/// before `on_render_process_terminated` stops auto-recovery and loads a
/// terminal "give up" page instead. Picked at 3 because the normal recovery
/// path (load a `data:` URL → fresh renderer paints it once) reaches steady
/// state in one cycle; multiple consecutive crashes always indicate an
/// unrecoverable state, not transient flakiness. See SPEC_SERVICE_SUPERVISION
/// prime directive — "bounded recovery; never an infinite restart loop."
const CRASH_BUDGET: usize = 3;

/// Rolling window over which the crash budget is enforced. 10 s catches the
/// 2026-05-28 incident pattern (108 crashes/sec for 22 min — would have
/// tripped on the first batch in <30 ms) without false-positiving on a
/// renderer that genuinely needed 2 retries to stabilise across a minute.
const CRASH_BUDGET_WINDOW: Duration = Duration::from_secs(10);

/// Commit-free (available page file) floor, in MB, below which an OOM renderer
/// termination is treated as transient SYSTEM memory pressure rather than a
/// broken renderer. Below this, recovery does NOT consume the wedged-slot crash
/// budget and the browser is shown a recoverable "low memory" page instead of
/// the give-up page. A fresh renderer's initial commit is ~100-200 MB; 512 MB
/// leaves margin so a manual Resume doesn't instantly re-OOM.
/// See docs/specs/SPEC_GATED_RENDERER_RECOVERY_2026_06_01.md §6.B/§7.
const RESUME_FLOOR_MB: u64 = 512;

/// Backstop for the memory-pause path: if a browser enters memory-pause more
/// than this many times within `MEMORY_PAUSE_WINDOW` — i.e. commit is so
/// totally exhausted that even the tiny low-memory page can't render and
/// re-fires this handler — fall through to the give-up page so we stop
/// re-spawning a renderer that instantly dies. Deliberately more lenient than
/// `CRASH_BUDGET`: this path is *expected* to repeat under sustained pressure,
/// so it must not converge as fast. (Native-overlay handling of total
/// exhaustion — rendering the paused UI without a renderer — is Phase 1b.)
const MEMORY_PAUSE_BUDGET: usize = 5;
const MEMORY_PAUSE_WINDOW: Duration = Duration::from_secs(30);

pub(crate) mod creation_labels;
pub(crate) mod app_navigation;
pub(crate) mod allowed_origins;
pub(crate) mod boot_watchdog;
pub(crate) mod dev_server_watch;
pub(crate) mod page_unreachable;
#[cfg(any(target_os = "linux", target_os = "windows"))]
mod startup_paint;
mod stopped_page;
mod pane_frontend_guard;
mod ipc_credentials;
pub(crate) mod downloads;
pub(crate) mod save_answer;
pub(crate) mod agent_notice;
pub(crate) mod agent_downloads;
pub(crate) mod download_place;
pub(crate) mod agent_permission;
pub(crate) mod chooser_hold;
pub(crate) mod filedialog;
pub(crate) mod jsdialog;
mod handlers;
#[cfg(test)]
mod getter_lock_tests;
mod first_request_brands;
mod pane_shortcuts;
pub(crate) mod page_find;
pub(crate) mod host_keys;
pub(crate) mod menu_keys;
pub(crate) mod helpers;
pub(crate) mod srv_failure;
mod lifecycle;
mod popup_created;
pub(crate) mod popup_size;
mod popup_system_browser;
pub(crate) mod popup_route;
// The one raw-TCP `/agentmux/service` transport `helpers.rs`'s backend_*
// wrappers share — see service_call.rs's module doc.
mod service_call;
mod display;
pub(crate) mod navigation;
mod crash_recovery;
mod unresponsive;
pub(crate) mod frontend_stalled;
pub(crate) mod host_page;
mod recovery_pages;
pub(crate) mod error_catalog;
mod context_menu;
pub(crate) mod shift_menu;
// Both call sites are Windows-only, but the module is also built for tests on
// every target: it is pure integer geometry with no Win32 types, so its tests
// run on every CI target instead of only windows-latest. See the module's own
// doc comment.
#[cfg(any(target_os = "windows", test))]
pub(crate) mod window_snap;
#[cfg(target_os = "windows")]
pub(crate) mod wndproc;
#[cfg(target_os = "windows")]
pub(crate) mod window_icon;
#[cfg(target_os = "windows")]
pub(crate) use wndproc::install_main_window_floater_cascade_hook;
// Round 6 (pool demote) — the imperative srv-cleanup path in
// `commands/window_pool.rs::demote_srv_cleanup` replicates
// `on_before_close`'s backend cleanup (which never fires for parked
// pool-window browsers).
pub(crate) use helpers::{
    backend_browser_attention, backend_browser_bypass, backend_browser_pause, backend_vault, backend_google, backend_lan_pairing, backend_widget_approval, backend_pack_approval, backend_upgrade_request, backend_desktop_request, backend_desktop_stop, backend_operator_attest, backend_app_update, backend_browser_navigation, backend_browser_popup, backend_browser_popup_window,
    backend_browser_dialog, backend_browser_permission, backend_deeplink_open,
};
pub(crate) use helpers::backend_close_window;
pub(crate) use service_call::hold_host_credential;
// Saving every window before a quit closes them (`commands/window/lifecycle.rs`).
pub(crate) use helpers::{backend_save_session_snapshot, save_session_snapshot_with};
// SPEC_PILLAR1_STEP2 Slice A Phase 2 — durable opacity mirror write-through
// / read-back, used by `commands/window/transparency.rs`.
pub(crate) use helpers::{backend_get_window_opacity, backend_set_window_opacity};
// Durable window position/size mirror write-through / read-back, used by
// `commands/window/position_persist.rs` and
// `commands/window/creation.rs::reproject_from_srv` — closes
// SPEC_PILLAR1_STEP4_CRASH_REPROJECT_2026_07_07.md §4's documented gap.
pub(crate) use helpers::backend_get_window_pos_and_size;
#[cfg(any(target_os = "windows", target_os = "macos"))]
pub(crate) use helpers::backend_set_window_pos_and_size;
// SPEC_PILLAR1_STEP2 Slice B Phase 4 — floating-pane placement write-through,
// used by `commands/window/chrome.rs`.
pub(crate) use helpers::backend_update_block_meta;
// SPEC_PILLAR1_STEP3 Phase 2 — window kind/parent-linkage write-through,
// used by `commands/window/meta.rs::register_backend_window`.
pub(crate) use helpers::backend_set_window_topology;
// SPEC_PILLAR1_STEP4 Phase 3 — slow-path reproject reads, used by
// `commands/window/creation.rs::reproject_from_srv`.
pub(crate) use helpers::{backend_get_client_window_ids, backend_get_window_topology};
// SPEC_POOL_ADOPTION_AND_WINDOW_ROW_CRUMB Residual 2 — crumb-based label
// resolution for `demote_srv_cleanup`'s no-registration fallback.
#[cfg(target_os = "windows")]
pub(crate) use helpers::backend_find_window_by_label;
// SPEC_AGENT_UI_AUTOMATION_CLICK_SCREENSHOT_2026_08_18 — one-time push of
// this host's own ipc_port/ipc_token to srv, so srv can proxy agent-facing
// UI-automation calls through to this host's browser_api routes.
pub(crate) use helpers::register_ipc_with_backend;
#[cfg(target_os = "windows")]
pub(crate) use lifecycle::{
    retry_backend_window_id_lookup, BACKEND_WINDOW_ID_RETRY_ATTEMPTS,
    BACKEND_WINDOW_ID_RETRY_DELAY,
};

pub use handlers::AgentMuxClient;

// Phase B.9.3 — close-pool-browser task. Used by Stage 1 to defer
// `close_browser` onto the CEF UI thread via `cef::post_task`, so
// the call runs AFTER the current `on_before_close` unwinds.
// `close_browser` called inline from inside another browser's
// close callback re-enters CEF and hangs the UI thread (smoke
// v0.33.497 confirmed).
//
// Two callers:
// - Windows: HWND lookup fallback. Stage 1 prefers Win32
//   `PostMessage(hwnd, WM_CLOSE)` (bypasses CEF's task queue —
//   useful as a belt-and-suspenders mechanism), but if the
//   window handle is null (early/late lifecycle, e.g. browser
//   created without a Views top-level yet), fall through to this
//   task so the close still happens. Otherwise self.browser_list
//   never empties and Stage 2 never fires. (codex #601 P1.)
// - Non-Windows: canonical path. macOS/Linux don't have
//   `PostMessage(WM_CLOSE)`; defer close_browser via post_task
//   for both correctness and portability. (reagent #601 P1.)
wrap_task! {
    pub struct ClosePoolBrowserTask {
        browser: Browser,
    }

    impl Task {
        fn execute(&self) {
            let b = self.browser.clone();
            if let Some(host) = b.host() {
                host.close_browser(1); // force_close = true
            }
        }
    }
}

/// Write a debug line to `%TEMP%\agentmux-close-debug.txt`.
///
/// Only active when `AGENTMUX_DEBUG_CLOSE=1` is set in the environment.
/// In normal production runs the file is never written to.
/// Always emits at tracing::debug level regardless of the env flag.
pub fn dlog(msg: &str) {
    use std::sync::OnceLock;
    static ENABLED: OnceLock<bool> = OnceLock::new();
    let enabled = *ENABLED.get_or_init(|| std::env::var("AGENTMUX_DEBUG_CLOSE").is_ok());

    tracing::debug!("[close-debug] {}", msg);

    if enabled {
        use std::io::Write;
        let path = std::env::temp_dir().join("agentmux-close-debug.txt");
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&path) {
            let ms = agentmux_common::time::now_ms_u64();
            let _ = writeln!(f, "[{}] {}", ms, msg);
        }
        tracing::info!("[close-debug] {}", msg);
    }
}

/// Core handler state shared across all CEF callback interfaces.
pub struct AgentMuxHandler {
    browser_list: Vec<Browser>,
    is_closing: bool,
    state: Arc<AppState>,
    is_browser_pane: bool,
    /// Per-browser ring of renderer-crash timestamps used by
    /// `on_render_process_terminated` to enforce `CRASH_BUDGET` within
    /// `CRASH_BUDGET_WINDOW`. Keyed by `Browser::identifier()`. Entries
    /// are pruned in-place on each crash event (entries older than the
    /// window are dropped); when a browser closes cleanly its entry is
    /// removed in `on_before_close`.
    crash_history: HashMap<i32, VecDeque<Instant>>,
    /// Per-browser ring of memory-pause timestamps (OOM under low system
    /// commit). Separate from `crash_history` so transient system-memory
    /// pressure never trips the wedged-slot crash budget. Bounded by
    /// `MEMORY_PAUSE_BUDGET` within `MEMORY_PAUSE_WINDOW`; pruned in place and
    /// removed on clean close, exactly like `crash_history`.
    /// See docs/specs/SPEC_GATED_RENDERER_RECOVERY_2026_06_01.md §6.B.
    memory_pause_history: HashMap<i32, VecDeque<Instant>>,
    /// Consecutive CEF "renderer unresponsive" reports per browser, reset when
    /// the renderer becomes responsive again. See `unresponsive.rs`.
    unresponsive_reports: HashMap<i32, u32>,
    /// Browsers whose renderer the host killed for hanging, so the
    /// termination that follows is reported as a hang, not a crash.
    terminated_unresponsive: std::collections::HashSet<i32>,
    /// Count of browser-pane OAuth popups allowed by `on_before_popup` (return
    /// false) whose `on_after_created` hasn't fired yet. A COUNTER, not a bool:
    /// if a pane opens two popups before the first's `on_after_created` runs,
    /// both must still be tagged into `popup_browser_ids` for managed close
    /// (a bool would tag only the first — reagent P2 on PR #2545). Each popup's
    /// `on_after_created` (the popup shares the spawning pane's handler)
    /// decrements this and tags its browser id.
    pending_popups: usize,
    /// For each popup `on_before_popup` let CEF create, in order: the
    /// browser-pane block whose page opened it (the root pane, for a popup's
    /// own popup; `None` if unknown) and its URL. `on_after_created` takes
    /// the front entry to register the popup window with srv
    /// (SPEC_BROWSER_PANE_NATIVE_POPUPS_AGENT_DRIVEN_2026_10_08.md §4).
    pending_popup_openers: std::collections::VecDeque<(Option<String>, String)>,
    /// Browser identifiers of auth popups spawned from this pane. When such a
    /// browser tears down (`do_close`), its hosting top-level Views window is
    /// closed explicitly — otherwise the window lingers blank after the auth
    /// completes (the "stray Sign In window"; reagent P1 on PR #2545), because
    /// nothing else closes a popup's Views window when its browser dies.
    popup_browser_ids: std::collections::HashSet<i32>,
    /// The label of the creation this handler was made for, when it serves
    /// one browser only. `on_after_created` takes that label's pending entry
    /// instead of the queue head (see `creation_labels`). Consumed once.
    creation_label: Option<String>,
    /// The favicon URLs last sent for each pane browser (by `Browser::identifier()`)
    /// and the page they were sent for. CEF reports favicons again on every
    /// viewport change of some pages, i.e. every frame of a window drag; a
    /// report that repeats the same list for the same page isn't sent again.
    sent_favicons: HashMap<i32, (String, Vec<String>)>,
    /// The page's own title for each popup window (by `Browser::identifier()`),
    /// so its window title can be rebuilt when it navigates (display.rs).
    popup_titles: HashMap<i32, String>,
}

impl AgentMuxHandler {
    pub fn new(state: Arc<AppState>) -> Arc<Mutex<Self>> {
        Self::new_with_browser_pane(state, false)
    }

    pub fn new_with_browser_pane(state: Arc<AppState>, is_browser_pane: bool) -> Arc<Mutex<Self>> {
        Self::build(state, is_browser_pane, None)
    }

    /// A handler for exactly one browser, created for the pending creation
    /// queued under `label`.
    pub fn new_for_creation(state: Arc<AppState>, is_browser_pane: bool, label: &str) -> Arc<Mutex<Self>> {
        Self::build(state, is_browser_pane, Some(label.to_string()))
    }

    fn build(state: Arc<AppState>, is_browser_pane: bool, creation_label: Option<String>) -> Arc<Mutex<Self>> {
        Arc::new(Mutex::new(Self {
            browser_list: Vec::new(),
            is_closing: false,
            state,
            is_browser_pane,
            crash_history: HashMap::new(),
            memory_pause_history: HashMap::new(),
            unresponsive_reports: HashMap::new(),
            terminated_unresponsive: std::collections::HashSet::new(),
            pending_popups: 0,
            pending_popup_openers: std::collections::VecDeque::new(),
            popup_browser_ids: std::collections::HashSet::new(),
            creation_label,
            sent_favicons: HashMap::new(),
            popup_titles: HashMap::new(),
        }))
    }

    /// The authoritative IPC port for URL / cred construction. `AppState`
    /// holds the real port (set at startup); this always reads it there —
    /// see #52 (backend-never-starts lock-out from a floating-pane/pool
    /// handler building a `…:0` URL from a stale local port).
    fn resolved_ipc_port(&self) -> u16 {
        *self.state.ipc_port.lock()
    }

    /// The origins an app window's frontend may be on: the one secondary
    /// windows are built from (`resolve_frontend_base_url`, once the IPC port
    /// is known) and the one the main window was actually loaded from. Empty
    /// when neither is known: then nothing is decided from them.
    fn frontend_origins(&self) -> Vec<String> {
        let mut origins = Vec::new();
        let port = self.resolved_ipc_port();
        if port != 0 {
            if let Ok(base) = crate::commands::window::resolve_frontend_base_url(port) {
                origins.push(base);
            }
        }
        if let Some(main) = self.state.main_frontend_origin.lock().clone() {
            if !origins.contains(&main) {
                origins.push(main);
            }
        }
        origins
    }

    /// Reverse-lookup this browser's window label from the reducer's browsers
    /// map (label → browser), by object identity. Mirrors the find-by-identity
    /// loop in `on_before_close`. Used by the crash-recovery navigation so a
    /// resumed *secondary* window preserves its `windowLabel` instead of
    /// defaulting to `main` (the frontend treats a missing label as `main`,
    /// which would re-register/route the recovered window as the wrong one).
    /// (codex P2 on #1229.)
    fn window_label_for(&self, browser: &mut Browser) -> Option<String> {
        window_label_for_state(&self.state, browser)
    }

    /// Best navigation target for bringing a crashed window back. Prefers the
    /// window's OWN pre-crash URL (read from its main frame before we load any
    /// recovery page over it): it already carries every creation-time param —
    /// `windowLabel` and, for tear-off / floating-pane windows, `workspaceId`
    /// / `floatingPaneId` — plus the still-valid in-process `ipc_port`, so
    /// reusing it verbatim re-projects the exact window. Falls
    /// back to a reconstructed `?ipc_port&windowLabel` URL only when
    /// the frame URL isn't a live app URL (renderer died before committing one,
    /// or it's a prior data: recovery page). codex P2 #1229.
    fn recovery_target_url(&self, owned: &mut Browser, base_url: &str) -> String {
        // Only reuse the pre-crash URL if it's on the SAME origin we'd reload
        // from (`base_url`) — that's `http://127.0.0.1:<ipc_port>` for
        // installed/portable and `http://localhost:<vite_port>` for dev, so
        // matching against base_url rather than a hardcoded host covers both
        // (codex P2 #1229: dev tear-off URLs are localhost).
        let pre_crash = owned
            .main_frame()
            .map(|f| CefString::from(&f.url()).to_string())
            .filter(|u| recovery_pages::url_on_origin(u, base_url));
        if let Some(u) = pre_crash {
            return u;
        }
        let label = self.window_label_for(owned);
        recovery_pages::recovery_navigation_url(base_url, self.resolved_ipc_port(), label.as_deref())
    }
}

/// This browser's window label, by object identity in the reducer's browsers
/// map. Shared by crash recovery ([`AgentMuxHandler::window_label_for`]) and
/// the drag handler, which calls it without holding the handler lock.
pub(crate) fn window_label_for_state(state: &AppState, browser: &mut Browser) -> Option<String> {
    state
        .list_browsers()
        .into_iter()
        .find(|(_, b)| {
            let b = b.clone();
            b.is_same(Some(&mut *browser)) != 0
        })
        .map(|(k, _)| k)
}
