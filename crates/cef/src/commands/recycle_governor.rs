// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The recycle governor: reloads an app window's page by itself when the window
//! has been idle for a while and its renderer is over budget
//! (docs/specs/SPEC_RENDERER_RECYCLE_WHEN_IDLE_2026_10_13.md §4).
//!
//! Every minute it measures each app window's renderer and picks at most one
//! window that is over budget (§4.2) and idle (§4.3). Before asking, it forces
//! a garbage collection in that window and measures again: closing many panes
//! leaves garbage a collection frees, and a reload would be wasted on it. Then
//! it sends the window `recycle:request`; the page applies the checks only it
//! can make (input in the window, a waiting agent, a modal, a drag, and every
//! recycle blocker) and either recycles itself or declines with
//! `recycle_declined`, which holds the window back for the idle time.
//!
//! A window that is only quiet and big gets the garbage collection alone: a
//! closed tool preview leaves its nodes detached until a collection frees them,
//! and nothing else triggers one while the window sits unused
//! (docs/reports/REPORT_HISTORY_OPEN_RENDERER_MEMORY_2026_11_10.md). A major
//! collection of a renderer of a gigabyte or more stops its page for half a
//! second or more, with no script and no render in the frame, so it is for a
//! window nobody is looking at: a minimized one, every `tidy_every`; or one
//! that has been out of use for `tidy_quiet_seen`, once per such stretch
//! (task #48863: a freeze about every 603 s, 10 ticks and the collection's own wait).

use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};

use crate::memory_pressure::PressureLevel;
use crate::state::AppState;

/// How often the governor looks.
const TICK: Duration = Duration::from_secs(60);

/// The thresholds of spec §4.2–§4.5.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Limits {
    /// Never recycle a renderer smaller than this.
    pub min_mb: u64,
    /// ... nor one less than this many times its baseline.
    pub growth: f64,
    /// How long a window must have been out of use.
    pub idle: Duration,
    /// The idle time under `Warn` commit pressure.
    pub idle_under_pressure: Duration,
    /// At most one recycle per window in this long.
    pub per_window: Duration,
    /// Never two windows within this long.
    pub between: Duration,
    /// A window's baseline is its size this long after its last load.
    pub baseline_after: Duration,
    /// How long a window that is not minimized must have been out of use before its garbage is collected (no
    /// reload), and then once until the window is used again: its page stops for the collection.
    pub tidy_quiet_seen: Duration,
    /// At most one such collection per minimized window in this long.
    pub tidy_every: Duration,
}

impl Limits {
    pub const SPEC: Limits = Limits {
        min_mb: 600,
        growth: 2.0,
        idle: Duration::from_secs(10 * 60),
        idle_under_pressure: Duration::from_secs(2 * 60),
        per_window: Duration::from_secs(60 * 60),
        between: Duration::from_secs(60),
        baseline_after: Duration::from_secs(60),
        tidy_quiet_seen: Duration::from_secs(10 * 60),
        tidy_every: Duration::from_secs(10 * 60),
    };

    /// The spec's limits, with test-only overrides for the memory lab
    /// (`AGENTMUX_RECYCLE_MIN_MB`, `AGENTMUX_RECYCLE_IDLE_SECS`); nothing sets
    /// them in a normal launch.
    fn from_env() -> Limits {
        let var = |name: &str| std::env::var(name).ok().and_then(|v| v.parse::<u64>().ok());
        let mut limits = Limits::SPEC;
        if let Some(mb) = var("AGENTMUX_RECYCLE_MIN_MB") {
            limits.min_mb = mb;
            limits.growth = 1.0;
        }
        if let Some(secs) = var("AGENTMUX_RECYCLE_IDLE_SECS") {
            limits.idle = Duration::from_secs(secs);
            limits.idle_under_pressure = Duration::from_secs(secs);
            limits.per_window = Duration::from_secs(secs.max(60));
        }
        limits
    }
}

/// One app window, as measured this tick.
#[derive(Debug, Clone)]
pub(crate) struct Sample {
    pub label: String,
    /// Its renderer's private memory; `None` when it can't be measured on its
    /// own (a renderer shared with another window, or Linux).
    pub mb: Option<u64>,
    pub minimized: bool,
}

