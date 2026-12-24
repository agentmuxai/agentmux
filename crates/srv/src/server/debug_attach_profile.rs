// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `Debug profile` (docs/specs/SPEC_ATTACH_TO_LIVE_INSTANCE_2026_12_19.md, section 2.2): a CPU profile of the window that holds the
//! agent's own pane, over a few seconds, reduced by the host to the functions that spent the most time (`attach_profile.rs` in the
//! host). srv holds the rules around it, and the host does the profiling:
//!
//! - only an attach that asked for the `profile` level, and never a raised one;
//! - one profile at a time on the instance;
//! - not while the person is typing: refused when a key was pressed in the last 3 s, and ended early (with what was sampled) when
//!   one is pressed during the run, because a profile costs the page a few percent and the person's keystroke is what is protected;
//! - the regression stop: the long-frame time of the person's page in the last 5 s is read each second, and when it is more than 20%
//!   (and 20 ms a second) above what it was in the minute before, the profile stops, returns what it sampled, and the attach ends;
//! - the machine's ceiling: not started while the machine is busy (processor use or free memory, read the way the Dreams read it before
//!   they take a turn), and ended early, with what was sampled, when it has stayed busy for 10 s of the run;
//! - at most 30 s, and it ends with the attach (Stop, the cap, the switch in Settings) or when the caller's request is dropped.
//!
//! A profile that the host could not stop is dropped, never left running in the person's window.

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use axum::response::{IntoResponse, Response};
use axum::Json;
use serde_json::{json, Value};

use super::{audit, expire_now, leases, page_snapshot_in, text, AppState, Ended, Refusal, Switch, Who, AUDIT_ACTION};

const DEFAULT_SECONDS: u64 = 10;
const MIN_SECONDS: u64 = 2;
const MAX_SECONDS: u64 = 30;
/// A profile is not started when a key was pressed more recently than this.
const QUIET_BEFORE_MS: u64 = 3_000;
/// Slack on top of the time since the previous look, for the page's own delay in answering.
const KEY_SLACK_MS: u64 = 300;
/// How often a running profile looks at the lease and at the keyboard.
const CHECK_EVERY: Duration = Duration::from_secs(1);
/// How long the host may take to start or stop (a stalled page).
const HOST_WAIT: Duration = Duration::from_secs(12);
/// The regression stop: long-frame time per second over the last `REGRESS_SPAN_S` seconds must stay under the baseline times
/// `REGRESS_RATIO` plus `REGRESS_FLOOR_MS` (so a page that had no long frames is not stopped by one that is only a little longer).
const REGRESS_SPAN_S: f64 = 5.0;
const REGRESS_RATIO: f64 = 1.2;
const REGRESS_FLOOR_MS: f64 = 20.0;
/// The machine is busy for this many looks in a row (one a second) before a running profile is ended.
const BUSY_FOR_LOOKS: usize = 10;
/// The time the check before a profile reads the processor over (sysinfo needs 200 ms between two reads to give a figure).
const ADMISSION_SAMPLE: Duration = Duration::from_millis(250);
/// How long to wait before trying again when the machine was busy at the start.
const BUSY_RETRY_MS: u64 = 10_000;

static RUNNING: AtomicBool = AtomicBool::new(false);

/// The one profile an instance runs at a time. While it holds a started profile, dropping it (the caller went away) stops that
/// profile in the window and throws it away.
struct Running {
    /// The state, the agent's pane, and the window the host started the profile in (known once it answered).
    started: Option<(AppState, String, Option<String>)>,
}

impl Running {
    fn take() -> Option<Running> {
        RUNNING.compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire).ok().map(|_| Running { started: None })
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        if let Some((state, block, window)) = self.started.take() {
            tokio::spawn(async move {
                let _ = host(&state, &block, "abort", window.as_deref()).await;
            });
        }
        RUNNING.store(false, Ordering::Release);
    }
}

