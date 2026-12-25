// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `Agents set_seat` (`POST /api/v1/agent/seats`): an agent, host or container, sets or clears
//! the seats of agents on this machine, several in one call (a whole roster).
//! A seat is an agent's role, who it reports to and what it owns
//! (`backend::agent_seat`); the operator's window sets one with `agent.setSeat`
//! (`agent_handlers/seat.rs`), and an agent does it here.
//!
//! The caller is the agent its token names; a request without one is refused,
//! so a change is never attributed to the operator. The checks are the
//! window's (roles, lengths, leads that are agents here, no cycle), applied to
//! the whole call at once: it is written all together or not at all. Each
//! change, and each refused attempt, is recorded in the audit log under the
//! calling agent's slug and in the `identity` log with its UID.

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::backend::rpc_types::SeatInput;
use crate::server::agent_handlers::seat::{plan_seats, write_seats, PlannedSeat, SeatActor, SeatChange};
use crate::server::caller::Caller;
use crate::server::state::AppState;

/// The audit entry's action for a change.
pub(crate) const AUDIT_ACTION: &str = "agent.seat.set";
/// The most seats one call changes: a roster, not a sweep.
pub(crate) const MAX_SEATS_PER_CALL: usize = 64;

#[derive(Debug, Deserialize)]
pub(crate) struct SetSeatsRequest {
    seats: Vec<SeatEntry>,
}

#[derive(Debug, Deserialize)]
struct SeatEntry {
    /// The agent's id or slug.
    agent: String,
    /// The seat to set; `null` or absent clears the agent's seat.
    #[serde(default)]
    seat: Option<SeatInput>,
}

#[derive(Debug)]
struct Refusal {
    status: StatusCode,
    message: String,
}

fn refuse(status: StatusCode, message: impl Into<String>) -> Refusal {
    Refusal { status, message: message.into() }
}

/// The agent making the request.
struct Actor {
    uid: String,
    slug: String,
    name: String,
    /// The verified install id of an agent on another machine; empty for an agent here.
    install: String,
}

fn actor_of(state: &AppState, caller: Option<&Caller>) -> Result<Actor, Refusal> {
    let Some(uid) = caller.and_then(Caller::uid) else {
        return Err(refuse(
            StatusCode::UNAUTHORIZED,
            "no agent token: Agents set_seat acts as the calling agent; the operator sets a seat in My Agents",
        ));
    };
    let def = state
        .mstore
        .agent_def_get(uid)
        .map_err(|e| refuse(StatusCode::INTERNAL_SERVER_ERROR, format!("agent seats: {e}")))?
        .ok_or_else(|| refuse(StatusCode::UNAUTHORIZED, "the agent token names no agent on this machine"))?;
    Ok(Actor { uid: uid.to_string(), slug: def.slug, name: def.name, install: String::new() })
}

/// The uid of the agent `named` (an id or a slug) on this machine.
fn uid_of(state: &AppState, named: &str, what: &str) -> Result<String, Refusal> {
    let named = named.trim();
    crate::backend::agent_resolve::resolve_agent_id(&state.mstore, named)
        .ok()
        .filter(|id| matches!(state.mstore.agent_def_get(id), Ok(Some(_))))
        .ok_or_else(|| refuse(StatusCode::NOT_FOUND, format!("no agent '{named}' on this machine ({what}); seats are set only for this machine's agents")))
}

/// The agents on other machines this one sees on the LAN, as `Name@host`: the leads a seat may name
/// besides this machine's own agents.
fn known_remote_agents(state: &AppState) -> Vec<String> {
    let peers = state.lan_discovery.get_instances().into_iter().map(|lan| (lan.hostname, lan.agents));
    remote_agents_on(peers, &crate::backend::reactive::registry::local_host_label())
}

/// `peers` (host, agent names) as `Name@host`, without the ones on `own_host`: another channel on this
/// machine shares its agents, which are named by their local id, and `Name@host` would only be a second
/// spelling of a local agent that the self-lead and cycle checks do not see.
fn remote_agents_on(peers: impl IntoIterator<Item = (String, Vec<String>)>, own_host: &str) -> Vec<String> {
    let mut known: Vec<String> = Vec::new();
    for (host, agents) in peers {
        if host.trim().eq_ignore_ascii_case(own_host.trim()) {
            continue;
        }
        for name in &agents {
            let agent = format!("{name}@{host}");
            if !known.contains(&agent) {
                known.push(agent);
            }
        }
    }
    known
}

