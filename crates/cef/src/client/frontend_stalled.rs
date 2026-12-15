// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Host half of srv's stalled-frontend signal (`crates/srv/src/server/ws_stall.rs`).
//!
//! A renderer that hangs with no input pending never reaches CEF's
//! `on_render_process_unresponsive`, because Chromium only starts its hang
//! monitor when input goes unacknowledged (and even then it ignores the event
//! while a DevTools client is attached). srv sees a window's WebSocket stop
//! pinging and posts `/agentmux/browser/frontend_stalled` with the CEF window
//! label.
//!
//! The host answers with a small process-message probe (`PROBE_MESSAGE`) to the
//! browser's renderer. CEF runs the renderer's `on_process_message_received` on
//! the renderer's main thread, so a healthy renderer answers (`ACK_MESSAGE`)
//! even when its JS timers are throttled, while a hung one does not. Two
//! signals — the srv report and the unanswered host probe — mark the renderer
//! hung and terminate its process; the termination then lands in
//! `on_render_process_terminated`, which runs the existing crash budget and
//! recovery page with the reason "renderer stopped responding".
//!
//! Only app-UI renderers (`TopLevel`/`Floater`) are ever probed or terminated.
//! Spec: docs/specs/SPEC_SERVICE_SUPERVISION_AND_RECOVERY_2026_05_20.md §8.1.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};

use cef::*;

use super::unresponsive::is_app_ui_renderer;
use crate::state::AppState;

/// Browser-process probe sent to a stalled window's renderer.
pub(crate) const PROBE_MESSAGE: &str = "agentmux.liveness_probe";
/// The renderer's answer, sent from its main thread.
pub(crate) const ACK_MESSAGE: &str = "agentmux.liveness_ack";

/// A window's report closer than this to its previous one is a repeat, not a new signal.
const PROBE_MIN_GAP: Duration = Duration::from_secs(10);
/// A window with no report for this long starts its strike streak over.
const STRIKE_TTL: Duration = Duration::from_secs(180);
/// Browsers the strike table keeps; app windows are few, and a cap bounds memory
/// against a misbehaving reporter.
const MAX_TRACKED: usize = 64;

/// What one received `frontend_stalled` report asks the host to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Action {
    /// Not an app-UI window: ignored.
    Ignore,
    /// The same window was just probed; no second signal yet.
    Throttled,
    /// Ask the renderer to answer the liveness probe (one signal so far).
    Probe { nonce: i32 },
    /// The probe went unanswered and srv still reports the window silent: terminate.
    Recover { strike: u32 },
}

#[derive(Debug)]
struct Entry {
    strikes: u32,
    last_report: Instant,
    pending_probe: Option<i32>,
    last_action: Instant,
}

/// Per-browser strike/probe state and the browsers marked as hung before their
/// renderer is terminated, kept apart from CEF and the clock for unit tests.
#[derive(Debug, Default)]
pub(crate) struct Core {
    entries: HashMap<i32, Entry>,
    next_nonce: i32,
    hung: HashSet<i32>,
}

impl Core {
    fn next_nonce(&mut self) -> i32 {
        self.next_nonce = self.next_nonce.wrapping_add(1);
        if self.next_nonce <= 0 {
            self.next_nonce = 1;
        }
        self.next_nonce
    }

    pub(crate) fn observe(&mut self, browser_id: i32, app_ui: bool, now: Instant) -> Action {
        self.entries
            .retain(|_, e| now.duration_since(e.last_report) < STRIKE_TTL);
        if !app_ui {
            return Action::Ignore;
        }
        if !self.entries.contains_key(&browser_id) && self.entries.len() >= MAX_TRACKED {
            self.evict_oldest();
        }
        let nonce = self.next_nonce();
        let entry = self
            .entries
            .entry(browser_id)
            .or_insert_with(|| Entry {
                strikes: 0,
                last_report: now,
                pending_probe: None,
                last_action: now,
            });
        entry.last_report = now;
        if entry.pending_probe.is_some() {
            entry.strikes += 1;
            if now.duration_since(entry.last_action) < PROBE_MIN_GAP {
                return Action::Throttled;
            }
            entry.last_action = now;
            return Action::Recover {
                strike: entry.strikes,
            };
        }
        entry.strikes += 1;
        entry.pending_probe = Some(nonce);
        entry.last_action = now;
        Action::Probe { nonce }
    }