/// What the governor remembers about a window between ticks.
#[derive(Debug, Clone)]
pub(crate) struct Track {
    pub loaded_at: Instant,
    pub baseline_mb: Option<u64>,
    /// The last tick the window was the active one (or when it was first seen).
    pub last_active: Instant,
    pub last_request: Option<Instant>,
    pub declined_until: Option<Instant>,
    /// How many requests the page has declined since it last loaded: a window that keeps declining is a window
    /// something holds back, and the log says so (task #47824: 79 in a row, none ever ran).
    pub declines: u32,
    /// The last time the window's garbage was collected for being quiet and big.
    pub last_tidy: Option<Instant>,
}

impl Track {
    fn new(now: Instant) -> Track {
        Track { loaded_at: now, baseline_mb: None, last_active: now, last_request: None, declined_until: None, declines: 0, last_tidy: None }
    }
}

/// How long a window must have been out of use (§4.3, §4.4).
fn idle_time(limits: &Limits, pressure: PressureLevel) -> Duration {
    if pressure == PressureLevel::Normal { limits.idle } else { limits.idle_under_pressure }
}

/// Whether `sample` is over budget (§4.2, §4.4).
fn over_budget(sample: &Sample, track: &Track, limits: &Limits, pressure: PressureLevel) -> bool {
    let Some(mb) = sample.mb else { return false };
    if mb < limits.min_mb {
        return false;
    }
    if pressure == PressureLevel::Critical {
        return true;
    }
    track.baseline_mb.is_some_and(|base| mb as f64 >= base as f64 * limits.growth)
}

/// The window to recycle now, if any: over budget, out of use for the idle
/// time, past its own and the global rate limits, not holding back after a
/// decline. The largest one when several qualify. Pure, for the tests.
pub(crate) fn decide(
    now: Instant,
    samples: &[Sample],
    tracks: &HashMap<String, Track>,
    limits: &Limits,
    pressure: PressureLevel,
    last_any_request: Option<Instant>,
) -> Option<String> {
    if last_any_request.is_some_and(|at| now.duration_since(at) < limits.between) {
        return None;
    }
    let idle_for = idle_time(limits, pressure);
    samples
        .iter()
        .filter(|s| {
            let Some(t) = tracks.get(&s.label) else { return false };
            over_budget(s, t, limits, pressure)
                && (s.minimized || now.duration_since(t.last_active) >= idle_for)
                && t.last_request.is_none_or(|at| now.duration_since(at) >= limits.per_window)
                && t.declined_until.is_none_or(|until| now >= until)
        })
        .max_by_key(|s| s.mb)
        .map(|s| s.label.clone())
}

/// The window to collect garbage in now, if any: big enough to matter (the
/// recycle floor) and one nobody is looking at. A minimized window is due again
/// `tidy_every` after its last collection. Any other window must have been out
/// of use for `tidy_quiet_seen` and is collected once until it is used again,
/// because the collection stops its page for half a second or more. The largest
/// when several qualify. Pure, for the tests.
pub(crate) fn pick_tidy(now: Instant, samples: &[Sample], tracks: &HashMap<String, Track>, limits: &Limits) -> Option<String> {
    samples
        .iter()
        .filter(|s| {
            let Some(t) = tracks.get(&s.label) else { return false };
            let due = if s.minimized {
                t.last_tidy.is_none_or(|at| now.duration_since(at) >= limits.tidy_every)
            } else {
                now.duration_since(t.last_active) >= limits.tidy_quiet_seen && t.last_tidy.is_none_or(|at| at < t.last_active)
            };
            s.mb.is_some_and(|mb| mb >= limits.min_mb) && due
        })
        .max_by_key(|s| s.mb)
        .map(|s| s.label.clone())
}

/// Bring the tracks up to this tick: new windows start now, gone ones are
/// forgotten, the active window is marked, and a baseline is taken once a
/// window has been loaded for `baseline_after`.
pub(crate) fn update_tracks(
    now: Instant,
    samples: &[Sample],
    active: &dyn Fn(&str) -> bool,
    tracks: &mut HashMap<String, Track>,
    limits: &Limits,
) {
    tracks.retain(|label, _| samples.iter().any(|s| &s.label == label));
    for s in samples {
        let t = tracks.entry(s.label.clone()).or_insert_with(|| Track::new(now));
        if active(&s.label) {
            t.last_active = now;
        }
        if t.baseline_mb.is_none() && now.duration_since(t.loaded_at) >= limits.baseline_after {
            t.baseline_mb = s.mb;
        }
    }
}

