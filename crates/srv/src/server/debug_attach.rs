// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The routes of the `Debug` tool (docs/specs/SPEC_ATTACH_TO_LIVE_INSTANCE_2026_12_19.md): an agent attaches, read-only, to
//! the running instance and reads the numbers it keeps while the person works.
//!
//!   POST /api/v1/debug/{attach,status,observe,profile,detach}  { agent_id, attach_id?, reason?, minutes?, levels?, groups?, seconds? }
//!   GET  /api/v1/debug-attach/state                    what the status-bar chip shows (the person's window polls it)
//!   POST /api/v1/debug-attach/stop                     the chip's Stop: ends every attach (refused to an agent's token)
//!
//! Only the lease lives here: who is attached, until when, and the audit line of each. What an observe reads is the page's
//! own allow-listed snapshot (frontend/perf/attach.ts, through the host's `attach_observe`) and the processes' load
//! (`processes.rs`): counts, durations and sizes, never text. Nothing here changes anything the person has, and nothing is
//! driven: this slice has no input, no profile and no probe window.

use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

use axum::extract::{Path, State};
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde_json::{json, Value};

use super::caller::Caller;
use super::zoom::{refuse, text};
use super::AppState;

/// An attach lasts at most this long; there is no renewal, only a new attach, which the person's chip shows.
const MAX_MINUTES: u64 = 60;
const DEFAULT_MINUTES: u64 = 30;
/// At most this many attaches on the instance (one per agent).
const MAX_ATTACHES: usize = 2;
/// An agent may observe at most once in this long: a snapshot is counter reads, but the page answers on its main thread.
const OBSERVE_GAP: Duration = Duration::from_secs(1);
/// How often a lease is checked for its end (the cap, or the agent's pane gone).
const WATCH_EVERY: Duration = Duration::from_secs(5);
/// The levels an attach may ask for in this slice; `observe` is always held and is the default.
const LEVELS: &[&str] = &["observe", "profile"];
/// The groups an observe may ask for: the page's (frontend/perf/attach.ts) and srv's own.
const PAGE_GROUPS: &[&str] = &["frames", "typing", "census", "ipc", "page"];
/// srv's own groups: the processes' load (`debug_attach_processes.rs`), the per-command counters of the reply path
/// (`backend::rpc::command_stats`, counted from when the first attach began) and the sizes of what srv holds
/// (`debug_attach_state.rs`).
const SRV_GROUPS: &[&str] = &["processes", "commands", "state"];
const AUDIT_ACTION: &str = "debug_attach";
/// The settings that switch attaches off: all of them (default on), and the agents (by id) that may not attach.
const SETTING_ENABLED: &str = "debug:attach:enabled";
const SETTING_BLOCKED: &str = "debug:attach:blocked";
/// The longest reason the audit line keeps.
const REASON_MAX: usize = 200;

/// One attach.
#[derive(Debug, Clone)]
struct Lease {
    id: String,
    uid: String,
    slug: String,
    name: String,
    reason: String,
    started_ms: i64,
    started: Instant,
    expires: Instant,
    last_observe: Option<Instant>,
    observes: u32,
    /// What the agent asked for at attach and may use: `observe`, and `profile` when asked. Never raised later.
    levels: Vec<&'static str>,
}

/// The agent a call acts for.
struct Who {
    uid: String,
    slug: String,
    name: String,
}

/// How an attach ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Ended {
    /// The cap ran out.
    Expired,
    /// The agent detached.
    Detached,
    /// The person pressed Stop.
    Stopped,
    /// The agent's pane closed or the agent stopped.
    AgentGone,
    /// The person switched attaches off in Settings (for everyone, or for this agent).
    Switched,
    /// The page got slower while a profile ran (`debug_attach_profile.rs`): the profile was stopped and the attach ended.
    Regression,
}

impl Ended {
    fn why(self) -> &'static str {
        match self {
            Ended::Expired => "the cap ran out",
            Ended::Detached => "the agent detached",
            Ended::Stopped => "stopped by the person",
            Ended::AgentGone => "the agent's pane closed or the agent stopped",
            Ended::Switched => "attaches were switched off in Settings",
            Ended::Regression => "the page slowed while it was profiled",
        }
    }
}