/// The lead `named` (`agent@host`, any case) as the LAN lists it, else a refusal that lists what is known.
fn remote_lead(known: &[String], named: &str) -> Result<String, Refusal> {
    known.iter().find(|k| k.eq_ignore_ascii_case(named)).cloned().ok_or_else(|| {
        let list = if known.is_empty() { "none right now".to_string() } else { known.join(", ") };
        refuse(
            StatusCode::NOT_FOUND,
            format!("no agent '{named}' on the LAN (lead); an agent on another machine is named Name@host, as Agents list shows it. Known now: {list}"),
        )
    })
}

/// The changes `req` asks for, with every agent and lead named by id, and the leads on other machines
/// among them.
fn changes_of(state: &AppState, req: SetSeatsRequest) -> Result<(Vec<SeatChange>, Vec<String>), Refusal> {
    let names_remote = |s: &SeatInput| {
        s.lead.iter().chain(s.also_leads.iter().flatten()).any(|l| crate::backend::agent_seat::is_remote_lead(l.trim()))
    };
    let known = if req.seats.iter().any(|e| e.seat.as_ref().is_some_and(names_remote)) {
        known_remote_agents(state)
    } else {
        Vec::new()
    };
    changes_of_with(state, req, &known)
}

fn changes_of_with(state: &AppState, req: SetSeatsRequest, known: &[String]) -> Result<(Vec<SeatChange>, Vec<String>), Refusal> {
    if req.seats.is_empty() {
        return Err(refuse(StatusCode::BAD_REQUEST, "INVALID_ARG: seats is empty; give [{agent, seat}], seat null to clear"));
    }
    if req.seats.len() > MAX_SEATS_PER_CALL {
        return Err(refuse(
            StatusCode::BAD_REQUEST,
            format!("INVALID_ARG: at most {MAX_SEATS_PER_CALL} seats in one call (got {})", req.seats.len()),
        ));
    }
    let mut changes: Vec<SeatChange> = Vec::with_capacity(req.seats.len());
    let mut remote: Vec<String> = Vec::new();
    for entry in req.seats {
        let agent_id = uid_of(state, &entry.agent, "agent")?;
        if changes.iter().any(|c| c.agent_id == agent_id) {
            return Err(refuse(StatusCode::BAD_REQUEST, format!("INVALID_ARG: '{}' appears twice in seats", entry.agent.trim())));
        }
        let mut seat = entry.seat;
        if let Some(input) = seat.as_mut() {
            // A lead may be named by slug, like the agent itself.
            if let Some(lead) = input.lead.as_deref().map(str::trim).filter(|l| !l.is_empty()) {
                input.lead = Some(if crate::backend::agent_seat::is_remote_lead(lead) {
                    let canonical = remote_lead(known, lead)?;
                    remote.push(canonical.clone());
                    canonical
                } else {
                    uid_of(state, lead, "lead")?
                });
            }
            // Each further lead the same way. Blanks are left for the check, which drops them.
            if let Some(list) = input.also_leads.as_mut() {
                for entry in list.iter_mut() {
                    let named = entry.trim().to_string();
                    if named.is_empty() {
                        continue;
                    }
                    *entry = if crate::backend::agent_seat::is_remote_lead(&named) {
                        let canonical = remote_lead(known, &named)?;
                        remote.push(canonical.clone());
                        canonical
                    } else {
                        uid_of(state, &named, "also lead")?
                    };
                }
            }
        }
        changes.push(SeatChange { agent_id, seat });
    }
    Ok((changes, remote))
}

fn audit(state: &AppState, actor: &Actor, target_slug: &str, ok: bool, error: Option<&str>, note: &str) -> String {
    let request_id = uuid::Uuid::new_v4().to_string();
    let block_id = state.reactive_handler.block_for_uid(&actor.uid).unwrap_or_default();
    let reason = format!("{} (uid {}): {note}", actor.slug, actor.uid);
    state.reactive_handler.log_fleet_action_audit(
        Some(&actor.slug),
        target_slug,
        &block_id,
        AUDIT_ACTION,
        ok,
        error,
        &request_id,
        Some(&reason),
    );
    request_id
}

