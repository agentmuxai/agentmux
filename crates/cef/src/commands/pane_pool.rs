// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Pane pool — pre-warmed frameless `floating-pool-{uuid}` windows used to
// eliminate first-paint flash on floating-pane tear-off, the same problem
// `window_pool.rs` solves for full top-level `?pool=1` windows. Split out of
// that file (which originally covered both subsystems) because the two pools
// are independently lifecycled: separate HWND caches, separate target sizes,
// separate spawn/promote/evict/destroy paths, and the pane pool additionally
// owns a Win32 `WS_POPUP` + `WS_EX_TOOLWINDOW` HWND-reuse promote path
// (`promote_pane_pool_window`) that has no top-level-pool analogue.
//
// `window_pool.rs` re-exports this module (`pub use super::pane_pool::*;`) so
// the existing `window_pool::…` call sites elsewhere in the crate keep working
// unchanged.

use std::sync::Arc;
use std::sync::Mutex;
use std::collections::HashMap;
use std::time::{Duration, Instant};

use crate::state::{AppState, WindowKind};
// `Task`/`WrapTask`/`ImplTask` are what `cef::wrap_task!` expands into — needed
// in scope for the `DestroyPanePoolHwndTask` definition below (B.5 Part 1, issue
// #2218). Named imports rather than `use cef::*` (the pattern
// browser_panes/mod.rs uses) to avoid widening this namespace.
#[cfg(target_os = "windows")]
use cef::{rc::Rc, ImplTask, Task, WrapTask};

// Off-screen spawn position shared with the top-level window pool — pane-pool
// windows are parked at the same coordinates while pre-painting.
#[cfg(not(target_os = "windows"))]
use super::window_pool::{POOL_OFFSCREEN_X, POOL_OFFSCREEN_Y};

/// HWND cache for pane pool windows. Separate from `POOL_HWND_CACHE` because
/// pane pool windows are WS_POPUP + WS_EX_TOOLWINDOW (unowned, no taskbar entry)
/// and their outer HWND must be cached before the CEF child browser is created
/// (same reason as `POOL_HWND_CACHE` — `window_handle()` goes null after load).
#[cfg(target_os = "windows")]
static PANE_POOL_HWND_CACHE: std::sync::OnceLock<Mutex<HashMap<String, usize>>> =
    std::sync::OnceLock::new();

#[cfg(target_os = "windows")]
fn pane_pool_hwnd_cache() -> &'static Mutex<HashMap<String, usize>> {
    PANE_POOL_HWND_CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Store the outer WS_POPUP HWND for a pane pool window. Called from
/// `floating_pane::CreatePanePoolWindowWin32Task` after `CreateWindowExW`
/// and before `browser_host_create_browser` fires.
#[cfg(target_os = "windows")]
pub(crate) fn cache_pane_pool_hwnd(label: &str, hwnd: usize) {
    pane_pool_hwnd_cache()
        .lock()
        .unwrap()
        .insert(label.to_string(), hwnd);
}

/// Pop (and remove) the outer HWND for a pane pool label (promote or destroy path).
#[cfg(target_os = "windows")]
pub(crate) fn take_pane_pool_hwnd(label: &str) -> Option<usize> {
    pane_pool_hwnd_cache().lock().unwrap().remove(label)
}

/// Clean up after a pane pool window that failed during creation (before it
/// ever became a usable pool slot). Unlike `on_pane_pool_window_destroyed`,
/// this does NOT trigger a refill spawn — creation failures are likely
/// persistent (Win32 error, driver issue) and re-spawning immediately would
/// cause an infinite respawn loop: create → fail → cleanup → spawn → fail.
/// The pool stays empty and the cold path handles the next tear-off request.
#[cfg(target_os = "windows")]
pub(crate) fn cleanup_failed_pane_pool_creation(state: &Arc<AppState>, label: &str) {
    take_pane_pool_hwnd(label);
    state.host_dispatch(
        crate::reducer::HostCommand::PanePoolWindowDestroyedBeforePromote {
            label: label.to_string(),
        },
    );
    // Deliberately skip spawn_pane_pool_window — creation failure may be
    // persistent; caller should dequeue PendingWindowCreation separately.
}

// ── Pane pool (floating-pool-{uuid}, frameless=true) ─────────────────────

/// Target size for the pane pool. One pre-warmed window covers the common
/// burst; two would add ~75 MB RSS with minimal additional benefit.
pub const PANE_POOL_TARGET_SIZE: usize = 1;
pub(crate) const PANE_POOL_WIDTH: i32 = 900;
pub(crate) const PANE_POOL_HEIGHT: i32 = 600;