/// The person's switch for attaches (Settings): off for everyone, or for the agents named.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Switch {
    enabled: bool,
    blocked: Vec<String>,
}

impl Switch {
    fn from_extra(extra: &std::collections::HashMap<String, Value>) -> Self {
        let blocked = extra
            .get(SETTING_BLOCKED)
            .and_then(Value::as_array)
            .map(|ids| ids.iter().filter_map(Value::as_str).map(|id| id.trim().to_lowercase()).filter(|id| !id.is_empty()).collect())
            .unwrap_or_default();
        Switch { enabled: extra.get(SETTING_ENABLED).and_then(Value::as_bool).unwrap_or(true), blocked }
    }

    fn of(state: &AppState) -> Self {
        Self::from_extra(&state.config_watcher.get_settings().extra)
    }

    /// Whether the agent `slug` may hold an attach now.
    fn allows(&self, slug: &str) -> bool {
        self.enabled && !self.blocked.iter().any(|b| b.eq_ignore_ascii_case(slug))
    }

    /// What an agent is told when it may not: it is the person's choice, so it carries on without.
    fn refusal(&self, slug: &str) -> Option<Refusal> {
        if self.allows(slug) {
            return None;
        }
        let who = if self.enabled { "for you" } else { "for every agent" };
        Some(Refusal::new("switched_off", format!("the person switched Debug attach off {who} in Settings: carry on without it (read the logs and the code), and do not ask them to turn it back on unless the task needs it")))
    }
}

/// A call that is refused: the error name the agent reads, what to do, and when to retry if that helps.
#[derive(Debug, PartialEq, Eq)]
struct Refusal {
    error: &'static str,
    message: String,
    retry_after_ms: Option<u64>,
}

impl Refusal {
    fn new(error: &'static str, message: impl Into<String>) -> Self {
        Refusal { error, message: message.into(), retry_after_ms: None }
    }
    fn into_response(self) -> Response {
        refuse(self.error, self.message, self.retry_after_ms.map_or_else(|| json!({}), |ms| json!({ "retry_after_ms": ms })))
    }
}

/// Every attach on the instance. In memory only: an instance that closes or upgrades ends them all.
struct Leases {
    list: Vec<Lease>,
}

impl Leases {
    /// The attaches whose time is up, taken out.
    fn expire(&mut self, now: Instant) -> Vec<Lease> {
        let (gone, kept): (Vec<Lease>, Vec<Lease>) = std::mem::take(&mut self.list).into_iter().partition(|l| l.expires <= now);
        self.list = kept;
        self.count_commands();
        gone
    }

    /// An attach for `who`: the one it already has (an attach is not renewed), or a new one of `minutes` (default 30, at most 60).
    fn grant(&mut self, who: &Who, reason: &str, minutes: Option<u64>, now: Instant, now_ms: i64, id: String) -> Result<(Lease, bool), Refusal> {
        if let Some(l) = self.list.iter().find(|l| l.uid == who.uid) {
            return Ok((l.clone(), true));
        }
        if self.list.len() >= MAX_ATTACHES {
            return Err(Refusal::new("cap_reached", format!("{MAX_ATTACHES} agents are attached to this instance already: try again when one ends (Debug status shows nothing of theirs)")));
        }
        let minutes = minutes.unwrap_or(DEFAULT_MINUTES).clamp(1, MAX_MINUTES);
        let lease = Lease {
            id,
            uid: who.uid.clone(),
            slug: who.slug.clone(),
            name: who.name.clone(),
            reason: reason.chars().take(REASON_MAX).collect(),
            started_ms: now_ms,
            started: now,
            expires: now + Duration::from_secs(minutes * 60),
            last_observe: None,
            observes: 0,
            levels: vec!["observe"],
        };
        self.list.push(lease.clone());
        self.count_commands();
        Ok((lease, false))
    }