    /// The renderer answered probe `nonce`: it is alive, so forget any strikes.
    pub(crate) fn note_ack(&mut self, browser_id: i32, nonce: i32) -> bool {
        let matched = self
            .entries
            .get(&browser_id)
            .is_some_and(|e| e.pending_probe == Some(nonce));
        if matched {
            self.entries.remove(&browser_id);
        }
        matched
    }

    /// The probe could not be sent (no UI thread, no browser/frame): clear it so a
    /// later report asks for a fresh probe instead of treating silence as a second
    /// signal.
    pub(crate) fn clear_probe(&mut self, browser_id: i32, nonce: i32) {
        if let Some(entry) = self.entries.get_mut(&browser_id) {
            if entry.pending_probe == Some(nonce) {
                entry.pending_probe = None;
            }
        }
    }

    pub(crate) fn still_pending(&self, browser_id: i32) -> bool {
        self.entries
            .get(&browser_id)
            .is_some_and(|e| e.pending_probe.is_some())
    }

    pub(crate) fn mark_hung(&mut self, ids: &[i32]) {
        for id in ids {
            self.hung.insert(*id);
        }
    }

    /// Claim the recovery for `browser_id` and mark every renderer-sharing
    /// browser hung, atomically with the pending-probe check (an ack that
    /// arrived first means the renderer is alive). The strike entry goes too,
    /// so a replacement renderer's next silence starts with a fresh probe.
    pub(crate) fn begin_recover(&mut self, browser_id: i32, ids: &[i32]) -> bool {
        if !self.still_pending(browser_id) {
            return false;
        }
        self.mark_hung(ids);
        for id in ids {
            self.entries.remove(id);
        }
        true
    }

    pub(crate) fn unmark_hung(&mut self, ids: &[i32]) {
        for id in ids {
            self.hung.remove(id);
        }
    }

    /// Whether the host marked `browser_id` as hung before terminating its
    /// renderer (consumed by the crash-recovery reason). One-shot.
    pub(crate) fn take_hung(&mut self, browser_id: i32) -> bool {
        self.hung.remove(&browser_id)
    }

    fn evict_oldest(&mut self) {
        if let Some(oldest) = self
            .entries
            .iter()
            .min_by_key(|(_, e)| e.last_report)
            .map(|(id, _)| *id)
        {
            self.entries.remove(&oldest);
        }
    }
}

static CORE: LazyLock<Mutex<Core>> = LazyLock::new(|| Mutex::new(Core::default()));

fn core() -> std::sync::MutexGuard<'static, Core> {
    CORE.lock().unwrap_or_else(|e| e.into_inner())
}

/// Whether the host just killed `browser_id`'s renderer for hanging.
pub(crate) fn take_marked_hung(browser_id: i32) -> bool {
    core().take_hung(browser_id)
}