/// Evict one idle (renderer-ready, never-promoted) pane-pool window on a
/// memory-pressure transition into Warn/Critical (issue #2218, B.5 Part 1).
/// Until this existed, the only pressure reaction anywhere in this crate was
/// `spawn_pool_window`/`spawn_pane_pool_window` refusing to grow the pool —
/// nothing ever shrank an already-warm one, so commit charge only ever
/// ratcheted up during a session.
///
/// Deliberately reuses the plain, already-reliable owned-popup `DestroyWindow`
/// mechanism (the same one `floating_pane.rs`'s failure-cleanup path uses on
/// its own outer HWND) rather than routing through `ui_tasks::post_close_window`
/// / `CloseWindowTask` — that function's `main`/`window-*`/`floating-*`
/// branching carries a lot of history (Discussion #1680: orphaned-process-tree
/// regressions, srv-notify races) built for a *user* closing a *visible*
/// window, none of which applies to the host quietly reclaiming a pool window
/// the user never saw. Pane-pool windows are unowned top-level `WS_POPUP`s the
/// app itself created, not `WS_CHILD` of `main` like browser panes (which
/// need the wrapper-reparent dance) — a direct `DestroyWindow` on the thread
/// that created it is the same, already-proven-safe shape *for the HWND*.
///
/// The queue claim itself is atomic: `HostCommand::PopFrontPanePoolWindowForEviction`
/// pops-and-clears the front label under the same `host_state` mutex every
/// other pool mutation goes through, so this can never race a concurrent
/// `PopAndPromoteFrontPanePoolWindow` (a real user tear-off) for the same
/// label — a prior version peeked `queue.front()` non-destructively and
/// separately mutated, leaving a window where eviction could destroy a
/// window the user had just promoted (reagent P2, round 2).
///
/// The Browser itself still needs arming first, though: `close_browser(1)`
/// must run on the CEF UI thread — calling it directly from this function
/// (which runs on the mem-heartbeat background thread) risks a UI-thread
/// hang (reagent P1, round 2). So both `close_browser(1)` and the native
/// `DestroyWindow` are done inside the SAME posted `DestroyPanePoolHwndTask`,
/// on `cef::ThreadId::UI`, mirroring `CloseWindowTask`'s round-5 sequencing
/// exactly (`ui_tasks/window.rs`) — `close_browser(1)` first is what drives
/// `on_before_close` -> reducer `UnregisterBrowser`, which cleans the
/// `state.browsers` map entry; that's a SEPARATE piece of state from
/// `pane_pool.queue`/`unpromoted` (already cleared by the atomic pop above).
///
/// Returns `true` iff a label was popped and a destroy was posted.
#[cfg(target_os = "windows")]
pub fn evict_idle_pane_pool_window(state: &Arc<AppState>) -> bool {
    let dispatch = state.host_dispatch(
        crate::reducer::HostCommand::PopFrontPanePoolWindowForEviction,
    );
    let Some(label) = dispatch.evicted_pane_pool_label else {
        return false;
    };
    let Some(hwnd) = take_pane_pool_hwnd(&label) else {
        tracing::warn!(
            target: "pool:pane",
            label = %label,
            "[pane-pool] eviction: no cached HWND for queued label — pool short by one"
        );
        return false;
    };
    let mut task = DestroyPanePoolHwndTask::new(Arc::clone(state), label.clone(), hwnd as isize);
    let posted = cef::post_task(cef::ThreadId::UI, Some(&mut task));
    if posted == 0 {
        tracing::error!(
            target: "pool:pane",
            label = %label,
            hwnd,
            "[pane-pool] eviction: post_task(destroy) failed — window will leak"
        );
        return false;
    }
    tracing::info!(
        target: "pool:pane",
        label = %label,
        "[pane-pool] evicted idle pool window"
    );
    true
}

#[cfg(not(target_os = "windows"))]
pub fn evict_idle_pane_pool_window(_state: &Arc<AppState>) -> bool {
    // No live-verified reliable destroy path on macOS/Linux for a pane-pool
    // window yet (mirrors demote_promoted_pool_window/park_and_blank_window's
    // existing Windows-only scope in this file) — matches the pressure
    // spawn-refusal guards above, which already degrade to a no-op question
    // that never arises off-Windows (memory_pressure::current_level() has no
    // Windows-only gate, but there's nothing to evict if nothing is ever
    // trimmed here).
    false
}

#[cfg(target_os = "windows")]
cef::wrap_task! {
    struct DestroyPanePoolHwndTask {
        state: Arc<AppState>,
        label: String,
        hwnd: isize,
    }

    impl Task {
        fn execute(&self) {
            // Arm the browser destruction BEFORE the native DestroyWindow —
            // the same "close_browser(1) first" sequencing CloseWindowTask's
            // round 5 uses (ui_tasks/window.rs), and for the same reason:
            // this is what drives on_before_close -> reducer
            // UnregisterBrowser, which cleans the state.browsers map entry.
            // Must run here, on the CEF UI thread this task is posted to
            // (cef::ThreadId::UI) — calling close_browser off-thread risks a
            // UI-thread hang (reagent P1, round 2).
            {
                use cef::{ImplBrowser, ImplBrowserHost};
                if let Some(browser) = self.state.get_browser(&self.label) {
                    if let Some(host) = browser.host() {
                        tracing::debug!(
                            target: "pool:pane",
                            label = %self.label,
                            "[pane-pool] eviction: close_browser(1) to arm destruction"
                        );
                        host.close_browser(1);
                    }
                } else {
                    tracing::warn!(
                        target: "pool:pane",
                        label = %self.label,
                        "[pane-pool] eviction: no Browser found for label — state.browsers entry may already be stale"
                    );
                }
            }
            unsafe {
                use windows_sys::Win32::UI::WindowsAndMessaging::DestroyWindow;
                DestroyWindow(self.hwnd as *mut std::ffi::c_void);
            }
        }
    }
}