/// What a change did, for the audit line and the answer. An agent that changes its own seat says so ("set its own
/// seat to ...", by uid), not "set the seat of <its own name>".
fn summary_of(p: &PlannedSeat, actor_uid: &str) -> String {
    let itself = agentmux_common::self_ref::same_agent(actor_uid, &p.agent_id);
    match &p.seat {
        Some(s) => {
            let of = if itself { "set its own seat".to_string() } else { format!("set the seat of {} ({})", p.name, p.agent_id) };
            format!(
                "{of} to {}{}{}",
                s.role,
                s.qualifier.as_deref().map(|q| format!(" / {q}")).unwrap_or_default(),
                s.lead.as_deref().map(|l| format!(", reports to {l}")).unwrap_or_else(|| ", reports to the operator".to_string()),
            ) + &also_leads_note(&s.also_leads, &p.also_leads_before)
                + match p.steward {
                    Some(true) => "; made this computer's steward",
                    Some(false) => "; no longer this computer's steward",
                    None => "",
                }
        }
        None if itself => "cleared its own seat".to_string() + &also_leads_note(&[], &p.also_leads_before),
        None => format!("cleared the seat of {} ({})", p.name, p.agent_id) + &also_leads_note(&[], &p.also_leads_before),
    }
}

/// What the audit line says of the further leads when they changed: the list before and after. Nothing when they did not.
fn also_leads_note(after: &[String], before: &[String]) -> String {
    if after == before {
        return String::new();
    }
    let list = |l: &[String]| if l.is_empty() { "none".to_string() } else { l.join(", ") };
    format!("; also reports to: {} (was {})", list(after), list(before))
}

/// The role an agent on another machine (`slug@machine`) has on its own machine, as that machine lists it to the LAN. Only the LAN
/// entry of the install that signed the request counts (`install`, its verified id): two installs of one host name and one agent
/// name never lend each other a role, and an entry that cannot be told from another one gives none. A machine lists its agents by
/// name and the caller is known by its slug: an agent renamed since is not found, and then it has no role here (the check refuses,
/// never guesses).
fn remote_role(state: &AppState, who: &str, install: &str) -> Option<String> {
    let instances = state.lan_discovery.get_instances();
    role_among(instances.iter().map(|lan| (lan.hostname.as_str(), lan.install_id.as_str(), &lan.agent_seats)), who, install)
}

/// [`remote_role`] over `(host name, install id, seats by lower-cased name)` of the LAN's instances.
fn role_among<'a>(
    instances: impl IntoIterator<Item = (&'a str, &'a str, &'a std::collections::BTreeMap<String, crate::backend::rpc_types::SeatSummary>)>,
    who: &str,
    install: &str,
) -> Option<String> {
    if install.is_empty() {
        return None;
    }
    let (slug, machine) = who.rsplit_once('@')?;
    let slug = slug.to_lowercase();
    let mut found = instances.into_iter().filter(|(host, id, _)| host.trim().eq_ignore_ascii_case(machine.trim()) && *id == install);
    let (_, _, seats) = found.next()?;
    if found.next().is_some() {
        return None;
    }
    seats.get(&slug).map(|seat| seat.role.clone())
}

/// Who may change which seat: the agent itself, the agent's lead, a leader, the foreman or the super agent; the super seat moves only from its
/// holder (`agent_seat::may_change_seat`). Every change of the call is checked, and the first refusal refuses the call.
fn authorize(state: &AppState, mstore: &crate::backend::storage::store::Store, defs: &[crate::backend::storage::AgentDefinition], actor: &Actor, changes: &[SeatChange]) -> Result<(), Refusal> {
    use crate::backend::agent_seat::{may_change_seat, SeatCaller};
    let remote = actor.uid.strip_prefix("remote:");
    let role = remote.and_then(|who| remote_role(state, who, &actor.install));
    let caller = match remote {
        Some(who) => SeatCaller::Remote { who, role: role.as_deref() },
        None => SeatCaller::Agent(&actor.uid),
    };
    for change in changes {
        let new_role = change.seat.as_ref().map(|s| s.role.trim());
        may_change_seat(mstore, defs, caller, &change.agent_id, new_role).map_err(|why| refuse(StatusCode::FORBIDDEN, why))?;
    }
    Ok(())
}

