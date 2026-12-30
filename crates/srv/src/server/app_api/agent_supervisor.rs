// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The `Supervisor` tool (`POST /api/v1/agent/supervisor`, `SPEC_SWARM_SUPERVISOR_EVERY_HARNESS_AND_MUXAPI_2026_12_13.md`
//! section 6): an agent reads and sets the Supervisor for itself and for the agents it leads.
//!
//! Who may do what is the agent's rank in the matter: the agent itself, or its lead (the lead of its seat, or the agent that
//! spawned it, as `Agents mute_quiet` has it). Every call is recorded in the audit log as the calling agent, never as the
//! person. A lower rank cannot undo what a higher one set (`supervisor::control`): an agent cannot switch off what its lead
//! or the person turned on, and a lead cannot override the person. The fleet's defaults and budgets are the person's
//! settings (`supervisor:*`) and are not set here.

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use serde_json::{json, Value};

use super::agent_lifecycle::{actor_of, audit, refuse, target_of, Actor, Refusal};
use crate::backend::obj::Block;
use crate::backend::quiet_watch;
use crate::backend::supervisor::control::{self, AgentLimits, Rank, SetBy};
use crate::backend::supervisor::initiative::{self, Change, InitiativeState};
use crate::backend::supervisor::{caps, settings, task_facts, watcher, SupervisorMode};
use crate::server::agent_runtime::AgentRuntime;
use crate::server::caller::Caller;
use crate::server::state::AppState;

const ACTIONS: &str = "status, set_mode, decisions, mute, limits, health, initiatives, initiative_add, initiative_set";
/// The window `health` counts over, and the share of turns with no verdict a normal day stays under.
const HEALTH_WINDOW_MS: i64 = 24 * 60 * 60 * 1000;
const HEALTH_TARGET_RATE: f64 = 0.05;
/// The most decisions one call returns, and the number it returns when none is asked for.
const DECISIONS_MAX: usize = 200;
const DECISIONS_DEFAULT: usize = 50;

fn text<'a>(body: &'a Value, key: &str) -> &'a str {
    body.get(key).and_then(Value::as_str).map(str::trim).unwrap_or("")
}

/// The calling agent's rank over `target`: itself, or its lead; anyone else is refused.
fn rank_over(state: &AppState, actor: &Actor, target: &AgentRuntime, action: &str) -> Result<Rank, Refusal> {
    if target.agent_id == actor.uid() {
        return Ok(Rank::Own);
    }
    if quiet_watch::leads(&state.mstore, actor.uid(), &target.agent_id) {
        return Ok(Rank::Lead);
    }
    let why = format!("NOT_ITS_LEAD: only {}'s lead (its seat's lead, or the agent that spawned it) or {} itself can use Supervisor {action} on it", target.name, target.name);
    Err(refuse(StatusCode::FORBIDDEN, why))
}

/// What one call did, for the answer and for the audit entry the call leaves.
struct Done {
    body: Value,
    /// What the audit log says about the call.
    note: String,
}

/// A call that only reads.
fn read(body: Value) -> Done {
    Done { body, note: "read".to_string() }
}

/// Whom a call is about, as the audit entry names it: what the caller named until the agent is known, then the agent and its pane.
struct Subject {
    name: String,
    block_id: String,
}

/// Whether the agent has someone who leads it: a seat lead, or the agent that spawned it. One that has neither is the person's
/// own agent, and its Supervisor is the person's to turn on (spec section 6).
fn has_lead(state: &AppState, target: &AgentRuntime) -> bool {
    crate::backend::agent_seat::primary_lead_of(&state.mstore, &target.agent_id).is_some() || crate::backend::agent_seat::worker_of(&state.mstore, &target.agent_id).is_some()
}

/// The pane of an agent that is running: where its mode, mute and limits live.
fn pane_of(state: &AppState, target: &AgentRuntime) -> Result<Block, Refusal> {
    let not_open = || refuse(StatusCode::CONFLICT, format!("NOT_RUNNING: {}'s pane is not open, so there is nothing to supervise (Agents start it)", target.name));
    let block_id = target.block_id.clone().filter(|b| !b.is_empty()).ok_or_else(not_open)?;
    state.mstore.get::<Block>(&block_id).ok().flatten().ok_or_else(not_open)
}