    /// The attach `id` of the agent `uid`, counted as an observe at `now`; refused when it is not that agent's or the last observe was too recent.
    fn observe(&mut self, id: &str, uid: &str, now: Instant) -> Result<Lease, Refusal> {
        let Some(l) = self.list.iter_mut().find(|l| l.uid == uid && (id.is_empty() || l.id == id)) else {
            return Err(Refusal::new("not_attached", "you have no attach (it may have ended): call Debug attach first"));
        };
        if let Some(last) = l.last_observe.filter(|t| now.duration_since(*t) < OBSERVE_GAP) {
            let wait = OBSERVE_GAP - now.duration_since(last);
            return Err(Refusal { error: "rate_limited", message: "observe at most once a second: wait and try again".into(), retry_after_ms: Some(wait.as_millis() as u64 + 1) });
        }
        l.last_observe = Some(now);
        l.observes += 1;
        Ok(l.clone())
    }

    /// The attach of the agent `uid`, if any.
    fn of(&self, uid: &str) -> Option<&Lease> {
        self.list.iter().find(|l| l.uid == uid)
    }

    /// Takes out the attach of `uid`, or every attach when `uid` is `None`.
    fn end(&mut self, uid: Option<&str>) -> Vec<Lease> {
        let (gone, kept): (Vec<Lease>, Vec<Lease>) = std::mem::take(&mut self.list).into_iter().partition(|l| uid.is_none_or(|u| l.uid == u));
        self.list = kept;
        self.count_commands();
        gone
    }

    /// Takes out the attaches of agents the switch no longer allows.
    fn end_switched(&mut self, switch: &Switch) -> Vec<Lease> {
        let (kept, gone): (Vec<Lease>, Vec<Lease>) = std::mem::take(&mut self.list).into_iter().partition(|l| switch.allows(&l.slug));
        self.list = kept;
        self.count_commands();
        gone
    }

    /// The reply path counts its commands while anyone is attached, and not otherwise (nothing is kept when nobody reads it).
    fn count_commands(&self) {
        crate::backend::rpc::command_stats::set_on(!self.list.is_empty());
    }

    /// Sets the levels of the attach of `uid` (at the moment it is granted, never after).
    fn set_levels(&mut self, uid: &str, levels: &[&'static str]) {
        if let Some(l) = self.list.iter_mut().find(|l| l.uid == uid) {
            l.levels = levels.to_vec();
        }
    }

    /// The attach `id`, if it still exists.
    fn by_id(&self, id: &str) -> Option<&Lease> {
        self.list.iter().find(|l| l.id == id)
    }
}

static LEASES: Mutex<Leases> = Mutex::new(Leases { list: Vec::new() });

fn leases() -> MutexGuard<'static, Leases> {
    LEASES.lock().unwrap_or_else(|e| e.into_inner())
}

fn seconds_left(l: &Lease, now: Instant) -> u64 {
    l.expires.saturating_duration_since(now).as_secs()
}

/// A line of the audit record: who attached, at which levels, why it ended, how many observes. No snapshot data.
fn audit(state: &AppState, l: &Lease, ended: Option<Ended>) {
    let request_id = uuid::Uuid::new_v4().to_string();
    let block_id = state.reactive_handler.block_for_uid(&l.uid).unwrap_or_default();
    let note = match ended {
        None => format!("attached at {} for up to {} min; reason: {}", l.levels.join(" and "), l.expires.duration_since(l.started).as_secs() / 60, l.reason),
        Some(e) => format!("attach ended: {}; observes: {}; ran {} s; started at {} ms; reason: {}", e.why(), l.observes, Instant::now().duration_since(l.started).as_secs(), l.started_ms, l.reason),
    };
    tracing::info!(agent = %l.slug, attach_id = %l.id, "[debug-attach] {note}");
    state.reactive_handler.log_fleet_action_audit(Some(&l.slug), &l.slug, &block_id, AUDIT_ACTION, true, None, &request_id, Some(&note));
    // Every attach that begins or ends is audited here, so this is the one place the chip is told the set changed.
    state.broker.publish_event::<crate::backend::mps_events::DebugAttachChanged>(&(), vec![], 0);
}

