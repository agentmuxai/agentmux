// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A window whose renderer stopped proving it is alive is reported to the paired host.
//!
//! The frontend sends a ping every 5 s from the renderer's main thread. A frozen
//! renderer stops pinging even while its socket and the browser's network thread
//! still read and write bytes. The paired CEF host is the only party that can
//! tell a hung renderer from a closed window, so srv reports a window connection
//! that has gone quiet and lets the host decide (two signals, app-UI renderer
//! only; see `crates/cef/src/client/unresponsive.rs`).
//!
//! The report goes over the existing srv-to-host channel: the host's localhost
//! IPC server (`POST /agentmux/browser/frontend_stalled`), authenticated with
//! the `host_ipc` token registered at startup. The Windows-only srv pipe is not
//! involved, so this works on Linux and macOS too.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::Duration;

use super::AppState;

/// No client ping for this long means the renderer's main thread stopped running
/// its timers (eighteen missed 5 s pings). Hidden app windows keep their JS
/// timers throttled to about once a minute, so this budget is well past that,
/// and the frontend's own stall timeout is 120 s.
pub(crate) const STALL_SILENCE_MS: u64 = 90_000;
/// A single WebSocket write that has not completed in this long means the client
/// stopped reading. The 60 s write bound that ends the connection must leave room
/// for two reports ten seconds apart, so this is well under it.
pub(crate) const STALL_WRITE_MS: u64 = 30_000;
/// How often the watchdog checks a window connection.
pub(crate) const STALL_CHECK_MS: u64 = 5_000;
/// How often a still-stalled window is reported again, so the host receives two
/// signals ten seconds apart (its minimum probe gap) before the write bound closes
/// the connection.
pub(crate) const STALL_REPORT_EVERY_MS: u64 = 10_000;

/// Why a window connection was reported stalled.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum StallReason {
    NoClientPing,
    WriteStalled,
}

impl StallReason {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            StallReason::NoClientPing => "no_client_ping",
            StallReason::WriteStalled => "write_stalled",
        }
    }
}

/// One due report: why, and for how long.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct StallReport {
    pub reason: StallReason,
    pub for_ms: u64,
}

/// Timing knobs, kept apart from the clock so tests can use millisecond values.
#[derive(Debug, Clone, Copy)]
pub(crate) struct StallPolicy {
    pub silence_ms: u64,
    pub write_ms: u64,
    pub check_ms: u64,
    pub report_every_ms: u64,
}

impl StallPolicy {
    pub(crate) const PRODUCTION: Self = Self {
        silence_ms: STALL_SILENCE_MS,
        write_ms: STALL_WRITE_MS,
        check_ms: STALL_CHECK_MS,
        report_every_ms: STALL_REPORT_EVERY_MS,
    };
}

/// The pure stall state of one window connection.
#[derive(Debug)]
pub(crate) struct Detector {
    policy: StallPolicy,
    last_ping_ms: u64,
    write_started_ms: Option<u64>,
    last_report_ms: Option<u64>,
}

impl Detector {
    pub(crate) fn new(now_ms: u64, policy: StallPolicy) -> Self {
        Self {
            policy,
            last_ping_ms: now_ms,
            write_started_ms: None,
            last_report_ms: None,
        }
    }

    pub(crate) fn note_ping(&mut self, now_ms: u64) {
        self.last_ping_ms = now_ms;
    }

    pub(crate) fn write_started(&mut self, now_ms: u64) {
        self.write_started_ms.get_or_insert(now_ms);
    }

    pub(crate) fn write_finished(&mut self) {
        self.write_started_ms = None;
    }

    /// The report due at `now_ms`, or `None` when the window is healthy or a
    /// report was already sent within `report_every_ms`.
    pub(crate) fn poll(&mut self, now_ms: u64) -> Option<StallReport> {
        let stalled = self.stalled_at(now_ms);
        let Some((reason, for_ms)) = stalled else {
            self.last_report_ms = None;
            return None;
        };
        if let Some(last) = self.last_report_ms {
            if now_ms.saturating_sub(last) < self.policy.report_every_ms {
                return None;
            }
        }
        self.last_report_ms = Some(now_ms);
        Some(StallReport { reason, for_ms })
    }