struct Governor {
    tracks: HashMap<String, Track>,
    last_any_request: Option<Instant>,
}

static GOVERNOR: LazyLock<Mutex<Governor>> =
    LazyLock::new(|| Mutex::new(Governor { tracks: HashMap::new(), last_any_request: None }));

/// The window's page (re)loaded: its old baseline no longer applies.
pub(crate) fn note_window_loaded(label: &str) {
    let mut g = GOVERNOR.lock().unwrap();
    let now = Instant::now();
    let t = g.tracks.entry(label.to_string()).or_insert_with(|| Track::new(now));
    t.loaded_at = now;
    t.baseline_mb = None;
    t.declines = 0;
}

/// `recycle_declined { label, reason }`: the page wouldn't recycle (input, a
/// waiting agent, a blocker). Leave the window alone for the idle time (the
/// same one the request used, shorter under memory pressure).
pub fn recycle_declined(args: &serde_json::Value) -> Result<serde_json::Value, String> {
    let label = args.get("label").and_then(|v| v.as_str()).ok_or("recycle_declined: label is required")?;
    let reason = args.get("reason").and_then(|v| v.as_str()).unwrap_or("");
    let limits = Limits::from_env();
    let mut declines = 0;
    if let Some(t) = GOVERNOR.lock().unwrap().tracks.get_mut(label) {
        // Nothing reloaded, so the hour-per-window limit isn't used up: the
        // window is asked again after the idle time.
        t.last_request = None;
        t.declined_until = Some(Instant::now() + idle_time(&limits, crate::memory_pressure::current_level()));
        t.declines += 1;
        declines = t.declines;
    }
    tracing::info!(target: "recycle", label, reason, declines, "[recycle] {label} declined ({declines} since it loaded): {reason}");
    Ok(serde_json::Value::Null)
}

/// The app windows the governor looks after: user windows, not pool windows,
/// floating panes, browser panes or approval windows (§4).
fn app_windows(state: &AppState) -> Vec<String> {
    let labels = {
        let st = state.host_state.lock();
        crate::reducer::live_user_window_labels(&st)
    };
    labels.into_iter().filter(|l| !state.is_approval_window(l)).collect()
}

/// Whether a native file dialog is open (it blocks the window's thread).
/// Only the Windows host tracks them.
#[cfg(target_os = "windows")]
fn host_dialog_open() -> bool {
    crate::floating_pane::host_dialog_open()
}

#[cfg(not(target_os = "windows"))]
fn host_dialog_open() -> bool {
    false
}

#[cfg(target_os = "windows")]
fn minimized(state: &AppState, label: &str) -> bool {
    use windows_sys::Win32::Foundation::HWND;
    use windows_sys::Win32::UI::WindowsAndMessaging::IsIconic;
    // SAFETY: IsIconic tolerates a stale or invalid handle (returns FALSE).
    state.window_hwnd(label).is_some_and(|h| unsafe { IsIconic(h as HWND) } != 0)
}

#[cfg(not(target_os = "windows"))]
fn minimized(_state: &AppState, _label: &str) -> bool {
    false
}

/// Force a major garbage collection in `label`'s page and wait for it.
fn collect_garbage(state: &Arc<AppState>, label: &str) {
    let Some(rt) = crate::browser_pane::auth::runtime() else { return };
    let state = Arc::clone(state);
    let label = label.to_string();
    rt.block_on(async move {
        let mut cdp = crate::browser_api::cdp::CdpSession::attach(&state, &label);
        if let Err(e) = cdp.call("HeapProfiler.collectGarbage", serde_json::json!({})).await {
            tracing::warn!(target: "recycle", label, error = %e, "[recycle] couldn't collect garbage first");
        }
    });
}

/// The window to collect in now, marked as collected. It is marked before the collection, so a window that can't be
/// reached is not retried every minute, but only when the governor is on and no native dialog is open: a skipped
/// attempt must not use up the one collection a window that can be seen gets until it is used again.
fn claim_tidy(governor: &Mutex<Governor>, limits: &Limits, samples: &[Sample], now: Instant, enabled: impl Fn() -> bool) -> Option<String> {
    let label = pick_tidy(now, samples, &governor.lock().unwrap().tracks, limits)?;
    if !enabled() {
        return None;
    }
    if let Some(t) = governor.lock().unwrap().tracks.get_mut(&label) {
        t.last_tidy = Some(now);
    }
    Some(label)
}