/// Ends and audits what is over (the cap), and what the agent no longer holds a pane for.
fn sweep(state: &AppState, id: &str) -> bool {
    expire_now(state);
    let uid = leases().by_id(id).map(|l| l.uid.clone());
    let Some(uid) = uid else { return false };
    let has_pane = matches!(super::app_api::agent_block::find_agent_block_by_uid(&state.mstore, &uid), Ok(Some(_)));
    if has_pane {
        return true;
    }
    let gone = leases().end(Some(&uid));
    for l in &gone {
        audit(state, l, Some(Ended::AgentGone));
    }
    false
}

/// Ends and audits the attaches whose time is up. Every call that reads the table does it first, so an attach never outlives its cap.
fn expire_now(state: &AppState) {
    let expired = leases().expire(Instant::now());
    for l in &expired {
        audit(state, l, Some(Ended::Expired));
    }
    // The person's switch is read each time, so turning attaches off in Settings ends them within the watcher's 5 seconds.
    let switched = leases().end_switched(&Switch::of(state));
    for l in &switched {
        audit(state, l, Some(Ended::Switched));
    }
}

/// Watches one attach until it ends, so the cap and the agent's going away are acted on though nobody calls.
fn watch(state: AppState, id: String) {
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(WATCH_EVERY).await;
            if !sweep(&state, &id) {
                break;
            }
        }
    });
}

fn forbid(e: &str) -> Response {
    (axum::http::StatusCode::FORBIDDEN, Json(json!({ "error": e }))).into_response()
}

/// Who the call acts for: the agent the token names, which must answer to the `agent_id` the body claims.
async fn who_of(state: &AppState, caller: Option<&Caller>, body: &Value) -> Result<Who, Response> {
    let Some(uid) = caller.and_then(Caller::uid).map(str::to_string) else {
        return Err(forbid("FORBIDDEN: this acts for an agent, so the request must carry that agent's token"));
    };
    let claimed = text(body, "agent_id");
    let proven = {
        let (mstore, uid) = (state.mstore.clone(), uid.clone());
        tokio::task::spawn_blocking(move || super::actor::proven_slug(&mstore, &uid, &claimed)).await.ok().flatten()
    };
    let Some(slug) = proven else { return Err(forbid("FORBIDDEN: the token's agent doesn't answer to that agent_id")) };
    let name = super::ui_shortcuts::agent_name(&slug);
    Ok(Who { uid, slug, name })
}

pub(crate) async fn handle_debug(State(state): State<AppState>, caller: Option<axum::Extension<Caller>>, Path(action): Path<String>, Json(body): Json<Value>) -> Response {
    let who = match who_of(&state, caller.as_deref(), &body).await {
        Ok(w) => w,
        Err(r) => return r,
    };
    match action.as_str() {
        "attach" => attach(&state, &who, &body),
        "status" => status(&state, &who),
        "observe" => observe(&state, &who, &body).await,
        "detach" => detach(&state, &who),
        "profile" => profile::run(&state, &who, &body).await,
        "probe_open" | "probe_run" | "probe_close" => {
            Refusal::new("not_available", "probe is not available yet: Debug attach gives observe and profile, which read the page's timings, re-run counts, stalls, process load and where the main thread's time goes").into_response()
        }
        other => Refusal::new("not_found", format!("Debug has no action {other:?}; use attach, status, observe, profile or detach")).into_response(),
    }
}

#[path = "debug_attach_profile.rs"]
mod profile;
#[path = "debug_attach_raw.rs"]
mod raw;
#[path = "debug_attach_state.rs"]
mod state_sizes;

/// The levels named in the body: `observe` (the default, always held) and `profile`; probe comes later.
fn levels_asked(body: &Value) -> Result<Vec<&'static str>, Refusal> {
    let Some(list) = body.get("levels").filter(|v| !v.is_null()) else { return Ok(vec!["observe"]) };
    let names: Vec<&str> = list.as_array().map(|a| a.iter().filter_map(Value::as_str).collect()).unwrap_or_default();
    if names.is_empty() || names.iter().any(|n| !LEVELS.contains(n)) {
        return Err(Refusal::new("not_available", "levels: observe and profile are available (probe comes later)"));
    }
    Ok(LEVELS.iter().copied().filter(|l| *l == "observe" || names.contains(l)).collect())
}