fn supervisor() -> Result<std::sync::Arc<watcher::Supervisor>, Refusal> {
    watcher::instance().ok_or_else(|| refuse(StatusCode::SERVICE_UNAVAILABLE, "the Supervisor is not running"))
}

/// What the Supervisor's own words about a refusal mean as an HTTP status.
fn refused_by_supervisor(why: String) -> Refusal {
    let status = if why.starts_with("SET_BY_HIGHER") || why.starts_with("MUTED_BY_HIGHER") {
        StatusCode::FORBIDDEN
    } else if why.starts_with("NOT_FOUND") {
        StatusCode::NOT_FOUND
    } else if why == settings::SWITCHED_OFF {
        StatusCode::CONFLICT
    } else {
        StatusCode::BAD_REQUEST
    };
    refuse(status, why)
}

fn set_by(actor: &Actor, rank: Rank) -> SetBy {
    SetBy { rank, by: actor.slug().to_string(), at_ms: agentmux_common::time::now_ms_u64() }
}

/// `status`: the agent's mode, who set it, the run so far, its last decisions, a mute and its limits, and what the fleet's
/// settings and today's judge calls leave.
fn status(state: &AppState, target: &AgentRuntime, block: Option<&Block>) -> Value {
    let now = agentmux_common::time::now_ms_u64();
    let current = settings::SupervisorSettings::current();
    // The mode in force: one nobody set is the default of a worker holding a Kanban task (`auto`).
    let (mode, auto) = block.map_or((SupervisorMode::Off, false), |b| task_facts::mode_in_force(&state.mstore, b));
    let agent = block.map_or(Value::Null, |b| {
        let mut agent = control::status_of(&b.meta, now, mode.limits());
        agent["mode"] = json!(mode.as_str());
        agent["auto"] = json!(auto);
        agent
    });
    let key = block.map(|b| crate::backend::obj::meta_get_string(&b.meta, "agentId", "")).filter(|k| !k.is_empty()).unwrap_or_else(|| target.block_id.clone().unwrap_or_default());
    let used = state.mstore.supervisor_judge_day(caps::day_of(now), &key).unwrap_or_default();
    json!({
        "agent": target.name, "agent_id": target.agent_id, "running": block.is_some(),
        "supervisor": agent,
        "fleet": {
            "enabled": settings::enabled(), "mode": mode.as_str(),
            "hourly_budget": current.hourly, "daily_cap": current.daily, "daily_cap_per_agent": current.daily_agent,
            "judge_calls_today": { "agent": used.agent, "fleet": used.fleet },
        },
    })
}

/// `set_mode`: `off`, `steady` or `drive` for one agent.
async fn set_mode(state: &AppState, actor: &Actor, target: &AgentRuntime, rank: Rank, body: &Value) -> Result<Done, Refusal> {
    let mode = match text(body, "mode") {
        "off" => SupervisorMode::Off,
        "steady" => SupervisorMode::Steady,
        "drive" => SupervisorMode::Drive,
        other => return Err(refuse(StatusCode::BAD_REQUEST, format!("INVALID_ARG: mode {other:?} is not off, steady or drive"))),
    };
    // An agent of the person's own, with no lead, is set by the person alone: it does not turn its own Supervisor on. It may
    // still turn it off, and read it.
    if rank == Rank::Own && mode != SupervisorMode::Off && !has_lead(state, target) {
        return Err(refuse(StatusCode::FORBIDDEN, format!("NO_LEAD: {} has no lead, so only the person turns its Supervisor on (in the Fleet pane); it can turn it off itself", target.name)));
    }
    let block = pane_of(state, target)?;
    supervisor()?.set_mode_by(&block.oid, mode, set_by(actor, rank)).await.map_err(refused_by_supervisor)?;
    let body = json!({ "agent": target.name, "agent_id": target.agent_id, "mode": mode.as_str(), "set_by": rank.name() });
    Ok(Done { body, note: format!("set to {} (as {})", mode.as_str(), rank.name()) })
}