/// Handle one report from srv: filter to app UI, then either probe the renderer
/// or recover it once the probe has gone unanswered. Returns the host's answer.
pub(crate) fn received(
    state: &Arc<AppState>,
    label: &str,
    conn_id: &str,
    reason: &str,
    silent_ms: u64,
) -> &'static str {
    let kind = state.browser_kind_for_label(label);
    let app_ui = is_app_ui_renderer(kind.as_ref());
    let browser_id = app_ui.then(|| browser_id_for_label(state, label)).flatten();
    let Some(browser_id) = browser_id else {
        tracing::warn!(
            target: "crash",
            kind = "frontend_stalled_ignored",
            label,
            conn_id,
            reason,
            browser_kind = ?kind,
            "srv reported a stalled window that is not app UI — leaving it alone",
        );
        return "ignored";
    };
    let action = core().observe(browser_id, true, Instant::now());
    match action {
        Action::Ignore => "ignored",
        Action::Throttled => {
            tracing::debug!(
                target: "crash",
                kind = "frontend_stalled_throttled",
                label,
                conn_id,
                reason,
                silent_ms,
                "srv repeated a stalled window report before another host probe is due",
            );
            "throttled"
        }
        Action::Probe { nonce } => {
            tracing::warn!(
                target: "crash",
                kind = "renderer_stalled_report",
                label,
                conn_id,
                reason,
                silent_ms,
                "srv reports an app-UI renderer silent — asking its main thread for a liveness ack",
            );
            let mut task = StalledProbeTask::new(
                Arc::clone(state),
                label.to_string(),
                conn_id.to_string(),
                browser_id,
                nonce,
            );
            if post_task(ThreadId::UI, Some(&mut task)) == 0 {
                core().clear_probe(browser_id, nonce);
                return "no_ui_thread";
            }
            "probed"
        }
        Action::Recover { strike } => {
            tracing::warn!(
                target: "crash",
                kind = "renderer_stalled_confirmed",
                label,
                conn_id,
                reason,
                silent_ms,
                strike,
                "srv still reports the app-UI renderer silent and its liveness probe went unanswered — terminating it",
            );
            let state = Arc::clone(state);
            let label = label.to_string();
            let conn_id = conn_id.to_string();
            let reason = reason.to_string();
            tokio::spawn(async move {
                recover_renderer(state, browser_id, label, conn_id, reason, silent_ms, strike).await;
            });
            "recovering"
        }
    }
}

/// The CEF browser id of the live browser registered under `label`.
fn browser_id_for_label(state: &AppState, label: &str) -> Option<i32> {
    crate::renderer_map::browser_kinds(state)
        .into_iter()
        .find(|k| k.label == label)
        .map(|k| k.browser_id)
}

/// One probe signal for a stalled window: post a process message to its renderer.
wrap_task! {
    struct StalledProbeTask {
        state: Arc<AppState>,
        label: String,
        conn_id: String,
        browser_id: i32,
        nonce: i32,
    }

    impl Task {
        fn execute(&self) {
            let Some(browser) = self.state.get_browser(&self.label) else {
                core().clear_probe(self.browser_id, self.nonce);
                return;
            };
            if !is_app_ui_renderer(self.state.browser_kind_for_label(&self.label).as_ref()) {
                core().clear_probe(self.browser_id, self.nonce);
                return;
            }
            let Some(frame) = browser.main_frame() else {
                core().clear_probe(self.browser_id, self.nonce);
                return;
            };
            let Some(mut message) = process_message_create(Some(&CefString::from(PROBE_MESSAGE))) else {
                core().clear_probe(self.browser_id, self.nonce);
                return;
            };
            if let Some(args) = message.argument_list() {
                args.set_int(0, self.nonce);
            }
            frame.send_process_message(ProcessId::RENDERER, Some(&mut message));
            tracing::info!(
                target: "crash",
                kind = "renderer_stalled_probe",
                label = %self.label,
                conn_id = %self.conn_id,
                nonce = self.nonce,
                "sent liveness probe to the app-UI renderer",
            );
        }
    }
}

/// Renderer half: answer the host's liveness probe from the renderer main
/// thread. `false` when the message is not ours (another handler takes it).
pub(crate) fn renderer_on_message(
    frame: Option<&Frame>,
    source_process: ProcessId,
    message: Option<&ProcessMessage>,
) -> bool {
    let Some(message) = message else {
        return false;
    };
    if CefString::from(&message.name()).to_string() != PROBE_MESSAGE {
        return false;
    }
    if source_process != ProcessId::BROWSER {
        return true;
    }
    let Some(nonce) = message.argument_list().map(|args| args.int(0)) else {
        return true;
    };
    let Some(frame) = frame.cloned() else {
        return true;
    };
    if let Some(mut reply) = process_message_create(Some(&CefString::from(ACK_MESSAGE))) {
        if let Some(args) = reply.argument_list() {
            args.set_int(0, nonce);
        }
        frame.send_process_message(ProcessId::BROWSER, Some(&mut reply));
    }
    true
}

