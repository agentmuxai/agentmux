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
//! - at most 30 s, and it ends with the attach (Stop, the cap, the switch in Settings) or when the caller's request is dropped.
//!
//! A profile that the host could not stop is dropped, never left running in the person's window.

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use axum::response::{IntoResponse, Response};
use axum::Json;
use serde_json::{json, Value};

use super::{expire_now, leases, page_snapshot, text, AppState, Refusal, Switch, Who, AUDIT_ACTION};

const DEFAULT_SECONDS: u64 = 10;
const MIN_SECONDS: u64 = 2;
const MAX_SECONDS: u64 = 30;
/// A profile is not started when a key was pressed more recently than this.
const QUIET_BEFORE_MS: u64 = 3_000;
/// A running profile ends early when a key is pressed within this of a check.
const STOP_IF_KEY_WITHIN_MS: u64 = 1_000;
/// How often a running profile looks at the lease and at the keyboard.
const CHECK_EVERY: Duration = Duration::from_secs(1);
/// How long the host may take to start or stop (a stalled page).
const HOST_WAIT: Duration = Duration::from_secs(12);

static RUNNING: AtomicBool = AtomicBool::new(false);

/// The one profile an instance runs at a time. While it holds a started profile, dropping it (the caller went away) stops that
/// profile in the window and throws it away.
struct Running {
    started: Option<(AppState, String)>,
}

impl Running {
    fn take() -> Option<Running> {
        RUNNING.compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire).ok().map(|_| Running { started: None })
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        if let Some((state, block)) = self.started.take() {
            tokio::spawn(async move {
                let _ = host(&state, &block, "abort").await;
            });
        }
        RUNNING.store(false, Ordering::Release);
    }
}

/// `start`, `stop` or `abort` in the window that holds `block`; the host's answer, or a short reason.
async fn host(state: &AppState, block: &str, op: &str) -> Result<Value, String> {
    super::super::ui_handlers::proxy_value(state, "attach_profile", json!({ "block_id": block, "op": op }), HOST_WAIT)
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

/// How long since the person last typed in the agent's own window, from the page's typing numbers.
async fn since_last_key(state: &AppState, uid: &str) -> Option<u64> {
    let (page, _) = page_snapshot(state, uid, &["typing".to_string()], false).await;
    page["windows"][0]["snapshot"]["typing"]["since_last_key_ms"].as_u64()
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
    if let Err(wait_ms) = quiet_for(since_last_key(state, &who.uid).await, QUIET_BEFORE_MS) {
        return Err(Refusal { error: "busy", message: "the person is typing in your window: a profile waits until they stop".into(), retry_after_ms: Some(wait_ms + 1) });
    }
    host(state, &block, "start").await.map_err(|e| Refusal::new("profile_failed", format!("the window did not start a profile: {e}")))?;
    running.started = Some((state.clone(), block.clone()));
    audit_note(state, &lease, &format!("profile started for up to {seconds} s"));
    let began = Instant::now();
    let early = watch_run(state, &who.uid, &lease.id, seconds).await;
    running.started = None;
    if early == Some(Early::AttachEnded) {
        let _ = host(state, &block, "abort").await;
        audit_note(state, &lease, "profile dropped: the attach ended during it");
        return Err(Refusal::new("not_attached", "the attach ended during the profile (Stop, the cap, or the switch in Settings): nothing is returned"));
    }
    let reduced = host(state, &block, "stop").await.map_err(|e| Refusal::new("profile_failed", format!("the window did not return the profile: {e}")))?;
    audit_note(state, &lease, &format!("profile ended after {} s{}", began.elapsed().as_secs(), early.map_or("", |_| " (the person started typing)")));
    Ok(json!({
        "ok": true,
        "attach_id": lease.id,
        "seconds_asked": seconds,
        "seconds_run": (began.elapsed().as_millis() as f64 / 100.0).round() / 10.0,
        "stopped_early": early.map(|_| "the person started typing in this window"),
        "profile": reduced,
        "note": "self time per function, sampled every 1 ms in the window that holds your pane; compare with an observe taken before and after",
    }))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Early {
    PersonTyping,
    AttachEnded,
}

/// Waits out the run, checking each second that the attach still stands and the person is not typing.
async fn watch_run(state: &AppState, uid: &str, lease_id: &str, seconds: u64) -> Option<Early> {
    let began = Instant::now();
    let cap = Duration::from_secs(seconds);
    while began.elapsed() < cap {
        tokio::time::sleep(CHECK_EVERY.min(cap.saturating_sub(began.elapsed()))).await;
        expire_now(state);
        if leases().by_id(lease_id).is_none() {
            return Some(Early::AttachEnded);
        }
        if since_last_key(state, uid).await.is_some_and(|ms| ms < STOP_IF_KEY_WITHIN_MS) {
            return Some(Early::PersonTyping);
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
    fn only_one_profile_runs_at_a_time_and_the_next_can_start_when_it_ends() {
        // The one test that takes the process-wide switch.
        let first = Running::take();
        assert!(first.is_some());
        assert!(Running::take().is_none());
        drop(first);
        assert!(Running::take().is_some());
    }
}