/// `start` in the window that holds `block`, or `stop` or `abort` in the `window` the start answered; the host's answer, or a short reason.
async fn host(state: &AppState, block: &str, op: &str, window: Option<&str>) -> Result<Value, String> {
    super::super::ui_handlers::proxy_value(state, "attach_profile", json!({ "block_id": block, "op": op, "window": window }), HOST_WAIT)
        .await
        .map_err(|(_, e)| e.chars().take(160).collect())
}

/// Whether the keyboard has been quiet for `need_ms`; when not, how long until it has been. Unknown (no typing probe, or the page
/// did not say) is quiet: the profile goes on and the early stop watches for a key.
fn quiet_for(since_last_key_ms: Option<u64>, need_ms: u64) -> Result<(), u64> {
    match since_last_key_ms {
        Some(since) if since < need_ms => Err(need_ms - since),
        _ => Ok(()),
    }
}

/// Whether a key was pressed since the previous look, `gap_ms` ago: the time since the last key is shorter than the gap (with the page's
/// delay in answering allowed for). A fixed window shorter than the gap would miss a key pressed just after a look.
fn typed_in_the_gap(since_last_key_ms: Option<u64>, gap_ms: u64) -> bool {
    since_last_key_ms.is_some_and(|since| since < gap_ms + KEY_SLACK_MS)
}

/// What one look at the agent's own window shows: how long since the person last typed, the long-frame time the page has seen in
/// all (`ever_ms`, a running total) and how much of the last minute it was (`minute_ms`, over `minute_s` seconds).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct Look {
    since_last_key_ms: Option<u64>,
    ever_ms: Option<f64>,
    minute_ms: Option<f64>,
    minute_s: Option<f64>,
}

impl Look {
    fn of(page: &Value) -> Look {
        let snap = &page["windows"][0]["snapshot"];
        Look {
            since_last_key_ms: snap["typing"]["since_last_key_ms"].as_u64(),
            ever_ms: snap["frames"]["ever_ms"].as_f64(),
            minute_ms: snap["frames"]["total_ms"].as_f64(),
            minute_s: snap["frames"]["window_ms"].as_f64().map(|ms| ms / 1000.0),
        }
    }

    /// The long-frame time per second over the minute before the profile: the bar the run is held to.
    fn baseline_ms_per_s(&self) -> Option<f64> {
        match (self.minute_ms, self.minute_s) {
            (Some(ms), Some(s)) if s > 0.0 => Some(ms / s),
            _ => None,
        }
    }
}

/// One look at the page. `window` is the window the profile runs in once it has started: the look is read there, never in the window
/// that holds the pane now, so a pane that moved mid-profile does not mix two windows' running totals.
async fn look(state: &AppState, uid: &str, window: Option<&str>) -> Look {
    let (page, _) = page_snapshot_in(state, uid, &["typing".to_string(), "frames".to_string()], false, window).await;
    Look::of(&page)
}

/// Whether the page has run slower than the baseline for the last `REGRESS_SPAN_S` seconds. `looks` are (seconds since the run began,
/// the page's running long-frame total in ms), oldest first. Nothing is decided before a span of looks exists, and a page with no
/// baseline to compare to is not stopped.
fn regressed(baseline_ms_per_s: Option<f64>, looks: &[(f64, f64)]) -> bool {
    let (Some(baseline), Some(&(t_now, ms_now))) = (baseline_ms_per_s, looks.last()) else { return false };
    let Some(&(t_then, ms_then)) = looks.iter().rev().find(|(t, _)| t_now - t >= REGRESS_SPAN_S) else { return false };
    let rate = (ms_now - ms_then) / (t_now - t_then);
    rate > baseline * REGRESS_RATIO + REGRESS_FLOOR_MS
}

/// The machine's processor and memory reader. The processor figure is the use between two refreshes, so a read is only as current as
/// the refresh before it.
static SYSTEM: std::sync::Mutex<Option<sysinfo::System>> = std::sync::Mutex::new(None);