/// Browser half: a renderer answered its probe. `true` when the message is ours.
pub(crate) fn record_ack(
    browser: Option<&mut Browser>,
    source_process: ProcessId,
    message: Option<&mut ProcessMessage>,
) -> bool {
    let Some(message) = message else {
        return false;
    };
    if CefString::from(&message.name()).to_string() != ACK_MESSAGE {
        return false;
    }
    if source_process != ProcessId::RENDERER {
        return true;
    }
    let Some(browser) = browser else {
        return true;
    };
    let Some(nonce) = message.argument_list().map(|args| args.int(0)) else {
        return true;
    };
    let browser_id = browser.identifier();
    let matched = core().note_ack(browser_id, nonce);
    tracing::info!(
        target: "crash",
        kind = "renderer_stalled_ack",
        browser_id,
        nonce,
        matched,
        "app-UI renderer answered the host liveness probe",
    );
    true
}

/// Two signals reached: terminate the hung app-UI renderer and let CEF's
/// `on_render_process_terminated` run the crash budget and recovery page.
async fn recover_renderer(
    state: Arc<AppState>,
    browser_id: i32,
    label: String,
    conn_id: String,
    reason: String,
    silent_ms: u64,
    strike: u32,
) {
    if !core().still_pending(browser_id) {
        return;
    }
    let (host_pid, hung_ids) = match kill_targets(&state, &label, browser_id) {
        Ok(targets) => targets,
        Err(e) => {
            tracing::error!(
                target: "crash",
                kind = "renderer_stalled_terminate_failed",
                label,
                conn_id,
                reason,
                silent_ms,
                error = %e,
                "cannot recover the stalled app-UI renderer",
            );
            return;
        }
    };
    if !core().begin_recover(browser_id, &hung_ids) {
        return;
    }
    let killed = tokio::task::spawn_blocking(move || agentmux_common::process::kill_pid(host_pid)).await;
    let outcome = match killed {
        Ok(Ok(())) => Ok(()),
        Ok(Err(e)) => Err(e.to_string()),
        Err(e) => Err(format!("kill task failed: {e}")),
    };
    match outcome {
        Ok(()) => tracing::warn!(
            target: "crash",
            kind = "renderer_hung_terminated",
            label,
            conn_id,
            reason,
            silent_ms,
            strike,
            host_pid,
            "two signals: srv reported the window silent and the renderer did not answer the host probe — terminated its renderer for crash-budgeted recovery",
        ),
        Err(e) => {
            core().unmark_hung(&hung_ids);
            tracing::error!(
                target: "crash",
                kind = "renderer_stalled_terminate_failed",
                label,
                conn_id,
                reason,
                silent_ms,
                host_pid,
                error = %e,
                "could not terminate the stalled app-UI renderer",
            );
        }
    }
}

/// The renderer process to terminate for `label`, and every app-UI browser it
/// serves. Refuses a renderer shared with a non-app-UI browser or with another
/// browser whose main frame is in a different process.
fn kill_targets(state: &AppState, label: &str, browser_id: i32) -> Result<(u32, Vec<i32>), String> {
    let entries = crate::renderer_map::snapshot(state);
    let own = entries
        .iter()
        .find(|e| e.label == label && e.main)
        .ok_or_else(|| format!("no reported renderer PID for {label:?}"))?;
    let pid = own.pid;
    let mut labels: Vec<String> = entries
        .iter()
        .filter(|e| e.pid == pid)
        .map(|e| e.label.clone())
        .collect();
    labels.sort();
    labels.dedup();
    let kinds = crate::renderer_map::browser_kinds(state);
    let mut ids = Vec::new();
    for served in labels {
        let Some(kind) = state.browser_kind_for_label(&served) else {
            return Err(format!("renderer PID {pid} serves an unknown browser {served:?}"));
        };
        if !is_app_ui_renderer(Some(&kind)) {
            return Err(format!("renderer PID {pid} is shared with non-app-UI browser {served:?}"));
        }
        let main_here = entries.iter().any(|e| e.label == served && e.main && e.pid == pid);
        if !main_here {
            return Err(format!("renderer PID {pid} serves another browser {served:?} only as a frame"));
        }
        let Some(browser) = kinds.iter().find(|k| k.label == served) else {
            return Err(format!("browser {served:?} is not a live app browser"));
        };
        ids.push(browser.browser_id);
    }
    if !ids.contains(&browser_id) {
        return Err(format!("renderer PID {pid} does not serve browser {browser_id} for {label:?}"));
    }
    let host_pid = host_pid_for_renderer(pid)
        .ok_or_else(|| format!("renderer PID {pid} has no matching host-namespace process"))?;
    Ok((host_pid, ids))
}