/// How long a promoted floater with a snapshot stays hidden waiting for its
/// renderer to put the snapshot up. SPEC_TEAROFF_PAINT_LATENCY §4 phase 3.1.
#[cfg(target_os = "windows")]
const SNAPSHOT_SHOW_WAIT: std::time::Duration = std::time::Duration::from_millis(80);

static SNAPSHOT_ACKS: std::sync::OnceLock<Mutex<HashMap<String, std::sync::mpsc::Sender<()>>>> =
    std::sync::OnceLock::new();

fn snapshot_acks() -> &'static Mutex<HashMap<String, std::sync::mpsc::Sender<()>>> {
    SNAPSHOT_ACKS.get_or_init(Default::default)
}

/// Register for the renderer's "snapshot-shown" ack BEFORE emitting the
/// promote event that carries the snapshot. Shared with the window pool.
#[cfg(target_os = "windows")]
pub(crate) fn expect_snapshot_shown(label: &str) -> std::sync::mpsc::Receiver<()> {
    let (tx, rx) = std::sync::mpsc::channel();
    if let Ok(mut acks) = snapshot_acks().lock() {
        acks.insert(label.to_string(), tx);
    }
    rx
}

/// Wait, bounded, for that ack; forget the registration either way.
#[cfg(target_os = "windows")]
pub(crate) fn wait_snapshot_shown(label: &str, shown: std::sync::mpsc::Receiver<()>) -> bool {
    let acked = shown.recv_timeout(SNAPSHOT_SHOW_WAIT).is_ok();
    if let Ok(mut acks) = snapshot_acks().lock() {
        acks.remove(label);
    }
    acked
}

/// The promoted window `label` has its snapshot up: show it now.
pub fn on_snapshot_shown(label: &str) {
    if let Some(tx) = snapshot_acks().lock().ok().and_then(|mut a| a.remove(label)) {
        let _ = tx.send(());
    }
}

/// Promoted floaters whose pool refill waits for their content to reveal.
/// Refilling spawns a whole renderer process, which used to compete with the
/// floater's own bootstrap for the CPU in the half second the user is
/// watching it. SPEC_TEAROFF_PAINT_LATENCY_2026_09_30.md phase 1.
static REFILL_AFTER_REVEAL: std::sync::OnceLock<Mutex<std::collections::HashSet<String>>> =
    std::sync::OnceLock::new();

/// Refill anyway when the floater never reports its reveal.
const REFILL_MAX_WAIT: std::time::Duration = std::time::Duration::from_secs(2);

fn pending_refills() -> &'static Mutex<std::collections::HashSet<String>> {
    REFILL_AFTER_REVEAL.get_or_init(Default::default)
}

/// On Windows the floating-pane spare is made only after a sign that one is wanted, and closed when none has come for
/// this long. Elsewhere a spare window can't be closed again, so one is kept as before.
const SPARE_IDLE_CLOSE: Duration = Duration::from_secs(600);

static LAST_WANTED: Mutex<Option<Instant>> = Mutex::new(None);

fn wanted_within(last: Option<Instant>, now: Instant) -> bool {
    last.is_some_and(|then| now.saturating_duration_since(then) < SPARE_IDLE_CLOSE)
}

/// Whether a floating-pane spare should exist now.
pub(crate) fn spare_wanted() -> bool {
    !cfg!(windows) || wanted_within(*LAST_WANTED.lock().unwrap_or_else(|e| e.into_inner()), Instant::now())
}

/// A sign that a floating pane may be wanted (a pane drag, a menu that offers one): make the spare.
pub fn want_pane_spare(state: &Arc<AppState>) {
    note_pane_wanted(state);
    spawn_pane_pool_window(state);
}

/// Count a sign and make nothing: an open is one too, and a cold open refills once it has revealed.
#[cfg_attr(not(target_os = "windows"), allow(unused_variables))]
pub(crate) fn note_pane_wanted(state: &Arc<AppState>) {
    *LAST_WANTED.lock().unwrap_or_else(|e| e.into_inner()) = Some(Instant::now());
    #[cfg(target_os = "windows")]
    {
        let state = state.clone();
        std::thread::spawn(move || {
            std::thread::sleep(SPARE_IDLE_CLOSE);
            // A later sign has its own timer.
            if !spare_wanted() {
                while evict_idle_pane_pool_window(&state) {}
            }
        });
    }
}