    fn stalled_at(&self, now_ms: u64) -> Option<(StallReason, u64)> {
        if let Some(started) = self.write_started_ms {
            let waited = now_ms.saturating_sub(started);
            if waited >= self.policy.write_ms {
                return Some((StallReason::WriteStalled, waited));
            }
        }
        let quiet = now_ms.saturating_sub(self.last_ping_ms);
        (quiet >= self.policy.silence_ms).then_some((StallReason::NoClientPing, quiet))
    }
}

/// A write in flight. Dropping it clears the mark, so a send future cancelled while pending (a
/// dropped `select!` branch, an aborted task) cannot leave the watchdog reporting a write that is
/// no longer happening.
pub(crate) struct WriteInFlight<'a> {
    liveness: &'a WindowLiveness,
}

impl Drop for WriteInFlight<'_> {
    fn drop(&mut self) {
        self.liveness.write_finished();
    }
}

/// The shared liveness of one window connection: the WebSocket loop notes pings
/// and writes; the watchdog task polls.
#[derive(Debug)]
pub(crate) struct WindowLiveness {
    detector: Mutex<Detector>,
}

impl WindowLiveness {
    fn new(now_ms: u64, policy: StallPolicy) -> Self {
        Self {
            detector: Mutex::new(Detector::new(now_ms, policy)),
        }
    }

    /// A standalone liveness for tests that drive a send boundary without a watchdog task.
    #[cfg(test)]
    pub(crate) fn for_test(now_ms: u64, policy: StallPolicy) -> Self {
        Self::new(now_ms, policy)
    }

    /// The report due now, for tests that hold the liveness directly.
    #[cfg(test)]
    pub(crate) fn poll_for_test(&self, now_ms: u64) -> Option<StallReport> {
        self.poll(now_ms)
    }

    pub(crate) fn note_ping(&self, now_ms: u64) {
        self.lock().note_ping(now_ms);
    }