/// The host-namespace PID of a renderer that reported `reported`. On Linux the
/// Chromium sandbox puts renderers in their own PID namespace, so the PID a
/// renderer reports is its innermost NSpid: find the descendant of this host
/// process whose innermost `NSpid` is that value *and* whose command line says
/// it is a Chromium renderer. Descendants outside that namespace (srv, agent
/// shells) have a single NSpid equal to their real PID, which can collide with
/// a renderer's inner PID, so the NSpid match alone is not enough to signal.
/// Returns `None` when there is no such process or more than one (ambiguous),
/// so the caller refuses rather than terminating a process it cannot name.
#[cfg(target_os = "linux")]
fn host_pid_for_renderer(reported: u32) -> Option<u32> {
    let me = std::process::id();
    let entries = std::fs::read_dir("/proc").ok()?;
    let mut found = Vec::new();
    for entry in entries.flatten() {
        let Some(pid) = entry.file_name().to_str().and_then(|s| s.parse::<u32>().ok()) else {
            continue;
        };
        if pid == me {
            continue;
        }
        let Ok(status) = std::fs::read_to_string(format!("/proc/{pid}/status")) else {
            continue;
        };
        if innermost_nspid(&status) != Some(reported) || !is_descendant_of(pid, me) {
            continue;
        }
        let Ok(cmdline) = std::fs::read(format!("/proc/{pid}/cmdline")) else {
            continue;
        };
        found.push((pid, cmdline_is_renderer(&cmdline)));
    }
    pick_renderer_candidate(&found)
}

/// The last (innermost) value of the `NSpid:` line of a `/proc/<pid>/status`.
#[cfg(any(target_os = "linux", test))]
fn innermost_nspid(status: &str) -> Option<u32> {
    status
        .lines()
        .find_map(|line| line.strip_prefix("NSpid:"))
        .and_then(|rest| rest.split_whitespace().last())
        .and_then(|value| value.parse::<u32>().ok())
}

/// Whether a `/proc/<pid>/cmdline` carries `--type=renderer`. Chromium rewrites
/// a forked child's argv in place, so the arguments may be NUL-separated or
/// joined by spaces: split on both.
#[cfg(any(target_os = "linux", test))]
fn cmdline_is_renderer(cmdline: &[u8]) -> bool {
    cmdline
        .split(|b| *b == 0 || b.is_ascii_whitespace())
        .any(|arg| arg == b"--type=renderer")
}

/// From the NSpid-matching descendants `(pid, looks_like_a_renderer)`, the one
/// PID that may be signalled: exactly one renderer. None or several give `None`.
#[cfg(any(target_os = "linux", test))]
fn pick_renderer_candidate(candidates: &[(u32, bool)]) -> Option<u32> {
    let mut renderers = candidates.iter().filter(|(_, renderer)| *renderer);
    let first = renderers.next()?;
    if renderers.next().is_some() {
        return None;
    }
    Some(first.0)
}

#[cfg(target_os = "linux")]
fn is_descendant_of(mut pid: u32, ancestor: u32) -> bool {
    for _ in 0..64 {
        if pid == ancestor {
            return true;
        }
        if pid <= 1 {
            return false;
        }
        let Ok(status) = std::fs::read_to_string(format!("/proc/{pid}/status")) else {
            return false;
        };
        let Some(parent) = status
            .lines()
            .find_map(|line| line.strip_prefix("PPid:"))
            .and_then(|rest| rest.trim().parse::<u32>().ok())
        else {
            return false;
        };
        if parent == pid {
            return false;
        }
        pid = parent;
    }
    false
}