/// Collect garbage in the quiet window `pick_tidy` names, once per `tidy_every`. No reload: the page keeps
/// everything, and the collection frees what closed previews left detached.
fn tidy(state: &Arc<AppState>, limits: &Limits, samples: &[Sample], now: Instant, enabled: impl Fn() -> bool) {
    let Some(label) = claim_tidy(&GOVERNOR, limits, samples, now, enabled) else { return };
    let sample = samples.iter().find(|s| s.label == label);
    let before = sample.and_then(|s| s.mb);
    let minimized = sample.is_some_and(|s| s.minimized);
    let started = Instant::now();
    collect_garbage(state, &label);
    let gc_ms = started.elapsed().as_millis() as u64;
    std::thread::sleep(Duration::from_secs(2));
    let after = super::recycle::renderer_mb(state, &label);
    // gc_ms is how long the page was stopped, about: the line proves the cost and which windows pay it.
    tracing::info!(target: "recycle", label, before_mb = before, after_gc_mb = after, gc_ms, minimized, "[recycle] {label} quiet: collected garbage in {gc_ms} ms (minimized={minimized})");
}

fn tick(state: &Arc<AppState>, limits: &Limits) {
    let now = Instant::now();
    let samples: Vec<Sample> = app_windows(state)
        .into_iter()
        .map(|label| Sample { mb: super::recycle::renderer_mb(state, &label), minimized: minimized(state, &label), label })
        .collect();
    let pressure = crate::memory_pressure::current_level();
    let pick = {
        let mut g = GOVERNOR.lock().unwrap();
        update_tracks(now, &samples, &crate::input_owner::registry::is_active, &mut g.tracks, limits);
        decide(now, &samples, &g.tracks, limits, pressure, g.last_any_request)
    };
    // Read live, so turning it off takes effect at the next tick.
    let enabled = || !host_dialog_open() && crate::app::window_settings::read_window_bool_setting("window:autorecycle", true);
    let Some(label) = pick else {
        tidy(state, limits, &samples, now, enabled);
        return;
    };
    if !enabled() {
        return;
    }
    let before = samples.iter().find(|s| s.label == label).and_then(|s| s.mb);
    collect_garbage(state, &label);
    std::thread::sleep(Duration::from_secs(2));
    // The window may have come into use meanwhile (activated from the taskbar
    // makes no input in the page), or a native dialog opened: look again.
    if crate::input_owner::registry::is_active(&label) || host_dialog_open() {
        if let Some(t) = GOVERNOR.lock().unwrap().tracks.get_mut(&label) {
            t.last_active = Instant::now();
        }
        return;
    }
    let after_gc = super::recycle::renderer_mb(state, &label);
    let still_over = {
        let g = GOVERNOR.lock().unwrap();
        let sample = Sample { label: label.clone(), mb: after_gc, minimized: false };
        g.tracks.get(&label).is_some_and(|t| over_budget(&sample, t, limits, pressure))
    };
    let mut g = GOVERNOR.lock().unwrap();
    if !still_over {
        // Nothing was reloaded, so no limit is used up; only this window rests
        // for the idle time, so it isn't collected every minute.
        if let Some(t) = g.tracks.get_mut(&label) {
            t.declined_until = Some(now + idle_time(limits, pressure));
        }
        drop(g);
        tracing::info!(target: "recycle", label, before_mb = before, after_gc_mb = after_gc, "[recycle] {label} back under budget after a garbage collection");
        return;
    }
    g.last_any_request = Some(now);
    if let Some(t) = g.tracks.get_mut(&label) {
        t.last_request = Some(now);
    }
    drop(g);
    tracing::info!(target: "recycle", label, before_mb = before, after_gc_mb = after_gc, "[recycle] {label} idle and over budget: asking it to recycle");
    // The page checks its own input against the same idle time (pressure and
    // the lab's override shorten it).
    let idle_ms = idle_time(limits, pressure).as_millis() as u64;
    crate::events::emit_event_to_window(state, &label, "recycle:request", &serde_json::json!({ "reason": "idle", "idle_ms": idle_ms }));
}