fn attach(state: &AppState, who: &Who, body: &Value) -> Response {
    if let Some(r) = Switch::of(state).refusal(&who.slug) {
        return r.into_response();
    }
    let levels = match levels_asked(body) {
        Ok(l) => l,
        Err(r) => return r.into_response(),
    };
    expire_now(state);
    let minutes = body.get("minutes").and_then(Value::as_u64);
    let reason = text(body, "reason");
    let granted = leases().grant(who, &reason, minutes, Instant::now(), chrono::Utc::now().timestamp_millis(), uuid::Uuid::new_v4().to_string());
    match granted {
        Err(r) => r.into_response(),
        Ok((mut lease, existing)) => {
            if !existing {
                leases().set_levels(&who.uid, &levels);
                lease.levels = levels;
                audit(state, &lease, None);
                watch(state.clone(), lease.id.clone());
            }
            Json(lease_json(&lease, existing)).into_response()
        }
    }
}

fn lease_json(l: &Lease, existing: bool) -> Value {
    json!({
        "ok": true,
        "attach_id": l.id,
        "levels": l.levels,
        "already_attached": existing,
        "seconds_left": seconds_left(l, Instant::now()),
        "caps": { "max_minutes": MAX_MINUTES, "observe_gap_ms": OBSERVE_GAP.as_millis() as u64 },
        "groups": PAGE_GROUPS.iter().chain(SRV_GROUPS).copied().collect::<Vec<&str>>(),
        "note": "the person sees a chip in the status bar and can end this with Stop; it ends by itself at the cap",
    })
}

fn status(state: &AppState, who: &Who) -> Response {
    expire_now(state);
    let now = Instant::now();
    let all = leases();
    match all.of(&who.uid) {
        Some(l) => Json(json!({ "ok": true, "attached": true, "attach_id": l.id, "levels": l.levels, "seconds_left": seconds_left(l, now), "observes": l.observes })).into_response(),
        None => Json(json!({ "ok": true, "attached": false, "message": "no attach: it ended (the cap, Stop, or a detach) or was never made" })).into_response(),
    }
}

fn detach(state: &AppState, who: &Who) -> Response {
    let ended = leases().end(Some(&who.uid));
    for l in &ended {
        audit(state, l, Some(Ended::Detached));
    }
    Json(json!({ "ok": true, "detached": !ended.is_empty() })).into_response()
}

/// The groups of a request, split into the page's and srv's own: those named, or all of them; a name that is not a group is a
/// mistake, not skipped.
fn groups_asked(body: &Value) -> Result<(Vec<String>, Vec<&'static str>), Refusal> {
    let named: Vec<String> = body.get("groups").and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect()).unwrap_or_default();
    if let Some(bad) = named.iter().find(|g| !PAGE_GROUPS.contains(&g.as_str()) && !SRV_GROUPS.contains(&g.as_str())) {
        return Err(Refusal::new("not_found", format!("{bad:?} is not a group: use {} or {}", PAGE_GROUPS.join(", "), SRV_GROUPS.join(", "))));
    }
    let srv: Vec<&'static str> = SRV_GROUPS.iter().copied().filter(|g| named.is_empty() || named.iter().any(|n| n == g)).collect();
    let page: Vec<String> = named.into_iter().filter(|g| !SRV_GROUPS.contains(&g.as_str())).collect();
    Ok((page, srv))
}