/// Plan, then write all of `changes` under the seat lock.
fn apply(state: &AppState, actor: &Actor, changes: Vec<SeatChange>, remote: &[String]) -> Result<Vec<PlannedSeat>, Refusal> {
    let bad = |e: String| refuse(if e.contains("not found") { StatusCode::NOT_FOUND } else { StatusCode::BAD_REQUEST }, e);
    let mstore = &state.mstore;
    // Held from reading every seat to writing the last, across channels and
    // instances, so two writes can't each pass the cycle check (#5378).
    let _seats = mstore
        .agent_seat_lock()
        .map_err(|e| refuse(StatusCode::INTERNAL_SERVER_ERROR, format!("agent seats: {e}")))?;
    let defs = mstore
        .agent_def_list()
        .map_err(|e| refuse(StatusCode::INTERNAL_SERVER_ERROR, format!("agent seats: {e}")))?;
    let planned = plan_seats(mstore, &defs, &changes, "", remote).map_err(bad)?;
    authorize(state, mstore, &defs, actor, &changes)?;
    write_seats(mstore, &planned, &SeatActor::Agent { uid: &actor.uid, name: &actor.name })
        .map_err(|e| refuse(StatusCode::INTERNAL_SERVER_ERROR, e))?;
    Ok(planned)
}

async fn run(state: &AppState, caller: Option<&Caller>, req: SetSeatsRequest) -> Result<Value, Refusal> {
    let actor = actor_of(state, caller)?;
    run_as(state, actor, req).await
}

/// One agent's seat set (or cleared) as the calling agent `caller_uid`, with the checks a call to `Agents set_seat` has: the
/// Factory tool seats an agent in a factory's seat this way.
pub(crate) async fn set_one(state: &AppState, caller_uid: &str, agent: &str, seat: Option<SeatInput>) -> Result<Value, (StatusCode, String)> {
    let req = SetSeatsRequest { seats: vec![SeatEntry { agent: agent.to_string(), seat }] };
    let caller = Caller::Agent { uid: caller_uid.to_string() };
    run(state, Some(&caller), req).await.map_err(|r| (r.status, r.message))
}

/// `set_seat` for an agent on another machine (`remote_ops::agent_ops`): the same checks and write a
/// local call has, recorded under `who` (`slug@machine`).
pub(crate) async fn run_remote(state: &AppState, who: &str, install: &str, req: SetSeatsRequest) -> Result<Value, (StatusCode, String)> {
    let actor = Actor { uid: format!("remote:{who}"), slug: who.to_string(), name: who.to_string(), install: install.to_string() };
    run_as(state, actor, req).await.map_err(|r| (r.status, r.message))
}

/// What a seat built under the lock decided: write this seat (and tell the caller `T`), or leave the seat as it is.
pub(crate) enum Built<T> {
    Write(SeatInput, T),
    Keep(T),
}

type Store = crate::backend::storage::store::Store;
type AgentDef = crate::backend::storage::AgentDefinition;

/// Like [`set_one`], but the seat is built from the agent's seat as it is once the seat lock is held, not from one read earlier: two
/// callers for one agent each see the other's write, and a change made through `Agents set_seat` meanwhile is not overwritten
/// from an old snapshot. `build` gets the store and the agent's definition under the lock; it answers the seat to write, or that the
/// seat stays, with what the caller wants back. Returns the seat written (`None` when it stayed) and that.
pub(crate) async fn set_built<T, F>(state: &AppState, caller_uid: &str, agent: &str, build: F) -> Result<(Option<crate::registry::AgentSeat>, T), (StatusCode, String)>
where
    T: Send + 'static,
    F: FnOnce(&Store, &AgentDef) -> Result<Built<T>, (StatusCode, String)> + Send + 'static,
{
    let caller = Caller::Agent { uid: caller_uid.to_string() };
    let actor = actor_of(state, Some(&caller)).map_err(|r| (r.status, r.message))?;
    let outcome = {
        let (s, a, who) = (state.clone(), Actor { uid: actor.uid.clone(), slug: actor.slug.clone(), name: actor.name.clone(), install: actor.install.clone() }, agent.to_string());
        tokio::task::spawn_blocking(move || apply_built(&s, &a, &who, build))
            .await
            .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, format!("agent seats: {e}")))?
    };
    let (planned, extra) = match outcome {
        Ok(done) => done,
        Err(refusal) => {
            audit(state, &actor, &actor.slug, false, Some(&refusal.message), "refused");
            return Err((refusal.status, refusal.message));
        }
    };
    let written = planned.first().and_then(|p| p.seat.clone());
    if !planned.is_empty() {
        finish(state, &actor, &planned).await;
    }
    Ok((written, extra))
}