#[cfg(not(target_os = "linux"))]
fn host_pid_for_renderer(reported: u32) -> Option<u32> {
    Some(reported)
}

/// `debug_freeze_renderer { label, ms }`: freeze an app-UI renderer's main
/// thread with a JS busy loop, for the stalled-frontend acceptance test. Uses
/// `frame.execute_java_script`, which does not attach a DevTools client (a
/// debugger attached would make Chromium ignore unresponsive renderers). Inert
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
    tracing::warn!(
        target: "crash",
        kind = "debug_freeze_renderer",
        label = %label,
        ms,
        "[debug] freezing app-UI renderer main thread",
    );
    let mut task = DebugFreezeTask::new(Arc::clone(state), label.to_string(), ms);
    if post_task(ThreadId::UI, Some(&mut task)) == 0 {
        return Err("debug_freeze_renderer: no UI thread".to_string());
    }
    Ok(serde_json::json!({ "ok": true, "label": label, "ms": ms }))
}

wrap_task! {
    struct DebugFreezeTask {
        state: Arc<AppState>,
        label: String,
        ms: u64,
    }

    impl Task {
        fn execute(&self) {
            let Some(browser) = self.state.get_browser(&self.label) else {
                return;
            };
            if !is_app_ui_renderer(self.state.browser_kind_for_label(&self.label).as_ref()) {
                return;
            }
            let Some(frame) = browser.main_frame() else {
                return;
            };
            let script = format!(
                "(() => {{ const end = Date.now() + {}; while (Date.now() < end) {{}} }})()",
                self.ms
            );
            let code = CefString::from(script.as_str());
            let url = CefString::from("");
            frame.execute_java_script(Some(&code), Some(&url), 0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_innermost_nspid_is_the_last_value() {
        let status = "Name:\tchrome\nNSpid:\t4242\t318\t57\nPPid:\t1\n";
        assert_eq!(innermost_nspid(status), Some(57));
        assert_eq!(innermost_nspid("NSpid:\t900\n"), Some(900));
        assert_eq!(innermost_nspid("Name:\tx\n"), None);
    }

    #[test]
    fn only_a_renderer_command_line_is_accepted() {
        assert!(cmdline_is_renderer(b"/opt/agentmux/cef --type=renderer\0--lang=en-US\0"));
        assert!(cmdline_is_renderer(b"cef --type=renderer --lang=en-US"));
        assert!(!cmdline_is_renderer(b"/opt/agentmux/agentmuxsrv\0--listen\0"));
        assert!(!cmdline_is_renderer(b"cef\0--type=gpu-process\0"));
        assert!(!cmdline_is_renderer(b"cef\0--type=renderer-extra\0"));
        assert!(!cmdline_is_renderer(b""));
    }

    #[test]
    fn a_pid_match_that_is_not_a_renderer_is_never_picked() {
        assert_eq!(pick_renderer_candidate(&[]), None);
        assert_eq!(pick_renderer_candidate(&[(310, false)]), None);
        assert_eq!(pick_renderer_candidate(&[(310, false), (4321, true)]), Some(4321));
        assert_eq!(
            pick_renderer_candidate(&[(4321, true), (4400, true)]),
            None,
            "two renderers with the same inner PID are ambiguous: refuse"
        );
    }

    fn at(secs: u64) -> Instant {
        Instant::now() + Duration::from_secs(secs)
    }

    #[test]
    fn a_browser_pane_or_unknown_label_is_never_probed() {
        let mut core = Core::default();
        assert_eq!(core.observe(1, false, at(0)), Action::Ignore);
        assert!(core.entries.is_empty(), "ignored labels leave no strike state");
    }

    #[test]
    fn the_first_report_probes_and_the_second_silent_report_recovers() {
        let mut core = Core::default();
        let now = at(0);
        let first = core.observe(7, true, now);
        let Action::Probe { nonce } = first else {
            panic!("expected a probe, got {first:?}");
        };
        assert_eq!(
            core.observe(7, true, now + Duration::from_secs(5)),
            Action::Throttled,
            "a report before the gap is not a second signal"
        );
        assert_eq!(
            core.observe(7, true, now + PROBE_MIN_GAP),
            Action::Recover { strike: 3 }
        );
        assert!(core.still_pending(7));
        assert!(core.note_ack(7, nonce), "a late ack still matches the pending probe");
        assert!(!core.still_pending(7));
    }

    #[test]
    fn an_ack_clears_the_strikes_so_a_later_stall_starts_over() {
        let mut core = Core::default();
        let now = at(0);
        let Action::Probe { nonce } = core.observe(7, true, now) else {
            panic!("expected a probe");
        };
        assert!(core.note_ack(7, nonce));
        assert!(!core.note_ack(7, nonce), "a second ack for the same probe is ignored");
        let Action::Probe { nonce: again } = core.observe(7, true, now + Duration::from_secs(60)) else {
            panic!("expected a fresh probe after the ack");
        };
        assert_ne!(nonce, again);
    }

    #[test]
    fn a_wrong_nonce_does_not_clear_a_different_probe() {
        let mut core = Core::default();
        let Action::Probe { nonce } = core.observe(7, true, at(0)) else {
            panic!("expected a probe");
        };
        assert!(!core.note_ack(7, nonce.wrapping_add(1)));
        assert!(core.still_pending(7));
    }

    #[test]
    fn the_strike_streak_expires_after_the_ttl() {
        let mut core = Core::default();
        let now = at(0);
        assert!(matches!(core.observe(7, true, now), Action::Probe { .. }));
        assert!(matches!(
            core.observe(7, true, now + STRIKE_TTL + Duration::from_secs(1)),
            Action::Probe { .. }
        ));
    }

    #[test]
    fn windows_are_tracked_apart_and_the_table_is_bounded() {
        let mut core = Core::default();
        let now = at(0);
        assert!(matches!(core.observe(1, true, now), Action::Probe { .. }));
        assert!(matches!(core.observe(2, true, now), Action::Probe { .. }));
        for id in 100..100 + MAX_TRACKED as i32 + 10 {
            core.observe(id, true, now + Duration::from_secs(1));
        }
        assert!(core.entries.len() <= MAX_TRACKED);
    }

    #[test]
    fn a_probe_that_could_not_be_sent_is_retried_instead_of_recovering() {
        let mut core = Core::default();
        let now = at(0);
        let Action::Probe { nonce } = core.observe(7, true, now) else {
            panic!("expected a probe");
        };
        core.clear_probe(7, nonce);
        assert!(!core.still_pending(7));
        assert!(matches!(
            core.observe(7, true, now + PROBE_MIN_GAP),
            Action::Probe { .. }
        ));
    }

    #[test]
    fn a_recovered_browser_starts_a_fresh_probe_after_its_renderer_is_replaced() {
        let mut core = Core::default();
        let now = at(0);
        assert!(matches!(core.observe(7, true, now), Action::Probe { .. }));
        assert_eq!(
            core.observe(7, true, now + PROBE_MIN_GAP),
            Action::Recover { strike: 2 }
        );
        assert!(core.begin_recover(7, &[7]));
        assert!(!core.still_pending(7));
        assert!(core.take_hung(7));
        assert!(matches!(
            core.observe(7, true, now + PROBE_MIN_GAP + Duration::from_secs(1)),
            Action::Probe { .. }
        ));
    }

    #[test]
    fn a_hung_mark_is_consumed_once_by_the_recovery_reason() {
        let mut core = Core::default();
        core.mark_hung(&[5, 6]);
        assert!(core.take_hung(5));
        assert!(!core.take_hung(5));
        assert!(core.take_hung(6));
        core.mark_hung(&[9]);
        core.unmark_hung(&[9]);
        assert!(!core.take_hung(9));
    }
}