/// `decisions`: the durable decision log of the agent, newest first.
fn decisions(state: &AppState, target: &AgentRuntime, body: &Value) -> Result<Done, Refusal> {
    let limit = body.get("limit").and_then(Value::as_u64).map_or(DECISIONS_DEFAULT, |n| (n as usize).clamp(1, DECISIONS_MAX));
    let since = body.get("since_ms").and_then(Value::as_i64).unwrap_or(0).max(0);
    let rows = state
        .mstore
        .supervisor_log_list(Some(&target.agent_id), since, limit)
        .map_err(|e| refuse(StatusCode::INTERNAL_SERVER_ERROR, format!("Supervisor decisions: {e}")))?;
    let rows: Vec<Value> = rows
        .into_iter()
        .map(|r| {
            json!({
                "at_ms": r.at_ms, "turn": r.turn_id, "mode": r.mode, "outcome": r.outcome, "verdict": r.verdict, "reason": r.reason,
                "next": r.next_step, "judge": r.runner, "model": r.model, "tokens_in": r.tokens_in, "tokens_out": r.tokens_out,
            })
        })
        .collect();
    Ok(read(json!({ "agent": target.name, "agent_id": target.agent_id, "count": rows.len(), "decisions": rows })))
}

/// `health`: over the last 24 hours, for the agents the caller leads (and itself), how many turns the Supervisor judged
/// continue, waiting, done, needs_user or blocked, and how many it could not judge, with the share of those with no verdict.
fn health(state: &AppState, actor: &Actor) -> Result<Done, Refusal> {
    use crate::backend::storage::supervisor_log::{health_of, AgentHealth};
    let since = (agentmux_common::time::now_ms_u64() as i64).saturating_sub(HEALTH_WINDOW_MS);
    let counts = state
        .mstore
        .supervisor_log_counts(since)
        .map_err(|e| refuse(StatusCode::INTERNAL_SERVER_ERROR, format!("Supervisor health: {e}")))?;
    let mine: Vec<AgentHealth> = health_of(&counts)
        .into_iter()
        .filter(|h| h.agent_id == actor.uid() || quiet_watch::leads(&state.mstore, actor.uid(), &h.agent_id))
        .collect();
    let total = mine.iter().fold(AgentHealth::default(), |mut all, h| {
        all.continued += h.continued;
        all.waiting += h.waiting;
        all.done += h.done;
        all.needs_user += h.needs_user;
        all.blocked += h.blocked;
        all.no_verdict += h.no_verdict;
        all
    });
    let row = |name: &str, h: &AgentHealth| {
        json!({
            "agent": name, "judged": h.judged(), "continue": h.continued, "waiting": h.waiting, "done": h.done,
            "needs_user": h.needs_user, "blocked": h.blocked, "no_verdict": h.no_verdict,
            "no_verdict_rate": (h.no_verdict_rate() * 1000.0).round() / 1000.0,
        })
    };
    let agents: Vec<Value> = mine
        .iter()
        .map(|h| {
            let name = state.mstore.agent_def_get(&h.agent_id).ok().flatten().map(|d| d.name).filter(|n| !n.is_empty()).unwrap_or_else(|| h.agent_id.clone());
            row(&name, h)
        })
        .collect();
    Ok(read(json!({
        "window_hours": HEALTH_WINDOW_MS / 3_600_000,
        "target_no_verdict_rate": HEALTH_TARGET_RATE,
        "healthy": total.no_verdict_rate() < HEALTH_TARGET_RATE,
        "fleet": row("all", &total),
        "agents": agents,
    })))
}