async fn observe(state: &AppState, who: &Who, body: &Value) -> Response {
    if let Some(r) = Switch::of(state).refusal(&who.slug) {
        return r.into_response();
    }
    let (page_groups, srv_groups) = match groups_asked(body) {
        Ok(g) => g,
        Err(r) => return r.into_response(),
    };
    let asked_id = text(body, "attach_id");
    expire_now(state);
    let observed = leases().observe(&asked_id, &who.uid, Instant::now());
    let lease = match observed {
        Ok(l) => l,
        Err(r) => return r.into_response(),
    };
    // The page's part is wanted when a page group is named, or when none is (then everything is).
    let want_page = !page_groups.is_empty() || body.get("groups").and_then(Value::as_array).is_none_or(|a| a.is_empty());
    let mut out = json!({ "ok": true, "attach_id": lease.id, "seconds_left": seconds_left(&lease, Instant::now()) });
    if want_page {
        // Every window of the instance by default; `windows: "own"` reads only the one that holds the agent's pane.
        let all = text(body, "windows") != "own";
        let (page, error) = page_snapshot(state, &lease.uid, &page_groups, all).await;
        match error {
            Some(e) => out["windows_error"] = json!(e),
            None => out["windows"] = page["windows"].clone(),
        }
    }
    if srv_groups.contains(&"processes") {
        out["processes"] = super::debug_attach_processes::sample().await;
    }
    if srv_groups.contains(&"state") {
        out["state"] = state_sizes::sizes(state).await;
    }
    if srv_groups.contains(&"commands") {
        out["commands"] = crate::backend::rpc::command_stats::snapshot().unwrap_or_else(|| json!({ "available": false }));
    }
    Json(out).into_response()
}

/// The snapshots of the windows (the one that holds the agent's own pane, and with `all` the others), or the reason there are none
/// (a short phrase, never page text).
async fn page_snapshot(state: &AppState, uid: &str, groups: &[String], all: bool) -> (Value, Option<String>) {
    page_snapshot_in(state, uid, groups, all, None).await
}

/// The body of the host's `attach_observe`: `window`, when given, pins the read to that window (the label a profile started in).
fn observe_body(block: &str, groups: &[String], all: bool, window: Option<&str>) -> Value {
    json!({ "block_id": block, "groups": groups, "all": all, "window": window })
}

/// [`page_snapshot`], read in the window named `window` when one is (a profile watches the window it runs in, not the pane's current one).
async fn page_snapshot_in(state: &AppState, uid: &str, groups: &[String], all: bool, window: Option<&str>) -> (Value, Option<String>) {
    let block = match super::app_api::agent_block::find_agent_block_by_uid(&state.mstore, uid) {
        Ok(Some(o)) => o.block.oid.clone(),
        _ => return (Value::Null, Some("you have no pane in a window, so there is no page to read".into())),
    };
    match super::ui_handlers::proxy_value(state, "attach_observe", observe_body(&block, groups, all, window), Duration::from_secs(25)).await {
        Ok(v) => (v, None),
        Err((_, e)) => (Value::Null, Some(e.chars().take(160).collect())),
    }
}

/// `GET /api/v1/debug-attach/state`: what the chip shows. Names the agents and the time left; never a reason or an id.
pub(crate) async fn handle_state(State(state): State<AppState>) -> Response {
    expire_now(&state);
    let now = Instant::now();
    let rows: Vec<Value> = leases().list.iter().map(|l| json!({ "agent": l.name, "levels": l.levels, "seconds_left": seconds_left(l, now) })).collect();
    Json(json!({ "ok": true, "attached": !rows.is_empty(), "leases": rows })).into_response()
}