/// [`apply`] for a seat built under the lock: the same plan, authorization and write, with the seat chosen by `build` once the lock is held.
fn apply_built<T>(
    state: &AppState,
    actor: &Actor,
    agent: &str,
    build: impl FnOnce(&Store, &AgentDef) -> Result<Built<T>, (StatusCode, String)>,
) -> Result<(Vec<PlannedSeat>, T), Refusal> {
    let bad = |e: String| refuse(if e.contains("not found") { StatusCode::NOT_FOUND } else { StatusCode::BAD_REQUEST }, e);
    let mstore = &state.mstore;
    let _seats = mstore
        .agent_seat_lock()
        .map_err(|e| refuse(StatusCode::INTERNAL_SERVER_ERROR, format!("agent seats: {e}")))?;
    let defs = mstore
        .agent_def_list()
        .map_err(|e| refuse(StatusCode::INTERNAL_SERVER_ERROR, format!("agent seats: {e}")))?;
    let agent_id = uid_of(state, agent, "agent")?;
    let def = defs
        .iter()
        .find(|d| d.id == agent_id)
        .ok_or_else(|| refuse(StatusCode::NOT_FOUND, format!("no agent '{agent}' on this machine (agent)")))?;
    match build(mstore, def).map_err(|(status, message)| refuse(status, message))? {
        Built::Keep(extra) => Ok((Vec::new(), extra)),
        Built::Write(input, extra) => {
            // A lead the agent already has was checked when it was set: an agent on another machine stays a known lead.
            let remote: Vec<String> = input
                .lead
                .iter()
                .chain(input.also_leads.iter().flatten())
                .filter(|l| crate::backend::agent_seat::is_remote_lead(l.trim()))
                .cloned()
                .collect();
            let changes = vec![SeatChange { agent_id, seat: Some(input) }];
            let planned = plan_seats(mstore, &defs, &changes, "", &remote).map_err(bad)?;
            authorize(state, mstore, &defs, actor, &changes)?;
            write_seats(mstore, &planned, &SeatActor::Agent { uid: &actor.uid, name: &actor.name })
                .map_err(|e| refuse(StatusCode::INTERNAL_SERVER_ERROR, e))?;
            Ok((planned, extra))
        }
    }
}

/// After a write: the audit line for each seat, and the views told. Returns the audit ids.
async fn finish(state: &AppState, actor: &Actor, planned: &[PlannedSeat]) -> Vec<String> {
    let audit_ids: Vec<String> = planned.iter().map(|p| audit(state, actor, &p.slug, true, None, &summary_of(p, &actor.uid))).collect();
    state.broker.publish_event::<crate::backend::mps_events::AgentsChanged>(&(), vec![], 0);
    crate::server::agent_handlers::seat::refresh_pane_seats(state).await;
    audit_ids
}

async fn run_as(state: &AppState, actor: Actor, req: SetSeatsRequest) -> Result<Value, Refusal> {
    let outcome = {
        let (s, a) = (state.clone(), Actor { uid: actor.uid.clone(), slug: actor.slug.clone(), name: actor.name.clone(), install: actor.install.clone() });
        tokio::task::spawn_blocking(move || changes_of(&s, req).and_then(|(changes, remote)| apply(&s, &a, changes, &remote)))
            .await
            .map_err(|e| refuse(StatusCode::INTERNAL_SERVER_ERROR, format!("agent seats: {e}")))?
    };
    let planned = match outcome {
        Ok(planned) => planned,
        Err(refusal) => {
            audit(state, &actor, &actor.slug, false, Some(&refusal.message), "refused");
            return Err(refusal);
        }
    };
    let audit_ids = finish(state, &actor, &planned).await;
    let changed: Vec<Value> = planned
        .iter()
        .map(|p| json!({ "agent": p.name, "id": p.agent_id, "slug": p.slug, "seat": p.seat }))
        .collect();
    Ok(json!({
        "changed": changed,
        "audit_ids": audit_ids,
        "note": "recorded under your name; My Agents, the Fleet pane and the Kanban show the new seats now",
    }))
}

pub(crate) async fn handle_agent_seats(
    State(state): State<AppState>,
    caller: Option<Extension<Caller>>,
    Json(req): Json<SetSeatsRequest>,
) -> Response {
    let caller = caller.map(|Extension(c)| c);
    match run(&state, caller.as_ref(), req).await {
        Ok(body) => Json(body).into_response(),
        Err(r) => (r.status, Json(json!({ "error": r.message }))).into_response(),
    }
}

#[cfg(test)]
#[path = "tests/agent_seats_tests.rs"]
mod tests;