/// Also used after a COLD floating open (`open_floating_pane_window`): with
/// the pool empty, that open is exactly the moment to make the next one warm
/// — before this, an empty pane pool refilled only after a pressure episode,
/// so every floating pane on a pressured machine took the cold path.
/// SPEC_WINDOW_OPEN_LATENCY_AND_WARM_POOLS_2026_10_13.md §2.3.
pub(crate) fn defer_pane_pool_refill(state: &Arc<AppState>, promoted_label: &str) {
    if let Ok(mut pending) = pending_refills().lock() {
        pending.insert(promoted_label.to_string());
    }
    let state = state.clone();
    let label = promoted_label.to_string();
    std::thread::spawn(move || {
        std::thread::sleep(REFILL_MAX_WAIT);
        let still_pending = pending_refills().lock().map(|mut p| p.remove(&label)).unwrap_or(false);
        if still_pending {
            tracing::info!(target: "pool:pane", label = %label, "[pane-pool] refill: no reveal reported, refilling anyway");
            spawn_pane_pool_window(&state);
        }
    });
}

/// The promoted floater `label` revealed its content: refill its pool now.
pub fn on_window_revealed(state: &Arc<AppState>, label: &str) {
    let was_pending = pending_refills().lock().map(|mut p| p.remove(label)).unwrap_or(false);
    if was_pending {
        tracing::info!(target: "pool:pane", label = %label, "[pane-pool] refill after reveal");
        spawn_pane_pool_window(state);
    }
}

/// Spawn a single pre-warmed frameless pane window. Follows the same
/// single-flight + refill chain pattern as `spawn_pool_window`.
pub fn spawn_pane_pool_window(state: &Arc<AppState>) {
    // PR #1612 landed (merged 2026-06-20) — Windows promote_pane_pool_window
    // now uses the WS_POPUP+WS_EX_TOOLWINDOW HWND approach and returns Some
    // instead of None. The early-return guard that blocked spawning on Windows
    // was not removed in that PR; removing it here enables the pool on Windows.
    // Also while the app page can't be loaded: a pool window would load the same dead address.
    if state.is_quitting() || crate::client::page_unreachable::pool_spawn_blocked(state) {
        return;
    }
    // Every refill comes through here, so none happens without a recent sign.
    if !spare_wanted() {
        return;
    }
    // Commit-pressure guard — see the matching comment in spawn_pool_window.
    if !crate::memory_pressure::pool_spawn_allowed(crate::memory_pressure::current_level()) {
        tracing::debug!(
            target: "pool:pane",
            level = crate::memory_pressure::current_level().as_str(),
            "[pane-pool] spawn skipped — commit pressure"
        );
        return;
    }
    if state.any_browser_pane_closing() {
        tracing::warn!(
            target: "wfr:gate",
            "[pane-pool] spawn_pane_pool_window deferred — pane is mid-close (H.7 invariant)"
        );
        return;
    }
    if state.pane_pool_queue_size() >= PANE_POOL_TARGET_SIZE {
        tracing::debug!(
            target: "pool:pane",
            current = %state.pane_pool_queue_size(),
            target = %PANE_POOL_TARGET_SIZE,
            "[pane-pool] spawn skipped — pool at target size"
        );
        return;
    }

    let window_id = uuid::Uuid::new_v4();
    let label = format!("floating-pool-{}", window_id.simple());

    let dispatch = state.host_dispatch(
        crate::reducer::HostCommand::PanePoolWindowSpawnStart { label: label.clone() },
    );
    if !dispatch.pane_pool_spawn_proceeding {
        return;
    }

    let url = pane_pool_frontend_url(state, &label);

    state.host_dispatch(
        crate::reducer::HostCommand::EnqueuePendingWindowCreation {
            entry: crate::state::PendingWindowCreation {
                label: label.clone(),
                kind: WindowKind::FullInstance,
                parent_instance_id: None,
            },
        },
    );

    tracing::info!(target: "pool:pane", label = %label, "[pane-pool] spawning pane pool window");

    // On Windows: create a WS_POPUP + WS_EX_TOOLWINDOW window (same type as the
    // cold-path `post_create_floating_window`) so promote can reuse the same Win32
    // HWND without re-creating the window at tear-off time.
    // On non-Windows: use CEF Views frameless window.
    #[cfg(target_os = "windows")]
    {
        crate::floating_pane::post_create_pane_pool_window_win32(state, &label, &url);
    }
    #[cfg(not(target_os = "windows"))]
    {
        crate::ui_tasks::post_create_window(
            state,
            &url,
            &label,
            POOL_OFFSCREEN_X,
            POOL_OFFSCREEN_Y,
            PANE_POOL_WIDTH,
            PANE_POOL_HEIGHT,
            true,
        );
    }
}

/// The page a pane-pool window boots with: the frontend with the `pane-pool=1` flag, or the error page when its
/// files are missing.
fn pane_pool_frontend_url(state: &Arc<AppState>, label: &str) -> String {
    let ipc_port = *state.ipc_port.lock();
    match super::window::resolve_frontend_base_url(ipc_port) {
        Ok(base_url) => {
            let sep = if base_url.contains('?') { "&" } else { "?" };
            format!(
                "{}{}ipc_port={}&windowLabel={}&pane-pool=1",
                base_url, sep, ipc_port, label
            )
        }
        Err(e) => {
            tracing::error!(error = %e, label = %label, "[pane-pool] frontend assets unavailable");
            super::window::assets_missing_data_url(&e)
        }
    }
}

