// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Host half of srv's stalled-frontend signal (`crates/srv/src/server/ws_stall.rs`).
//!
//! A renderer that hangs with no input pending never reaches CEF's
//! `on_render_process_unresponsive`, because Chromium only starts its hang
//! monitor when input goes unacknowledged. srv sees a window's WebSocket stop
//! pinging and posts `/agentmux/browser/frontend_stalled` with the CEF window
//! label. The host keeps the app-UI filter (never a browser pane, auth popup or
//! DevTools) and gives that renderer one benign input event, so CEF's own hang
//! monitor measures it: a healthy renderer acknowledges the event
//! (`on_render_process_responsive`), and a hung one takes the existing
//! two-report path in `unresponsive.rs` — terminate, crash budget, recovery
//! page with reason "renderer stopped responding".
//!
//! Spec: docs/specs/SPEC_SERVICE_SUPERVISION_AND_RECOVERY_2026_05_20.md §8.1.

use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};

use cef::*;

use super::unresponsive::is_app_ui_renderer;
use crate::state::AppState;

/// A window's reports closer together than this share one strike streak; past it
/// the next report starts again at strike one.
const STRIKE_TTL: Duration = Duration::from_secs(180);
/// At most one benign probe per window in this long, so repeated srv reports
/// while CEF measures the renderer do not queue extra input events.
const PROBE_MIN_GAP: Duration = Duration::from_secs(10);
/// Labels the strike table keeps; app windows are few, and a cap bounds memory
/// against a misbehaving reporter.
const MAX_TRACKED: usize = 64;

/// What one received `frontend_stalled` report asks the host to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Probe {
    /// Not an app-UI window: ignored.
    Ignore,
    /// The window was probed recently; no second input event is sent.
    Throttled,
    /// Probe the renderer with one benign input event; this is its strike count.
    Send { strike: u32 },
}

#[derive(Debug)]
struct Entry {
    strikes: u32,
    last_report: Instant,
    last_probe: Option<Instant>,
}

impl Entry {
    fn new(now: Instant) -> Self {
        Self {
            strikes: 0,
            last_report: now,
            last_probe: None,
        }
    }
}

/// Per-window strike/probe state, kept apart from CEF and the clock so it is
/// tested on its own.
#[derive(Debug, Default)]
pub(crate) struct Core {
    entries: HashMap<String, Entry>,
}

impl Core {
    pub(crate) fn observe(&mut self, label: &str, app_ui: bool, now: Instant) -> Probe {
        self.prune(now);
        if !app_ui {
            return Probe::Ignore;
        }
        if !self.entries.contains_key(label) && self.entries.len() >= MAX_TRACKED {
            self.evict_oldest();
        }
        let entry = self
            .entries
            .entry(label.to_string())
            .or_insert_with(|| Entry::new(now));
        entry.strikes += 1;
        entry.last_report = now;
        if entry
            .last_probe
            .is_some_and(|at| now.duration_since(at) < PROBE_MIN_GAP)
        {
            return Probe::Throttled;
        }
        entry.last_probe = Some(now);
        Probe::Send {
            strike: entry.strikes,
        }
    }

    fn prune(&mut self, now: Instant) {
        self.entries
            .retain(|_, e| now.duration_since(e.last_report) < STRIKE_TTL);
    }

    fn evict_oldest(&mut self) {
        if let Some(oldest) = self
            .entries
            .iter()
            .min_by_key(|(_, e)| e.last_report)
            .map(|(label, _)| label.clone())
        {
            self.entries.remove(&oldest);
        }
    }
}

static CORE: LazyLock<Mutex<Core>> = LazyLock::new(|| Mutex::new(Core::default()));

fn core() -> std::sync::MutexGuard<'static, Core> {
    CORE.lock().unwrap_or_else(|e| e.into_inner())
}

/// Handle one report from srv: filter to app UI, then probe the renderer through
/// CEF's hang monitor. Returns the outcome recorded in the host's answer.
pub(crate) fn received(
    state: &Arc<AppState>,
    label: &str,
    conn_id: &str,
    reason: &str,
    silent_ms: u64,
) -> &'static str {
    let kind = state.browser_kind_for_label(label);
    let app_ui = is_app_ui_renderer(kind.as_ref());
    let probe = core().observe(label, app_ui, Instant::now());
    match probe {
        Probe::Ignore => {
            tracing::warn!(
                target: "crash",
                kind = "frontend_stalled_ignored",
                label,
                conn_id,
                reason,
                browser_kind = ?kind,
                "srv reported a stalled window that is not app UI — leaving it alone",
            );
            "ignored"
        }
        Probe::Throttled => {
            tracing::debug!(
                target: "crash",
                kind = "frontend_stalled_throttled",
                label,
                conn_id,
                reason,
                silent_ms,
                "srv reported the same stalled window again — probe already armed",
            );
            "throttled"
        }
        Probe::Send { strike } => {
            tracing::warn!(
                target: "crash",
                kind = "renderer_stalled_report",
                label,
                conn_id,
                reason,
                silent_ms,
                strike,
                "srv reports an app-UI renderer silent — asking CEF's hang monitor to check it",
            );
            let mut task = StalledProbeTask::new(
                Arc::clone(state),
                label.to_string(),
                conn_id.to_string(),
                reason.to_string(),
                silent_ms,
                strike,
            );
            if post_task(ThreadId::UI, Some(&mut task)) == 0 {
                return "no_ui_thread";
            }
            "probed"
        }
    }
}