/// `mute`: no judging and no nudging for 1 to 240 minutes; 0 lifts it.
fn mute(state: &AppState, actor: &Actor, target: &AgentRuntime, rank: Rank, body: &Value) -> Result<Done, Refusal> {
    let minutes = body.get("minutes").and_then(Value::as_u64).ok_or_else(|| refuse(StatusCode::BAD_REQUEST, "INVALID_ARG: minutes is required, 1 to 240 (0 lifts a mute)"))?;
    if minutes > control::MUTE_MAX_MINUTES {
        return Err(refuse(StatusCode::BAD_REQUEST, format!("INVALID_ARG: minutes must be 1 to {} (0 lifts a mute)", control::MUTE_MAX_MINUTES)));
    }
    let block = pane_of(state, target)?;
    let mute = supervisor()?.mute(&block.oid, minutes, &set_by(actor, rank), text(body, "reason")).map_err(refused_by_supervisor)?;
    let body = match mute {
        Some(m) => json!({ "agent": target.name, "agent_id": target.agent_id, "muted": true, "until_ms": m.until_ms, "reason": m.reason, "by": m.rank.name() }),
        None => json!({ "agent": target.name, "agent_id": target.agent_id, "muted": false }),
    };
    Ok(Done { body, note: format!("{minutes} minutes (as {})", rank.name()) })
}

/// `limits`: lower limits for one agent than the settings give, by its lead only; 0 for one clears it, `clear` clears all.
fn limits(state: &AppState, actor: &Actor, target: &AgentRuntime, rank: Rank, body: &Value) -> Result<Done, Refusal> {
    if rank != Rank::Lead {
        let why = format!("NOT_ITS_LEAD: only {}'s lead can set its limits (the fleet's are the person's settings)", target.name);
        return Err(refuse(StatusCode::FORBIDDEN, why));
    }
    let clear = body.get("clear").and_then(Value::as_bool).unwrap_or(false);
    let touches = ["continuations", "minutes", "daily"].iter().any(|k| body.get(*k).is_some());
    if !clear && !touches {
        return Err(refuse(StatusCode::BAD_REQUEST, "INVALID_ARG: give continuations, minutes or daily (0 clears one), or clear: true"));
    }
    if !clear {
        AgentLimits::from_request(body).map_err(|e| refuse(StatusCode::BAD_REQUEST, e))?;
    }
    let block = pane_of(state, target)?;
    let next = if clear { Ok(AgentLimits::default()) } else { AgentLimits::from_meta(&block.meta).unwrap_or_default().updated(body) };
    let next = next.map_err(|e| refuse(StatusCode::BAD_REQUEST, e))?;
    supervisor()?.set_limits(&block.oid, next, &set_by(actor, rank)).map_err(refused_by_supervisor)?;
    Ok(Done { body: json!({ "agent": target.name, "agent_id": target.agent_id, "limits": next, "words": next.words() }), note: next.words() })
}

/// `initiatives`: the agent's lasting aims that have not ended.
fn initiatives(state: &AppState, target: &AgentRuntime) -> Value {
    let view = initiative::view(&state.mstore, &target.agent_id, agentmux_common::time::now_ms_u64());
    json!({ "agent": target.name, "agent_id": target.agent_id, "initiatives": view.initiatives, "looks_paused": view.paused })
}

/// The fields of an `initiative_add` or `initiative_set`.
fn change_of(body: &Value) -> Result<Change, Refusal> {
    let word = |key: &str| body.get(key).and_then(Value::as_str).map(str::to_string);
    let state = match word("state").as_deref() {
        None => None,
        Some("active") => Some(InitiativeState::Active),
        Some("paused") => Some(InitiativeState::Paused),
        Some("ended") => Some(InitiativeState::Ended),
        Some(other) => return Err(refuse(StatusCode::BAD_REQUEST, format!("INVALID_ARG: state {other:?} is not active, paused or ended"))),
    };
    Ok(Change { name: word("name"), aim: word("aim"), signs: word("signs"), until_ms: body.get("until_ms").and_then(Value::as_u64), state })
}