/// Whether `label` is a spare window of either pool: loading or ready, not yet handed out.
pub(crate) fn is_spare_window(state: &Arc<AppState>, label: &str) -> bool {
    let st = state.host_state.lock();
    st.pool.unpromoted.contains(label)
        || st.pane_pool.unpromoted.contains(label)
        || st.pool.queue.iter().any(|l| l == label)
        || st.pane_pool.queue.iter().any(|l| l == label)
}

/// The page a spare window of either pool loads.
pub(crate) fn spare_page_url(state: &Arc<AppState>, label: &str) -> String {
    if label.starts_with("floating-pool-") {
        pane_pool_frontend_url(state, label)
    } else {
        super::window_pool::pool_frontend_url(state, label)
    }
}

/// Called once at startup (when main window registers) to seed the pane pool.
pub fn init_pane_pool(state: &Arc<AppState>) {
    if state.pane_pool_queue_size() >= PANE_POOL_TARGET_SIZE {
        return;
    }
    spawn_pane_pool_window(state);
}

/// Called from `on_after_created` for `floating-pool-*` labels.
/// Logs the registration; queue insertion waits for the frontend's
/// `pane_pool_window_ready` IPC so we don't race the listener install.
pub fn register_pane_pool_window(_state: &Arc<AppState>, label: &str) {
    if !label.starts_with("floating-pool-") {
        return;
    }
    tracing::debug!(
        target: "pool:pane",
        label = %label,
        "[pane-pool] browser registered, awaiting renderer-ready signal"
    );
}

/// Called by the `pane_pool_window_ready` IPC command when the frontend
/// has installed its `pool:pane-promote` listener and is ready to receive.
pub fn mark_pane_pool_window_renderer_ready(state: &Arc<AppState>, label: &str) {
    if !label.starts_with("floating-pool-") {
        return;
    }
    let dispatch = state.host_dispatch(
        crate::reducer::HostCommand::PanePoolWindowReady { label: label.to_string() },
    );
    let pool_size = dispatch.pane_pool_size_after.unwrap_or(0);
    tracing::info!(
        target: "pool:pane",
        label = %label,
        pool_size,
        "[pane-pool] renderer ready, enqueued"
    );
    if pool_size < PANE_POOL_TARGET_SIZE {
        spawn_pane_pool_window(state);
    }
}

/// Called from `on_before_close` for `floating-pool-*` labels.
pub fn on_pane_pool_window_destroyed(state: &Arc<AppState>, label: &str) {
    if !label.starts_with("floating-pool-") {
        return;
    }
    // Drop the cached outer HWND so the map can't grow unbounded. Idempotent —
    // fine if the entry is already absent (double-destroy or failure path).
    #[cfg(target_os = "windows")]
    {
        pane_pool_hwnd_cache().lock().unwrap().remove(label);
    }
    let dispatch = state.host_dispatch(
        crate::reducer::HostCommand::PanePoolWindowDestroyedBeforePromote {
            label: label.to_string(),
        },
    );
    let needs_refill = dispatch
        .pane_pool_size_after
        .map(|n| n < PANE_POOL_TARGET_SIZE)
        .unwrap_or(false);
    tracing::warn!(
        target: "pool:pane",
        label = %label,
        "[pane-pool] pool window destroyed before promote"
    );
    if needs_refill {
        spawn_pane_pool_window(state);
    }
}

/// Pool labels that were renamed by `relabel_promoted`, for the callbacks of a window that keep the label it was made with
/// (`current_label`). Dropped when the window is destroyed.
static RENAMED: Mutex<std::collections::BTreeSet<String>> = Mutex::new(std::collections::BTreeSet::new());

fn promoted_label(label: &str) -> String {
    label.replacen("floating-pool-", "floating-", 1)
}

/// The label a window goes by now, from the one it was made with: a warm pool window is renamed when it becomes a
/// floater. A window's own callbacks (focus, resize, destroy) know only the first one.
pub(crate) fn current_label(made_with: &str) -> String {
    let renamed = made_with.starts_with("floating-pool-") && RENAMED.lock().unwrap_or_else(|e| e.into_inner()).contains(made_with);
    if renamed { promoted_label(made_with) } else { made_with.to_string() }
}

/// Moves the window `label` in `windows` (`AppState::windows`) to `new_label`, so a pane finds its floater there. Its
/// callbacks follow (`current_label`). Under the one lock, as `forget_window` is, so a close at the same moment finds it
/// under one of the two.
fn rename_window<W>(windows: &mut HashMap<String, W>, label: &str, new_label: &str) {
    if label == new_label {
        return;
    }
    if let Some(window) = windows.remove(label) {
        windows.insert(new_label.to_string(), window);
        RENAMED.lock().unwrap_or_else(|e| e.into_inner()).insert(label.to_string());
    }
}

/// Takes the destroyed window made with the label `made_with` out of `windows`, under the label it goes by now, which is
/// returned.
pub(crate) fn forget_window<W>(windows: &mut HashMap<String, W>, made_with: &str) -> String {
    let label = current_label(made_with);
    windows.remove(&label);
    RENAMED.lock().unwrap_or_else(|e| e.into_inner()).remove(made_with);
    label
}