/// Start the governor's thread. Runs for the life of the process.
pub fn start(state: Arc<AppState>) {
    let limits = Limits::from_env();
    let spawned = std::thread::Builder::new().name("recycle-governor".into()).spawn(move || loop {
        std::thread::sleep(TICK);
        tick(&state, &limits);
    });
    if let Err(e) = spawned {
        tracing::warn!(target: "recycle", error = %e, "[recycle] the governor didn't start");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MIN: Duration = Duration::from_secs(60);

    fn sample(label: &str, mb: u64) -> Sample {
        Sample { label: label.into(), mb: Some(mb), minimized: false }
    }

    /// A window loaded long ago with a 300 MB baseline, inactive for `idle`.
    fn track(now: Instant, idle: Duration) -> Track {
        Track {
            loaded_at: now - 3 * 60 * MIN,
            baseline_mb: Some(300),
            last_active: now - idle,
            last_request: None,
            declined_until: None,
            declines: 0,
            last_tidy: None,
        }
    }

    fn one(label: &str, t: Track) -> HashMap<String, Track> {
        HashMap::from([(label.to_string(), t)])
    }

    fn now() -> Instant {
        Instant::now() + 24 * 60 * MIN
    }

    #[test]
    fn an_idle_window_over_budget_is_recycled() {
        let n = now();
        let pick = decide(n, &[sample("main", 900)], &one("main", track(n, 11 * MIN)), &Limits::SPEC, PressureLevel::Normal, None);
        assert_eq!(pick.as_deref(), Some("main"));
    }

    #[test]
    fn under_600_mb_or_under_twice_the_baseline_is_not() {
        let n = now();
        let tracks = one("main", track(n, 11 * MIN));
        assert_eq!(decide(n, &[sample("main", 590)], &tracks, &Limits::SPEC, PressureLevel::Normal, None), None, "under 600");
        let small_base = one("main", Track { baseline_mb: Some(400), ..track(n, 11 * MIN) });
        assert_eq!(decide(n, &[sample("main", 700)], &small_base, &Limits::SPEC, PressureLevel::Normal, None), None, "under 2x");
        let no_base = one("main", Track { baseline_mb: None, ..track(n, 11 * MIN) });
        assert_eq!(decide(n, &[sample("main", 900)], &no_base, &Limits::SPEC, PressureLevel::Normal, None), None, "no baseline yet");
    }

    #[test]
    fn a_window_in_use_in_the_last_10_minutes_is_not_unless_minimized() {
        let n = now();
        let tracks = one("main", track(n, 9 * MIN));
        assert_eq!(decide(n, &[sample("main", 900)], &tracks, &Limits::SPEC, PressureLevel::Normal, None), None);
        let min = Sample { minimized: true, ..sample("main", 900) };
        assert_eq!(decide(n, &[min], &tracks, &Limits::SPEC, PressureLevel::Normal, None).as_deref(), Some("main"));
    }

    #[test]
    fn rate_limits_and_a_decline_hold_it_back() {
        let n = now();
        let recent = one("main", Track { last_request: Some(n - 30 * MIN), ..track(n, 11 * MIN) });
        assert_eq!(decide(n, &[sample("main", 900)], &recent, &Limits::SPEC, PressureLevel::Normal, None), None, "once an hour");
        let tracks = one("main", track(n, 11 * MIN));
        assert_eq!(decide(n, &[sample("main", 900)], &tracks, &Limits::SPEC, PressureLevel::Normal, Some(n - Duration::from_secs(30))), None, "another window 30 s ago");
        let declined = one("main", Track { declined_until: Some(n + MIN), ..track(n, 11 * MIN) });
        assert_eq!(decide(n, &[sample("main", 900)], &declined, &Limits::SPEC, PressureLevel::Normal, None), None, "declined");
    }

    #[test]
    fn an_unmeasured_renderer_is_never_picked() {
        let n = now();
        let s = Sample { mb: None, ..sample("main", 0) };
        assert_eq!(decide(n, &[s], &one("main", track(n, 11 * MIN)), &Limits::SPEC, PressureLevel::Normal, None), None);
    }

    #[test]
    fn pressure_shortens_the_idle_time_and_critical_drops_the_growth_rule() {
        let n = now();
        let tracks = one("main", track(n, 3 * MIN));
        assert_eq!(decide(n, &[sample("main", 900)], &tracks, &Limits::SPEC, PressureLevel::Normal, None), None);
        assert_eq!(decide(n, &[sample("main", 900)], &tracks, &Limits::SPEC, PressureLevel::Warn, None).as_deref(), Some("main"));
        let big_base = one("main", Track { baseline_mb: Some(500), ..track(n, 3 * MIN) });
        assert_eq!(decide(n, &[sample("main", 700)], &big_base, &Limits::SPEC, PressureLevel::Warn, None), None, "Warn keeps 2x");
        assert_eq!(decide(n, &[sample("main", 700)], &big_base, &Limits::SPEC, PressureLevel::Critical, None).as_deref(), Some("main"), "Critical drops it");
    }

    #[test]
    fn a_big_window_out_of_use_for_a_while_gets_its_garbage_collected_before_the_idle_time_to_recycle() {
        let n = now();
        let quiet = one("main", track(n, 2 * MIN));
        assert_eq!(decide(n, &[sample("main", 900)], &quiet, &Limits::SPEC, PressureLevel::Normal, None), None, "not idle enough to recycle");
        assert_eq!(pick_tidy(n, &[sample("main", 900)], &quiet, &Limits::SPEC), None, "a window someone may be looking at waits");
        let longer = one("main", track(n, Limits::SPEC.tidy_quiet_seen));
        assert_eq!(pick_tidy(n, &[sample("main", 900)], &longer, &Limits::SPEC).as_deref(), Some("main"));
    }

    #[test]
    fn no_collection_for_a_small_window_one_in_use_or_one_just_collected() {
        let n = now();
        let quiet = one("main", track(n, 11 * MIN));
        assert_eq!(pick_tidy(n, &[sample("main", 590)], &quiet, &Limits::SPEC), None, "under the floor");
        let in_use = one("main", track(n, Duration::from_secs(30)));
        assert_eq!(pick_tidy(n, &[sample("main", 900)], &in_use, &Limits::SPEC), None, "used 30 s ago");
        let unmeasured = Sample { mb: None, ..sample("main", 0) };
        assert_eq!(pick_tidy(n, &[unmeasured], &quiet, &Limits::SPEC), None);
    }

    #[test]
    fn a_window_that_can_be_seen_is_collected_once_until_it_is_used_again() {
        let n = now();
        let done = one("main", Track { last_tidy: Some(n - 2 * MIN), ..track(n, 13 * MIN) });
        assert_eq!(pick_tidy(n, &[sample("main", 900)], &done, &Limits::SPEC), None, "collected in this stretch");
        let later = n + 30 * MIN;
        assert_eq!(pick_tidy(later, &[sample("main", 900)], &done, &Limits::SPEC), None, "still the same stretch, 30 min on");
        let used_since = one("main", Track { last_tidy: Some(n - 15 * MIN), ..track(n, 11 * MIN) });
        assert_eq!(pick_tidy(n, &[sample("main", 900)], &used_since, &Limits::SPEC).as_deref(), Some("main"), "used after the last one, quiet again");
    }

    #[test]
    fn a_skipped_collection_does_not_use_up_the_one_a_window_in_view_gets() {
        let n = now();
        let gov = Mutex::new(Governor { tracks: one("main", track(n, 11 * MIN)), last_any_request: None });
        let samples = [sample("main", 900)];
        assert_eq!(claim_tidy(&gov, &Limits::SPEC, &samples, n, || false), None, "recycling off or a dialog open");
        assert_eq!(gov.lock().unwrap().tracks["main"].last_tidy, None, "nothing marked");
        assert_eq!(claim_tidy(&gov, &Limits::SPEC, &samples, n + MIN, || true).as_deref(), Some("main"), "on again: collected");
        assert_eq!(claim_tidy(&gov, &Limits::SPEC, &samples, n + 2 * MIN, || true), None, "and then not again");
    }

    #[test]
    fn a_minimized_window_is_collected_at_once_and_every_ten_minutes() {
        let n = now();
        let min = |mb| Sample { minimized: true, ..sample("main", mb) };
        let in_use = one("main", track(n, Duration::from_secs(30)));
        assert_eq!(pick_tidy(n, &[min(900)], &in_use, &Limits::SPEC).as_deref(), Some("main"), "nobody sees it");
        let done = one("main", Track { last_tidy: Some(n - 5 * MIN), ..track(n, 2 * MIN) });
        assert_eq!(pick_tidy(n, &[min(900)], &done, &Limits::SPEC), None, "collected 5 min ago");
        let again = one("main", Track { last_tidy: Some(n - 10 * MIN), ..track(n, 2 * MIN) });
        assert_eq!(pick_tidy(n, &[min(900)], &again, &Limits::SPEC).as_deref(), Some("main"), "10 min later");
    }

    #[test]
    fn of_several_quiet_windows_the_largest_is_collected_first() {
        let n = now();
        let tracks = HashMap::from([("main".to_string(), track(n, 11 * MIN)), ("window-2".to_string(), track(n, 11 * MIN))]);
        assert_eq!(pick_tidy(n, &[sample("main", 700), sample("window-2", 1200)], &tracks, &Limits::SPEC).as_deref(), Some("window-2"));
    }

    #[test]
    fn of_several_the_largest_goes_first() {
        let n = now();
        let tracks = HashMap::from([("main".to_string(), track(n, 11 * MIN)), ("window-2".to_string(), track(n, 11 * MIN))]);
        let pick = decide(n, &[sample("main", 700), sample("window-2", 1200)], &tracks, &Limits::SPEC, PressureLevel::Normal, None);
        assert_eq!(pick.as_deref(), Some("window-2"));
    }

    #[test]
    fn a_decline_holds_the_window_back_for_the_idle_time_not_the_hour() {
        let label = "governor-test-decline";
        let asked = Instant::now();
        GOVERNOR.lock().unwrap().tracks.insert(label.to_string(), Track { last_request: Some(asked), ..track(asked, 11 * MIN) });
        recycle_declined(&serde_json::json!({ "label": label, "reason": "a dialog is open" })).unwrap();
        let t = GOVERNOR.lock().unwrap().tracks.remove(label).unwrap();
        assert_eq!(t.last_request, None, "the hour isn't used up");
        let until = t.declined_until.expect("held back");
        assert!(until <= Instant::now() + Limits::SPEC.idle, "for the idle time at most");
        assert_eq!(t.declines, 1);
    }

    #[test]
    fn declines_are_counted_until_the_page_loads_again() {
        let label = "governor-test-decline-count";
        GOVERNOR.lock().unwrap().tracks.insert(label.to_string(), track(Instant::now(), 11 * MIN));
        for _ in 0..3 {
            recycle_declined(&serde_json::json!({ "label": label, "reason": "a dialog is open" })).unwrap();
        }
        assert_eq!(GOVERNOR.lock().unwrap().tracks[label].declines, 3);
        note_window_loaded(label);
        let t = GOVERNOR.lock().unwrap().tracks.remove(label).unwrap();
        assert_eq!(t.declines, 0, "a recycle or reload starts the count again");
    }

    #[test]
    fn tracks_follow_the_windows_and_take_a_baseline_after_a_minute() {
        let start = Instant::now();
        let mut tracks = HashMap::new();
        let inactive = |_: &str| false;
        update_tracks(start, &[sample("main", 250)], &inactive, &mut tracks, &Limits::SPEC);
        assert_eq!(tracks["main"].baseline_mb, None, "not before a minute");
        update_tracks(start + MIN, &[sample("main", 280)], &inactive, &mut tracks, &Limits::SPEC);
        assert_eq!(tracks["main"].baseline_mb, Some(280));
        update_tracks(start + 2 * MIN, &[sample("main", 900)], &inactive, &mut tracks, &Limits::SPEC);
        assert_eq!(tracks["main"].baseline_mb, Some(280), "kept until the next load");
        let active = |l: &str| l == "main";
        update_tracks(start + 3 * MIN, &[sample("main", 900)], &active, &mut tracks, &Limits::SPEC);
        assert_eq!(tracks["main"].last_active, start + 3 * MIN);
        update_tracks(start + 4 * MIN, &[], &inactive, &mut tracks, &Limits::SPEC);
        assert!(tracks.is_empty(), "a closed window is forgotten");
    }
}