/// `initiative_add` and `initiative_set` (change, pause, resume, end), recorded as the caller at its rank.
fn write_initiative(state: &AppState, actor: &Actor, target: &AgentRuntime, rank: Rank, action: &str, body: &Value) -> Result<Done, Refusal> {
    let change = change_of(body)?;
    let by = set_by(actor, rank);
    let done = if action == "initiative_add" {
        initiative::add(&state.mstore, &target.agent_id, by, change)
    } else {
        initiative::change(&state.mstore, &target.agent_id, text(body, "id"), &by, change)
    };
    let done = done.map_err(refused_by_supervisor)?;
    if let (Some(supervisor), Some(block_id)) = (watcher::instance(), target.block_id.as_deref()) {
        supervisor.show_aims(block_id, &target.agent_id);
    }
    let note = format!("{:?} (as {})", done.name, rank.name());
    let body = json!({ "agent": target.name, "agent_id": target.agent_id, "initiative": initiative::SupervisorInitiative::from(done) });
    Ok(Done { body, note })
}

/// Every call of an identified agent leaves one entry in the audit log, as that agent: the outcome of a read, a change or a
/// refusal alike (an early one included), recorded here and nowhere else.
async fn run(state: &AppState, caller: Option<&Caller>, body: Value) -> Result<Value, Refusal> {
    let actor = actor_of(state, caller, "supervisor")?;
    let action = text(&body, "action").to_string();
    let mut subject = Subject { name: Some(text(&body, "agent")).filter(|n| !n.is_empty()).map_or_else(|| actor.uid().to_string(), str::to_string), block_id: String::new() };
    let result = dispatch(state, &actor, &action, &body, &mut subject).await;
    let kind = if action == "default" || ACTIONS.split(", ").any(|a| a == action) { action.as_str() } else { "unknown" };
    let (ok, error, note) = match &result {
        Ok(done) => (true, None, done.note.as_str()),
        Err(r) => (false, Some(r.message.as_str()), "refused"),
    };
    audit(state, &actor, &format!("supervisor_{kind}"), &subject.name, &subject.block_id, ok, error, note);
    result.map(|done| done.body)
}

async fn dispatch(state: &AppState, actor: &Actor, action: &str, body: &Value, subject: &mut Subject) -> Result<Done, Refusal> {
    if action == "default" {
        return Err(refuse(StatusCode::FORBIDDEN, "PERSON_ONLY: the fleet's default mode and budgets are the person's settings (supervisor:*), not set from here"));
    }
    if !ACTIONS.split(", ").any(|a| a == action) {
        return Err(refuse(StatusCode::BAD_REQUEST, format!("INVALID_ARG: unknown action {action:?}; use {ACTIONS}")));
    }
    if action == "health" {
        return health(state, actor);
    }
    let named = subject.name.clone();
    let blocking = state.clone();
    let target = tokio::task::spawn_blocking(move || target_of(&blocking, &named))
        .await
        .map_err(|e| refuse(StatusCode::INTERNAL_SERVER_ERROR, format!("Supervisor {action}: {e}")))??;
    subject.name = target.name.clone();
    subject.block_id = target.block_id.clone().unwrap_or_default();
    let rank = rank_over(state, actor, &target, action)?;
    match action {
        "status" => {
            let block = pane_of(state, &target).ok();
            Ok(read(status(state, &target, block.as_ref())))
        }
        "set_mode" => set_mode(state, actor, &target, rank, body).await,
        "decisions" => decisions(state, &target, body),
        "initiatives" => Ok(read(initiatives(state, &target))),
        "initiative_add" | "initiative_set" => write_initiative(state, actor, &target, rank, action, body),
        "mute" => mute(state, actor, &target, rank, body),
        _ => limits(state, actor, &target, rank, body),
    }
}

pub(crate) async fn handle_agent_supervisor(State(state): State<AppState>, caller: Option<Extension<Caller>>, Json(body): Json<Value>) -> Response {
    let caller = caller.map(|Extension(c)| c);
    match run(&state, caller.as_ref(), body).await {
        Ok(body) => Json(body).into_response(),
        Err(r) => (r.status, Json(json!({ "error": r.message }))).into_response(),
    }
}

#[cfg(test)]
#[path = "tests/agent_supervisor_tests.rs"]
mod tests;