/// Rename a promoted pool window `floating-pool-<uuid>` → `floating-<uuid>` so it is counted as a real user floater
/// (it gets its status bar icon and Instance row) rather than filtered out as a warm pool window
/// (SPEC_FLOATING_PANE_POOL_RELABEL_2026_06_30). Re-keys every per-label store: the reducer's (`browsers`, and
/// `window_opacities` / `pane_window_states` when present), `window_meta` and `windows`. Do it BEFORE emitting to the window:
/// `emit_event_to_window` resolves its target through `get_browser(label)`, which after the re-key lives under the new
/// label. None when the browser vanished between promote and relabel (a close racing the promote): nothing is re-keyed
/// and the orphan is cleaned up under the old label.
fn relabel_promoted(state: &Arc<AppState>, label: &str) -> Option<String> {
    let new_label = promoted_label(label);
    let relabel = state.host_dispatch(crate::reducer::HostCommand::RelabelBrowser {
        old_label: label.to_string(),
        new_label: new_label.clone(),
    });
    if !relabel.relabel_ok {
        tracing::warn!(
            target: "pool:pane",
            old_label = %label,
            new_label = %new_label,
            "[relabel] relabel failed (browser gone?) — aborting promotion, orphan cleanup"
        );
        cleanup_failed_pane_promote_orphan(state, label);
        return None;
    }
    // Logged here rather than in the reducer arm, which doesn't log.
    if label != new_label {
        tracing::info!(
            target: "pool:pane",
            old_label = %label,
            new_label = %new_label,
            "[relabel] browser re-keyed on pane-pool promotion"
        );
    }
    rename_window(&mut state.windows.lock(), label, &new_label);
    // `window_meta` is AppState, not reducer state (`RelabelBrowser` re-keyed `window_hwnds` with the browser).
    let mut meta = state.window_meta.lock();
    if let Some(mut m) = meta.remove(label) {
        m.label = new_label.clone();
        meta.insert(new_label.clone(), m);
    }
    Some(new_label)
}

/// Orphan cleanup for failed pane pool promotes.
fn cleanup_failed_pane_promote_orphan(state: &Arc<AppState>, label: &str) {
    state.host_dispatch(
        crate::reducer::HostCommand::UnregisterBrowser {
            label: label.to_string(),
        },
    );
    state.window_meta.lock().remove(label);
    spawn_pane_pool_window(state);
    tracing::warn!(
        target: "pool:pane",
        label = %label,
        "[pane-pool] orphan cleaned up — refilled"
    );
}

/// Show a promoted floater and make it the foreground window. `SetWindowPos` activated it while it was
/// still hidden, and activating a hidden window does not take the foreground: the window the drag started
/// in kept it, so the new floating pane opened behind the window it was torn from. The process is the
/// foreground one at this point (the drag ran in its window), so the call is allowed. The hand-back from
/// the pool refill's invisible window then returns activation to this floater, not to the window the
/// user left.
///
/// With `activate` false (an agent's floating pane) the window is shown where it is and takes nothing:
/// the person keeps the foreground window and their caret.
#[cfg(target_os = "windows")]
fn show_floater_in_front(outer_hwnd: usize, label: &str, activate: bool) {
    use windows_sys::Win32::Foundation::HWND;
    use windows_sys::Win32::UI::WindowsAndMessaging::{SetForegroundWindow, ShowWindow, SW_SHOWNOACTIVATE, SW_SHOWNORMAL};
    if !activate {
        // SAFETY: a stale HWND fails harmlessly.
        unsafe { ShowWindow(outer_hwnd as HWND, SW_SHOWNOACTIVATE) };
        tracing::info!(target: "pool:pane", label = %label, "[pane-pool] floater shown without taking the foreground");
        return;
    }
    // SAFETY: both calls on a stale HWND fail harmlessly.
    let ok = unsafe {
        ShowWindow(outer_hwnd as HWND, SW_SHOWNORMAL);
        SetForegroundWindow(outer_hwnd as HWND) != 0
    };
    tracing::info!(target: "pool:pane", label = %label, ok, "[pane-pool] floater shown in front after the tear-off");
}