/// Whether the machine is too busy to be profiled: the same read and the same bar the Dreams use to wait their turn, over the time
/// since the last refresh. Refreshing is what starts the next interval.
fn machine_busy() -> bool {
    use crate::backend::memory::dream_schedule::host_under_load;
    match SYSTEM.lock() {
        Ok(mut guard) => {
            let sys = guard.get_or_insert_with(sysinfo::System::new);
            sys.refresh_cpu_usage();
            sys.refresh_memory();
            host_under_load(sys.global_cpu_usage(), sys.available_memory(), sys.total_memory())
        }
        Err(_) => false,
    }
}

/// The machine's load over the last quarter second, for the check before a profile starts: a read that averaged over the time since
/// the previous profile (an hour, perhaps) would miss a machine that became busy a minute ago.
async fn machine_busy_now() -> bool {
    tokio::task::spawn_blocking(|| {
        machine_busy();
        std::thread::sleep(ADMISSION_SAMPLE);
        machine_busy()
    })
    .await
    .unwrap_or(false)
}

/// Whether the last `need` looks were all busy (and there are that many).
fn busy_for(busy: &[bool], need: usize) -> bool {
    busy.len() >= need && busy[busy.len() - need..].iter().all(|b| *b)
}

fn audit_note(state: &AppState, l: &super::Lease, note: &str) {
    let block_id = state.reactive_handler.block_for_uid(&l.uid).unwrap_or_default();
    tracing::info!(agent = %l.slug, attach_id = %l.id, "[debug-attach] {note}");
    state.reactive_handler.log_fleet_action_audit(Some(&l.slug), &l.slug, &block_id, AUDIT_ACTION, true, None, &uuid::Uuid::new_v4().to_string(), Some(note));
}

pub(super) async fn run(state: &AppState, who: &Who, body: &Value) -> Response {
    match profile(state, who, body).await {
        Ok(v) => Json(v).into_response(),
        Err(r) => r.into_response(),
    }
}