wrap_task! {
    struct StalledProbeTask {
        state: Arc<AppState>,
        label: String,
        conn_id: String,
        reason: String,
        silent_ms: u64,
        strike: u32,
    }

    impl Task {
        fn execute(&self) {
            let Some(browser) = self.state.get_browser(&self.label) else {
                return;
            };
            if !is_app_ui_renderer(self.state.browser_kind_for_label(&self.label).as_ref()) {
                return;
            }
            let Some(host) = browser.host() else {
                return;
            };
            // A button-less mouse move cannot click or type; it only leaves input
            // pending in CEF's hang monitor until the renderer acknowledges it.
            let event = MouseEvent {
                x: 1,
                y: 1,
                modifiers: 0,
            };
            host.send_mouse_move_event(Some(&event), 0);
            tracing::warn!(
                target: "crash",
                kind = "renderer_stalled_probe",
                label = %self.label,
                conn_id = %self.conn_id,
                reason = %self.reason,
                silent_ms = self.silent_ms,
                strike = self.strike,
                "armed CEF's hang monitor on the app-UI renderer srv reported stalled",
            );
        }
    }
}

/// `debug_freeze_renderer { label, ms }`: freeze an app-UI renderer's main
/// thread with a busy loop, for the stalled-frontend acceptance test. Inert
/// unless `AGENTMUX_DEBUG_FREEZE_RENDERER=1` is set in the host's environment.
pub(crate) async fn debug_freeze_renderer(
    state: &Arc<AppState>,
    args: &serde_json::Value,
) -> Result<serde_json::Value, String> {
    if std::env::var("AGENTMUX_DEBUG_FREEZE_RENDERER").ok().as_deref() != Some("1") {
        return Err("debug_freeze_renderer is disabled (set AGENTMUX_DEBUG_FREEZE_RENDERER=1)".to_string());
    }
    let label = args
        .get("label")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .ok_or("debug_freeze_renderer: label is required")?;
    if !is_app_ui_renderer(state.browser_kind_for_label(label).as_ref()) {
        return Err(format!("debug_freeze_renderer: {label} is not an app window"));
    }
    let ms = args
        .get("ms")
        .and_then(|v| v.as_u64())
        .unwrap_or(120_000)
        .clamp(1_000, 600_000);
    let script = format!("(() => {{ const end = Date.now() + {ms}; while (Date.now() < end) {{}} }})()");
    let state = Arc::clone(state);
    let owned = label.to_string();
    tracing::warn!(
        target: "crash",
        kind = "debug_freeze_renderer",
        label = %owned,
        ms,
        "[debug] freezing app-UI renderer main thread",
    );
    tokio::spawn(async move {
        let mut cdp = crate::browser_api::cdp::CdpSession::attach(&state, &owned);
        let _ = cdp
            .call(
                "Runtime.evaluate",
                serde_json::json!({ "expression": script, "awaitPromise": false }),
            )
            .await;
    });
    Ok(serde_json::json!({ "ok": true, "label": label, "ms": ms }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(secs: u64) -> Instant {
        Instant::now() + Duration::from_secs(secs)
    }

    #[test]
    fn a_browser_pane_or_unknown_label_is_never_probed() {
        let mut core = Core::default();
        let now = at(0);
        assert_eq!(core.observe("pane-1", false, now), Probe::Ignore);
        assert_eq!(core.observe("main", false, now), Probe::Ignore);
        assert!(core.entries.is_empty(), "ignored labels leave no strike state");
    }

    #[test]
    fn the_first_report_probes_and_a_quick_repeat_does_not_queue_another_input() {
        let mut core = Core::default();
        let now = at(0);
        assert_eq!(core.observe("main", true, now), Probe::Send { strike: 1 });
        assert_eq!(
            core.observe("main", true, now + Duration::from_secs(5)),
            Probe::Throttled
        );
        assert_eq!(
            core.observe("main", true, now + PROBE_MIN_GAP),
            Probe::Send { strike: 3 }
        );
    }

    #[test]
    fn a_later_stall_starts_a_new_strike_streak_after_the_ttl() {
        let mut core = Core::default();
        let now = at(0);
        assert_eq!(core.observe("main", true, now), Probe::Send { strike: 1 });
        assert_eq!(
            core.observe("main", true, now + STRIKE_TTL),
            Probe::Send { strike: 1 }
        );
    }

    #[test]
    fn windows_are_tracked_apart_and_the_table_is_bounded() {
        let mut core = Core::default();
        let now = at(0);
        assert_eq!(core.observe("main", true, now), Probe::Send { strike: 1 });
        assert_eq!(core.observe("window-pool-1", true, now), Probe::Send { strike: 1 });
        assert_eq!(core.observe("main", true, now + PROBE_MIN_GAP), Probe::Send { strike: 2 });
        for i in 0..MAX_TRACKED + 10 {
            core.observe(&format!("window-pool-extra-{i}"), true, now + Duration::from_secs(1));
        }
        assert!(core.entries.len() <= MAX_TRACKED);
    }
}