/// Pop a pane pool window and show it as a floating pane at the drop target.
///
/// `parent_hwnd`: the FullInstance HWND that triggered the tear-off (for cascade
/// hook binding on Windows). Pass 0 on non-Windows — it is unused there.
///
/// macOS / Linux: CEF Views `set_bounds` + `show` + `pool:pane-promote`.
/// Windows: Win32 `SetWindowPos` + `ShowWindow` on the outer WS_POPUP HWND
/// cached by `CreatePanePoolWindowWin32Task`, then `pool:pane-promote` event.
pub fn promote_pane_pool_window(
    state: &Arc<AppState>,
    pane_id: &str,
    workspace_id: &str,
    x: i32,
    y: i32,
    width: i32,
    height: i32,
    parent_hwnd: isize,
    snapshot: Option<&str>,
    activate: bool,
) -> Option<String> {
    let (x, y) = agentmux_common::test_offscreen::place((x, y));
    #[cfg(target_os = "windows")]
    {
        use windows_sys::Win32::Foundation::HWND;
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            IsWindow, SetWindowPos, HWND_TOP, SWP_NOACTIVATE,
        };

        let label = super::promote_report::pop_pane_pool_window(state)?;

        tracing::info!(
            target: "pool:pane",
            label = %label,
            pane_id = %pane_id,
            workspace_id = %workspace_id,
            x, y, width, height,
            "[pane-pool] promoting pane pool window (Windows)"
        );

        let outer_hwnd = match take_pane_pool_hwnd(&label) {
            Some(h) => h,
            None => {
                tracing::error!(
                    target: "pool:pane",
                    label = %label,
                    "[pane-pool] no cached HWND for promoted label — orphan cleanup"
                );
                cleanup_failed_pane_promote_orphan(state, &label);
                return None;
            }
        };

        // Verify the HWND is still alive before touching it.
        let alive = unsafe { IsWindow(outer_hwnd as HWND) } != 0;
        if !alive {
            tracing::error!(
                target: "pool:pane",
                label = %label,
                hwnd = format!("0x{:x}", outer_hwnd),
                "[pane-pool] cached HWND is no longer a live OS window — orphan cleanup"
            );
            cleanup_failed_pane_promote_orphan(state, &label);
            return None;
        }

        // `width` and `height` arrive pre-DPI-converted (physical pixels) from
        // `open_floating_pane_window`'s Windows block. `x` and `y` are in the
        // same coordinate space as `CreateWindowExW` (physical screen coords).
        // SetWindowPos activates the window while it is still hidden, and with
        // a snapshot it stays hidden until the renderer has put it up; keep
        // the invisible-activation hand-back off it until then (to the end of this function).
        let _promoting = crate::client::wndproc::PromoteActivationGuard::new(outer_hwnd as _);
        unsafe {
            let ok = SetWindowPos(outer_hwnd as HWND, HWND_TOP, x, y, width, height, if activate { 0 } else { SWP_NOACTIVATE });
            if ok == 0 {
                let err = windows_sys::Win32::Foundation::GetLastError();
                tracing::error!(
                    target: "pool:pane",
                    label = %label,
                    last_err = %err,
                    "[pane-pool] SetWindowPos failed"
                );
            }
            // With a snapshot to show, stay hidden until the renderer has put
            // it up (below): otherwise the first visible frame is the splash.
            if snapshot.is_none() {
                show_floater_in_front(outer_hwnd, &label, activate);
            }
        }

        let new_label = relabel_promoted(state, &label)?;
        super::promote_report::report_floater_opened(state, &new_label);
        super::promote_report::report_floater_window(&new_label, outer_hwnd as u64);

        // Bind this floater to the source window's cascade hook. Deferred from
        // spawn time because the parent HWND is only known at tear-off.
        crate::floating_pane::register_floater_hwnd(
            new_label.clone(),
            outer_hwnd as isize,
            parent_hwnd,
        );

        // Tell the renderer to bootstrap pane + workspace. Carry the new window
        // label so `awaitPanePoolPromote` rewrites its `?windowLabel=` param —
        // otherwise the renderer keeps addressing the host by the dead pool
        // label (spec §5.2).
        let snapshot_shown = snapshot.map(|_| expect_snapshot_shown(&new_label));
        crate::events::emit_event_to_window(
            state,
            &new_label,
            "pool:pane-promote",
            &serde_json::json!({
                "paneId": pane_id,
                "workspaceId": workspace_id,
                "windowLabel": new_label,
                // The source's picture of the pane, shown until the live
                // content reveals. SPEC_TEAROFF_PAINT_LATENCY_2026_09_30.md
                // phase 3.1.
                "snapshot": snapshot,
            }),
        );

        if let Some(shown) = snapshot_shown {
            let acked = wait_snapshot_shown(&new_label, shown);
            tracing::info!(target: "pool:pane", label = %new_label, acked, "[pane-pool] showing floater after its snapshot");
            show_floater_in_front(outer_hwnd, &new_label, activate);
        }

        defer_pane_pool_refill(state, &new_label);

        return Some(new_label);
    }

    #[cfg(not(target_os = "windows"))]
    {
        let _ = parent_hwnd; // unused on non-Windows; `activate: false` hands the foreground back on Linux (`ui_tasks::floater_focus`)
        let _ = snapshot; // Windows only for now (phase 3.1)
        let label = super::promote_report::pop_pane_pool_window(state)?;

        tracing::info!(
            target: "pool:pane",
            label = %label,
            pane_id = %pane_id,
            workspace_id = %workspace_id,
            x, y, width, height,
            "[pane-pool] promoting pane pool window"
        );

        if state.get_browser(&label).is_none() {
            tracing::warn!(
                target: "pool:pane",
                label = %label,
                "[pane-pool] browser not in state — orphan cleanup"
            );
            cleanup_failed_pane_promote_orphan(state, &label);
            return None;
        }

        // The same relabel as on Windows, before the window is told: the floater is a `floating-*` window from here
        // on, and the renderer is handed the new label (`pool:pane-promote`'s `windowLabel`).
        let label = relabel_promoted(state, &label)?;
        super::promote_report::report_floater_opened(state, &label);
        crate::ui_tasks::post_promote_pane_pool_window(
            state, &label, pane_id, workspace_id, x, y, width, height, activate,
        );
        defer_pane_pool_refill(state, &label);

        Some(label)
    }
}