/// `POST /api/v1/debug-attach/stop`: the chip's Stop. It ends every attach at once. A request that carries an agent's token is refused:
/// ending an attach is the person's, and an agent has its own `detach`.
pub(crate) async fn handle_stop(State(state): State<AppState>, caller: Option<axum::Extension<Caller>>) -> Response {
    if caller.as_deref().and_then(Caller::uid).is_some() {
        return forbid("FORBIDDEN: Stop is the person's; an agent ends its own attach with Debug detach");
    }
    let ended = leases().end(None);
    for l in &ended {
        audit(&state, l, Some(Ended::Stopped));
    }
    Json(json!({ "ok": true, "stopped": ended.len() })).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn who(n: &str) -> Who {
        Who { uid: format!("uid-{n}"), slug: n.to_string(), name: n.to_uppercase() }
    }

    fn empty() -> Leases {
        Leases { list: Vec::new() }
    }

    #[test]
    fn an_observe_names_a_window_only_when_pinned() {
        let groups = vec!["frames".to_string()];
        assert_eq!(observe_body("b", &groups, false, None)["window"], Value::Null);
        assert_eq!(observe_body("b", &groups, false, Some("main-2"))["window"], "main-2");
    }

    #[test]
    fn an_attach_is_granted_once_per_agent_and_not_renewed() {
        let (mut all, now) = (empty(), Instant::now());
        let (first, existing) = all.grant(&who("a"), "task 1", Some(10), now, 0, "id1".into()).unwrap();
        assert!(!existing);
        let (again, existing) = all.grant(&who("a"), "task 1", Some(50), now + Duration::from_secs(60), 0, "id2".into()).unwrap();
        assert!(existing, "a second attach is the first");
        assert_eq!((again.id, again.expires), (first.id, first.expires), "no renewal");
    }

    #[test]
    fn the_cap_is_sixty_minutes_and_two_agents() {
        let (mut all, now) = (empty(), Instant::now());
        let (l, _) = all.grant(&who("a"), "", Some(10_000), now, 0, "x".into()).unwrap();
        assert_eq!(l.expires.duration_since(now), Duration::from_secs(MAX_MINUTES * 60));
        all.grant(&who("b"), "", None, now, 0, "y".into()).unwrap();
        let refused = all.grant(&who("c"), "", None, now, 0, "z".into()).unwrap_err();
        assert_eq!(refused.error, "cap_reached");
        let (d, _) = empty().grant(&who("d"), "", None, now, 0, "w".into()).unwrap();
        assert_eq!(d.expires.duration_since(now), Duration::from_secs(DEFAULT_MINUTES * 60));
    }

    #[test]
    fn an_attach_ends_at_its_cap() {
        let (mut all, now) = (empty(), Instant::now());
        all.grant(&who("a"), "", Some(1), now, 0, "x".into()).unwrap();
        assert!(all.expire(now + Duration::from_secs(59)).is_empty());
        assert_eq!(all.expire(now + Duration::from_secs(60)).len(), 1);
        assert!(all.of("uid-a").is_none());
    }

    #[test]
    fn observe_needs_the_agents_own_attach_and_is_paced() {
        let (mut all, now) = (empty(), Instant::now());
        assert_eq!(all.observe("", "uid-a", now).unwrap_err().error, "not_attached");
        all.grant(&who("a"), "", None, now, 0, "x".into()).unwrap();
        assert_eq!(all.observe("x", "uid-b", now).unwrap_err().error, "not_attached", "another agent's attach is not yours");
        assert_eq!(all.observe("other", "uid-a", now).unwrap_err().error, "not_attached");
        assert_eq!(all.observe("x", "uid-a", now).unwrap().observes, 1);
        let again = all.observe("", "uid-a", now + Duration::from_millis(400)).unwrap_err();
        assert_eq!(again.error, "rate_limited");
        assert!(again.retry_after_ms.is_some_and(|ms| (500..=700).contains(&ms)), "{:?}", again.retry_after_ms);
        assert_eq!(all.observe("", "uid-a", now + Duration::from_millis(1000)).unwrap().observes, 2);
    }

    #[test]
    fn a_detach_ends_the_agents_own_and_a_stop_ends_all() {
        let (mut all, now) = (empty(), Instant::now());
        all.grant(&who("a"), "", None, now, 0, "x".into()).unwrap();
        all.grant(&who("b"), "", None, now, 0, "y".into()).unwrap();
        assert_eq!(all.end(Some("uid-a")).len(), 1);
        assert!(all.of("uid-b").is_some());
        assert_eq!(all.end(None).len(), 1);
        assert!(all.list.is_empty());
    }

    #[test]
    fn observe_is_the_default_level_and_profile_is_asked_for() {
        assert_eq!(levels_asked(&json!({})).unwrap(), vec!["observe"]);
        assert_eq!(levels_asked(&json!({ "levels": ["observe"] })).unwrap(), vec!["observe"]);
        assert_eq!(levels_asked(&json!({ "levels": ["profile"] })).unwrap(), vec!["observe", "profile"], "observe is always held");
        assert_eq!(levels_asked(&json!({ "levels": ["profile", "observe"] })).unwrap(), vec!["observe", "profile"]);
        assert_eq!(levels_asked(&json!({ "levels": ["observe", "probe"] })).unwrap_err().error, "not_available");
        assert_eq!(levels_asked(&json!({ "levels": [] })).unwrap_err().error, "not_available");
    }

    #[test]
    fn levels_are_set_when_granted_and_an_existing_attach_keeps_its_own() {
        let (mut all, now) = (empty(), Instant::now());
        let (l, _) = all.grant(&who("a"), "", None, now, 0, "x".into()).unwrap();
        assert_eq!(l.levels, vec!["observe"]);
        all.set_levels("uid-a", &["observe", "profile"]);
        assert_eq!(all.of("uid-a").unwrap().levels, vec!["observe", "profile"]);
        let (again, existing) = all.grant(&who("a"), "", None, now, 0, "y".into()).unwrap();
        assert!(existing);
        assert_eq!(again.levels, vec!["observe", "profile"]);
    }

    #[test]
    fn groups_are_checked_and_split_between_the_page_and_srv() {
        assert_eq!(groups_asked(&json!({})).unwrap(), (vec![], vec!["processes", "commands", "state"]));
        assert_eq!(groups_asked(&json!({ "groups": ["frames", "processes"] })).unwrap(), (vec!["frames".to_string()], vec!["processes"]));
        assert_eq!(groups_asked(&json!({ "groups": ["commands", "census"] })).unwrap(), (vec!["census".to_string()], vec!["commands"]));
        assert_eq!(groups_asked(&json!({ "groups": ["page"] })).unwrap(), (vec!["page".to_string()], vec![]));
        assert_eq!(groups_asked(&json!({ "groups": ["secrets"] })).unwrap_err().error, "not_found");
    }

    #[test]
    fn the_switch_is_on_unless_the_person_turns_it_off_for_everyone_or_for_an_agent() {
        let extra = |v: Value| v.as_object().unwrap().iter().map(|(k, v)| (k.clone(), v.clone())).collect::<std::collections::HashMap<_, _>>();
        let on = Switch::from_extra(&extra(json!({})));
        assert!(on.allows("a") && on.refusal("a").is_none());
        let off = Switch::from_extra(&extra(json!({ "debug:attach:enabled": false })));
        assert!(!off.allows("a"));
        assert_eq!(off.refusal("a").unwrap().error, "switched_off");
        assert!(off.refusal("a").unwrap().message.contains("every agent"));
        let one = Switch::from_extra(&extra(json!({ "debug:attach:blocked": [" Agent-B ", "", 7] })));
        assert!(one.allows("a") && !one.allows("agent-b") && !one.allows("AGENT-B"));
        assert!(one.refusal("agent-b").unwrap().message.contains("for you"));
        assert!(Switch::from_extra(&extra(json!({ "debug:attach:enabled": "no" }))).enabled, "only a real false turns it off");
    }

    #[test]
    fn switching_attaches_off_ends_the_attaches_it_covers() {
        let (mut all, now) = (empty(), Instant::now());
        all.grant(&who("a"), "", None, now, 0, "x".into()).unwrap();
        all.grant(&who("b"), "", None, now, 0, "y".into()).unwrap();
        let only_b = Switch { enabled: true, blocked: vec!["b".into()] };
        let gone = all.end_switched(&only_b);
        assert_eq!(gone.len(), 1);
        assert_eq!(gone[0].slug, "b");
        assert!(all.of("uid-a").is_some());
        assert_eq!(all.end_switched(&Switch { enabled: false, blocked: vec![] }).len(), 1);
        assert!(all.list.is_empty());
    }

    #[test]
    fn the_reason_kept_is_cut_to_a_line() {
        let mut all = empty();
        let (l, _) = all.grant(&who("a"), &"r".repeat(1000), None, Instant::now(), 0, "x".into()).unwrap();
        assert_eq!(l.reason.len(), REASON_MAX);
    }
}