async fn profile(state: &AppState, who: &Who, body: &Value) -> Result<Value, Refusal> {
    if let Some(r) = Switch::of(state).refusal(&who.slug) {
        return Err(r);
    }
    expire_now(state);
    let lease = leases().of(&who.uid).cloned().ok_or_else(|| Refusal::new("not_attached", "you have no attach (it may have ended): call Debug attach first, with levels: [\"profile\"]"))?;
    if !lease.levels.contains(&"profile") {
        return Err(Refusal::new("level_not_granted", "this attach is observe only: Debug detach, then attach again with levels: [\"profile\"] (the person's chip shows the level)"));
    }
    let asked = text(body, "attach_id");
    if !asked.is_empty() && asked != lease.id {
        return Err(Refusal::new("not_attached", "that attach is not yours or has ended"));
    }
    let seconds = body.get("seconds").and_then(Value::as_u64).unwrap_or(DEFAULT_SECONDS).clamp(MIN_SECONDS, MAX_SECONDS);
    let mut running = Running::take().ok_or_else(|| Refusal { error: "busy", message: "another profile is running on this instance: try again when it ends".into(), retry_after_ms: Some(5_000) })?;
    let block = match crate::server::app_api::agent_block::find_agent_block_by_uid(&state.mstore, &who.uid) {
        Ok(Some(o)) => o.block.oid.clone(),
        _ => return Err(Refusal::new("no_window", "you have no pane in a window, so there is no page to profile")),
    };
    if machine_busy_now().await {
        return Err(Refusal { error: "busy", message: "the machine is busy (processor or free memory): a profile would only add to it, so try again in a few seconds".into(), retry_after_ms: Some(BUSY_RETRY_MS) });
    }
    let before = look(state, &who.uid, None).await;
    if let Err(wait_ms) = quiet_for(before.since_last_key_ms, QUIET_BEFORE_MS) {
        return Err(Refusal { error: "busy", message: "the person is typing in your window: a profile waits until they stop".into(), retry_after_ms: Some(wait_ms + 1) });
    }
    // Armed before the start is sent: a start whose answer never arrives may still have begun, and dropping this stops it.
    running.started = Some((state.clone(), block.clone(), None));
    let started = host(state, &block, "start", None).await.map_err(|e| Refusal::new("profile_failed", format!("the window did not start a profile: {e}")))?;
    let window = started["window"].as_str().map(str::to_string);
    running.started = Some((state.clone(), block.clone(), window.clone()));
    audit_note(state, &lease, &format!("profile started for up to {seconds} s"));
    let began = Instant::now();
    let early = watch_run(state, &who.uid, &lease.id, seconds, before.baseline_ms_per_s(), window.as_deref()).await;
    running.started = None;
    if early == Some(Early::AttachEnded) {
        let _ = host(state, &block, "abort", window.as_deref()).await;
        audit_note(state, &lease, "profile dropped: the attach ended during it");
        return Err(Refusal::new("not_attached", "the attach ended during the profile (Stop, the cap, or the switch in Settings): nothing is returned"));
    }
    // The safety action comes first: the attach ends even when the window cannot return what it sampled.
    if early == Some(Early::Regression) {
        for l in &leases().end(Some(&who.uid)) {
            audit(state, l, Some(Ended::Regression));
        }
    }
    let mut reduced = host(state, &block, "stop", window.as_deref()).await.map_err(|e| Refusal::new("profile_failed", format!("the window did not return the profile: {e}")))?;
    // The fuller call tree goes to a file in the attach's own folder, and the answer names the path.
    let raw_file = match reduced.as_object_mut().and_then(|o| o.remove("raw")) {
        Some(tree) => super::raw::write(&lease.id, tree).await,
        None => None,
    };
    let why = match early {
        Some(Early::PersonTyping) => Some("the person started typing in this window"),
        Some(Early::Regression) => Some("the page got slower while it was profiled, so the profile stopped and the attach ended"),
        Some(Early::MachineBusy) => Some("the machine stayed busy for 10 s, so the profile stopped"),
        _ => None,
    };
    audit_note(state, &lease, &format!("profile ended after {} s{}", began.elapsed().as_secs(), why.map_or(String::new(), |w| format!(" ({w})"))));
    Ok(json!({
        "ok": true,
        "attach_id": lease.id,
        "seconds_asked": seconds,
        "seconds_run": (began.elapsed().as_millis() as f64 / 100.0).round() / 10.0,
        "stopped_early": why,
        "detached": early == Some(Early::Regression),
        "profile": reduced,
        "raw_file": raw_file.map(|p| p.display().to_string()),
        "note": "self time per function, sampled every 1 ms in the window that holds your pane; raw_file is the fuller call tree (names, self time and samples only, kept a day); compare with an observe taken before and after",
    }))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Early {
    PersonTyping,
    AttachEnded,
    Regression,
    MachineBusy,
}

/// Waits out the run, checking each second that the attach still stands, the person is not typing and the page is not slower.
async fn watch_run(state: &AppState, uid: &str, lease_id: &str, seconds: u64, baseline: Option<f64>, window: Option<&str>) -> Option<Early> {
    let began = Instant::now();
    let mut looks: Vec<(f64, f64)> = Vec::new();
    let mut busy: Vec<bool> = Vec::new();
    let cap = Duration::from_secs(seconds);
    // The time of the last look at the keyboard: the one before the profile began (the quiet check) is this call's own start.
    let mut last_look = began;
    while began.elapsed() < cap {
        tokio::time::sleep(CHECK_EVERY.min(cap.saturating_sub(began.elapsed()))).await;
        expire_now(state);
        if leases().by_id(lease_id).is_none() {
            return Some(Early::AttachEnded);
        }
        let looked = Instant::now();
        busy.push(machine_busy());
        if busy_for(&busy, BUSY_FOR_LOOKS) {
            return Some(Early::MachineBusy);
        }
        let seen = look(state, uid, window).await;
        if typed_in_the_gap(seen.since_last_key_ms, looked.duration_since(last_look).as_millis() as u64) {
            return Some(Early::PersonTyping);
        }
        last_look = looked;
        if let Some(ms) = seen.ever_ms {
            looks.push((looked.duration_since(began).as_secs_f64(), ms));
            if regressed(baseline, &looks) {
                return Some(Early::Regression);
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_profile_waits_for_a_quiet_keyboard_and_says_for_how_long() {
        assert_eq!(quiet_for(Some(500), QUIET_BEFORE_MS), Err(2_500));
        assert_eq!(quiet_for(Some(3_000), QUIET_BEFORE_MS), Ok(()));
        assert_eq!(quiet_for(None, QUIET_BEFORE_MS), Ok(()), "no key since the page loaded, or no way to tell");
    }

    #[test]
    fn a_key_pressed_anywhere_in_the_gap_since_the_last_look_counts() {
        // Looked 1 s ago: a key 200 ms old or 1.2 s old (just after the last look, answered slowly) is in the gap; one 5 s old is not.
        assert!(typed_in_the_gap(Some(200), 1_000));
        assert!(typed_in_the_gap(Some(1_200), 1_000));
        assert!(!typed_in_the_gap(Some(5_000), 1_000));
        assert!(!typed_in_the_gap(None, 1_000));
    }

    fn looks(per_second: &[f64]) -> Vec<(f64, f64)> {
        let mut total = 0.0;
        per_second.iter().enumerate().map(|(i, ms)| { total += ms; (i as f64, total) }).collect()
    }

    #[test]
    fn a_page_that_stays_near_its_baseline_is_not_stopped() {
        // Baseline 10 ms a second, so the bar is 10 * 1.2 + 20 = 32: a steady 30 ms a second is under it.
        assert!(!regressed(Some(10.0), &looks(&[30.0; 8])));
        assert!(!regressed(Some(10.0), &looks(&[0.0; 8])));
    }

    #[test]
    fn a_page_over_the_bar_for_five_seconds_is_stopped_and_not_before() {
        // A look at second 0 and one at second 5 are the first pair a rate can be taken from.
        let slow = looks(&[0.0, 80.0, 80.0, 80.0, 80.0, 80.0, 80.0]);
        assert!(!regressed(Some(10.0), &slow[..5]), "only 4 s of looks: nothing decided");
        assert!(regressed(Some(10.0), &slow[..6]));
        assert!(regressed(Some(10.0), &slow));
    }

    #[test]
    fn one_long_frame_that_passes_is_not_a_regression_and_a_page_with_no_baseline_is_never_stopped() {
        // A 100 ms frame at one second, then calm: the last 5 s average falls back under the bar.
        assert!(!regressed(Some(0.0), &looks(&[0.0, 100.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0])));
        assert!(!regressed(None, &looks(&[500.0; 8])));
        assert!(!regressed(Some(0.0), &[]));
    }

    #[test]
    fn the_machine_must_stay_busy_for_the_whole_stretch_before_a_run_is_ended() {
        let mut busy = vec![true; 9];
        assert!(!busy_for(&busy, BUSY_FOR_LOOKS), "nine looks are not ten");
        busy.push(true);
        assert!(busy_for(&busy, BUSY_FOR_LOOKS));
        busy.insert(0, false);
        assert!(busy_for(&busy, BUSY_FOR_LOOKS), "a calm look older than the last ten does not matter");
        busy[5] = false;
        assert!(!busy_for(&busy, BUSY_FOR_LOOKS), "a calm look inside the last ten does");
        assert!(!busy_for(&[], BUSY_FOR_LOOKS));
    }

    #[test]
    fn a_look_reads_the_page_numbers_and_the_baseline_from_the_last_minute() {
        let page = json!({ "windows": [{ "snapshot": { "typing": { "since_last_key_ms": 4000 }, "frames": { "window_ms": 60000, "total_ms": 600.0, "ever_ms": 9000.0 } } }] });
        let l = Look::of(&page);
        assert_eq!(l.since_last_key_ms, Some(4000));
        assert_eq!(l.ever_ms, Some(9000.0));
        assert_eq!(l.baseline_ms_per_s(), Some(10.0));
        assert_eq!(Look::of(&json!({})).baseline_ms_per_s(), None);
    }

    #[test]
    fn only_one_profile_runs_at_a_time_and_the_next_can_start_when_it_ends() {
        // The one test that takes the process-wide switch.
        let first = Running::take();
        assert!(first.is_some());
        assert!(Running::take().is_none());
        drop(first);
        assert!(Running::take().is_some());
    }
}