#[cfg(test)]
mod relabel_tests {
    use super::{current_label, forget_window, rename_window};

    /// A torn-off Browser pane looks its window up by the floater's new label: left under the pool label, the page was
    /// never made and the floater stayed blank.
    #[test]
    fn a_promoted_floater_is_found_under_its_new_label_and_is_gone_after_its_close() {
        let mut windows = std::collections::HashMap::from([("floating-pool-t1".to_string(), 1), ("floating-pool-t2".to_string(), 2), ("main".to_string(), 0)]);
        assert_eq!(current_label("floating-pool-t1"), "floating-pool-t1", "still a warm pool window");

        rename_window(&mut windows, "floating-pool-t1", "floating-t1");
        assert_eq!((windows.get("floating-t1"), windows.get("floating-pool-t1")), (Some(&1), None));
        assert_eq!(current_label("floating-pool-t1"), "floating-t1", "its own callbacks follow");
        assert_eq!(current_label("floating-pool-t2"), "floating-pool-t2");

        assert_eq!(forget_window(&mut windows, "floating-pool-t1"), "floating-t1");
        assert_eq!(forget_window(&mut windows, "main"), "main");
        assert_eq!(windows.into_keys().collect::<Vec<_>>(), ["floating-pool-t2"]);
        assert_eq!(current_label("floating-pool-t1"), "floating-pool-t1", "nothing is kept of a closed window");
    }

    /// A floater closed at the same moment as its promote is not put back in the list.
    #[test]
    fn a_window_closed_before_the_rename_stays_gone() {
        let mut windows = std::collections::HashMap::from([("floating-pool-t3".to_string(), 3)]);
        forget_window(&mut windows, "floating-pool-t3");
        rename_window(&mut windows, "floating-pool-t3", "floating-t3");
        assert!(windows.is_empty());
        assert_eq!(current_label("floating-pool-t3"), "floating-pool-t3");
    }

    /// Everything the rename has to move: a store left out keeps the dead pool label.
    #[test]
    fn the_relabel_moves_the_window_itself_too() {
        let src = include_str!("pane_pool.rs");
        let relabel = &src[src.find("fn relabel_promoted").expect("relabel fn")..];
        let relabel = &relabel[..relabel.find("\n}\n").expect("its end")];
        assert!(relabel.contains("rename_window(&mut state.windows.lock(), label, &new_label);"));
    }

    /// Every platform's promote renames the floater, so it gets its status bar icon and Instance row (macOS and Linux
    /// kept the `floating-pool-*` label, which the frontend filters out as a warm pool window).
    #[test]
    fn the_promote_relabels_the_floater_on_every_platform() {
        let whole = include_str!("pane_pool.rs");
        // The code above this module only: the strings below would count themselves.
        let src = whole.split("#[cfg(test)]\nmod relabel_tests").next().unwrap_or(whole);
        let promote = &src[src.find("pub fn promote_pane_pool_window").expect("promote fn")..];
        assert_eq!(promote.matches("relabel_promoted(state, &label)").count(), 2, "Windows and the other platforms");
        let others = &promote[promote.find("#[cfg(not(target_os = \"windows\"))]").expect("non-Windows branch")..];
        let relabel = others.find("relabel_promoted(state, &label)").expect("relabel on the other platforms");
        assert!(relabel < others.find("post_promote_pane_pool_window(").expect("promote task"), "relabel before the window is told");
    }
}

#[cfg(all(test, target_os = "windows"))]
mod tests {
    /// The Windows promote shows the floater only through `show_floater_in_front`: a plain show does not take
    /// the foreground, and the floater opens behind the window it was torn from.
    #[test]
    fn the_promote_shows_the_floater_only_in_front() {
        let whole = include_str!("pane_pool.rs");
        // The code above this module only: the strings below would count themselves.
        let src = whole.split("#[cfg(all(test, target_os").next().unwrap_or(whole);
        let promote = &src[src.find("pub fn promote_pane_pool_window").expect("promote fn")..];
        assert_eq!(promote.matches("show_floater_in_front(outer_hwnd").count(), 2, "with and without a snapshot");
        assert!(!promote.contains("ShowWindow("), "a plain ShowWindow leaves the floater behind the source window");
    }
}

#[cfg(test)]
mod spare_wanted_tests {
    use super::{wanted_within, SPARE_IDLE_CLOSE};
    use std::time::{Duration, Instant};

    #[test]
    fn a_spare_is_wanted_only_for_a_while_after_a_sign() {
        let then = Instant::now();
        assert!(!wanted_within(None, then), "no sign yet: none at startup");
        assert!(wanted_within(Some(then), then + SPARE_IDLE_CLOSE - Duration::from_secs(1)));
        assert!(!wanted_within(Some(then), then + SPARE_IDLE_CLOSE));
    }
}