    /// Mark a write in flight until the returned guard drops. The guard makes `write_finished`
    /// run on every exit from the send: completion, timeout, or the future being dropped.
    pub(crate) fn write_started(&self, now_ms: u64) -> WriteInFlight<'_> {
        self.lock().write_started(now_ms);
        WriteInFlight { liveness: self }
    }

    pub(crate) fn write_finished(&self) {
        self.lock().write_finished();
    }

    fn poll(&self, now_ms: u64) -> Option<StallReport> {
        self.lock().poll(now_ms)
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Detector> {
        self.detector.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// The watchdog task for one window connection. Dropping it stops the reports.
pub(crate) struct WindowWatch {
    label: String,
    generation: u64,
    handle: tokio::task::JoinHandle<()>,
}

impl WindowWatch {
    /// Stop watching this connection (dropping it aborts the task and forgets the label).
    pub(crate) fn stop(self) {
        drop(self);
    }
}

impl Drop for WindowWatch {
    fn drop(&mut self) {
        self.handle.abort();
        forget_window(&self.label, self.generation);
    }
}

/// The newest connection for each window label, so an older connection still
/// closing cannot report a window that has already reconnected.
static LATEST: LazyLock<Mutex<HashMap<String, u64>>> = LazyLock::new(|| Mutex::new(HashMap::new()));
static NEXT_GENERATION: AtomicU64 = AtomicU64::new(1);

fn register_window(label: &str) -> u64 {
    let generation = NEXT_GENERATION.fetch_add(1, Ordering::Relaxed);
    let mut map = LATEST.lock().unwrap_or_else(|e| e.into_inner());
    map.insert(label.to_string(), generation);
    generation
}

fn generation_is_current(label: &str, generation: u64) -> bool {
    let map = LATEST.lock().unwrap_or_else(|e| e.into_inner());
    map.get(label) == Some(&generation)
}

fn forget_window(label: &str, generation: u64) {
    let mut map = LATEST.lock().unwrap_or_else(|e| e.into_inner());
    if map.get(label) == Some(&generation) {
        map.remove(label);
    }
}

/// Start watching a window connection. Returns the watch (held by the connection)
/// and its shared liveness (used by the WebSocket loop).
pub(crate) fn spawn_window_watch(
    state: AppState,
    label: String,
    conn_id: String,
    now_ms: u64,
    policy: StallPolicy,
) -> (WindowWatch, Arc<WindowLiveness>) {
    let generation = register_window(&label);
    let liveness = Arc::new(WindowLiveness::new(now_ms, policy));
    let shared = Arc::clone(&liveness);
    let task_label = label.clone();
    let handle = tokio::spawn(async move {
        let mut tick = tokio::time::interval(Duration::from_millis(policy.check_ms));
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        tick.tick().await;
        loop {
            tick.tick().await;
            if !generation_is_current(&task_label, generation) {
                return;
            }
            let Some(report) = shared.poll(agentmux_common::time::now_ms_u64()) else {
                continue;
            };
            send_stall_report(&state, &task_label, &conn_id, report).await;
        }
    });
    (
        WindowWatch {
            label,
            generation,
            handle,
        },
        liveness,
    )
}

/// The JSON body of one `frontend_stalled` report.
pub(crate) fn report_body(label: &str, conn_id: &str, report: StallReport) -> serde_json::Value {
    serde_json::json!({
        "window_label": label,
        "conn_id": conn_id,
        "reason": report.reason.as_str(),
        "silent_ms": report.for_ms,
    })
}

/// Tell the paired CEF host about one stalled window connection. Best-effort: a
/// host that is absent (headless srv) or slow is logged and never blocks the
/// connection's watchdog for more than the short timeout.
async fn send_stall_report(state: &AppState, label: &str, conn_id: &str, report: StallReport) {
    let Some(host) = state.host_ipc.lock().await.clone() else {
        tracing::debug!(
            target: "ws-stall",
            window_label = label,
            conn_id,
            "frontend_stalled: no paired CEF host to tell",
        );
        return;
    };
    let body = report_body(label, conn_id, report);
    let route = "frontend_stalled";
    match crate::server::host_http::post_to_host(
        &state.local_http_client,
        &host,
        route,
        body,
        Some(Duration::from_secs(2)),
    )
    .await
    {
        Ok(answer) => tracing::warn!(
            target: "ws-stall",
            window_label = label,
            conn_id,
            reason = report.reason.as_str(),
            silent_ms = report.for_ms,
            answer = %answer,
            "a window stopped proving it is alive — asked the host to check its renderer",
        ),
        Err(e) => tracing::warn!(
            target: "ws-stall",
            window_label = label,
            conn_id,
            reason = report.reason.as_str(),
            silent_ms = report.for_ms,
            error = %e,
            "a window stopped proving it is alive — could not tell the host",
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn policy() -> StallPolicy {
        StallPolicy {
            silence_ms: 100,
            write_ms: 80,
            check_ms: 10,
            report_every_ms: 30,
        }
    }

    #[test]
    fn a_healthy_window_never_reports() {
        let mut d = Detector::new(1_000, policy());
        for t in (1_000..2_000).step_by(50) {
            d.note_ping(t);
            assert_eq!(d.poll(t), None, "at {t}");
        }
    }

    #[test]
    fn ping_silence_reports_once_and_repeats_on_its_interval() {
        let mut d = Detector::new(1_000, policy());
        assert_eq!(d.poll(1_099), None, "still within the silence budget");
        let first = d.poll(1_100).expect("silence past the threshold");
        assert_eq!(first.reason, StallReason::NoClientPing);
        assert_eq!(first.for_ms, 100);
        assert_eq!(d.poll(1_120), None, "not yet time to report again");
        let second = d.poll(1_130).expect("second consecutive report");
        assert_eq!(second.reason, StallReason::NoClientPing);
        assert_eq!(second.for_ms, 130);
    }

    #[test]
    fn a_ping_clears_the_stall_and_the_report_clock() {
        let mut d = Detector::new(1_000, policy());
        assert!(d.poll(1_100).is_some());
        d.note_ping(1_110);
        assert_eq!(d.poll(1_150), None, "alive again");
        // A new stall starts from the new ping and reports immediately at its threshold.
        let again = d.poll(1_210).expect("new stall");
        assert_eq!(again.for_ms, 100);
    }

    #[test]
    fn an_unfinished_write_reports_before_ping_silence() {
        let mut d = Detector::new(1_000, policy());
        d.write_started(1_010);
        d.note_ping(1_050);
        assert_eq!(d.poll(1_080), None, "write not stalled yet");
        let report = d.poll(1_090).expect("write unfinished past its bound");
        assert_eq!(report.reason, StallReason::WriteStalled);
        assert_eq!(report.for_ms, 80);
        d.write_finished();
        assert_eq!(d.poll(1_100), None, "the write finished before ping silence");
    }

    #[test]
    fn only_the_first_write_start_counts() {
        let mut d = Detector::new(1_000, policy());
        d.write_started(1_000);
        d.write_started(1_500);
        let report = d.poll(1_080).expect("started at 1000, not pushed out by a second call");
        assert_eq!(report.for_ms, 80);
    }

    #[test]
    fn a_newer_connection_supersedes_an_older_one_for_the_same_label() {
        let old = register_window("window-pool-supersede-test");
        assert!(generation_is_current("window-pool-supersede-test", old));
        let new = register_window("window-pool-supersede-test");
        assert!(!generation_is_current("window-pool-supersede-test", old));
        assert!(generation_is_current("window-pool-supersede-test", new));
        forget_window("window-pool-supersede-test", old);
        assert!(generation_is_current("window-pool-supersede-test", new), "old close keeps the new one");
        forget_window("window-pool-supersede-test", new);
        assert!(!generation_is_current("window-pool-supersede-test", new));
    }

    #[test]
    fn production_policy_fits_two_reports_before_the_sixty_second_write_close() {
        let mut d = Detector::new(0, StallPolicy::PRODUCTION);
        d.write_started(0);
        let mut reports = Vec::new();
        for t in (5_000..60_000).step_by(5_000) {
            if let Some(r) = d.poll(t) {
                reports.push((t, r));
            }
        }
        assert!(reports.len() >= 2, "two write-stalled reports before 60 s: {reports:?}");
        assert_eq!(reports[0].1.reason, StallReason::WriteStalled);
        assert!(reports[1].0 < 60_000, "second report at {} ms is before the close", reports[1].0);
        assert!(reports[1].0 - reports[0].0 >= STALL_REPORT_EVERY_MS);
    }

    #[test]
    fn production_policy_gives_a_silent_window_two_reports_before_the_frontend_timeout() {
        let mut d = Detector::new(0, StallPolicy::PRODUCTION);
        let mut reports = Vec::new();
        for t in (5_000..120_000).step_by(5_000) {
            if let Some(r) = d.poll(t) {
                reports.push((t, r));
            }
        }
        assert!(reports.len() >= 2, "two silent-window reports before 120 s: {reports:?}");
        assert_eq!(reports[0].1.reason, StallReason::NoClientPing);
        assert!(reports[0].0 >= STALL_SILENCE_MS);
        assert!(reports[1].0 - reports[0].0 >= STALL_REPORT_EVERY_MS);
    }

    #[test]
    fn the_report_body_names_the_window_connection_and_reason() {
        let body = report_body(
            "main",
            "conn-1",
            StallReport {
                reason: StallReason::NoClientPing,
                for_ms: 45_000,
            },
        );
        assert_eq!(body["window_label"], "main");
        assert_eq!(body["conn_id"], "conn-1");
        assert_eq!(body["reason"], "no_client_ping");
        assert_eq!(body["silent_ms"], 45_000);
        assert_eq!(StallReason::WriteStalled.as_str(), "write_stalled");
    }
}
