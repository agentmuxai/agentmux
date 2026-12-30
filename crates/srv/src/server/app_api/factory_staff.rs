// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
//! Seating agents in a factory (docs/specs/SPEC_FACTORY_MUXAPI_TEMPLATES_AND_FIRST_RUN_2026_12_20.md §3.2 step 3, §3.3, §3.4):
//!
//!   Factory staff { board, seat, agent }  — seat an agent in one of the factory's seats
//!
//! A seat the plan names (a stage's seat or a staffing line's) is carried on the agent's own seat: its qualifier when that is
//! free, else its area, so what the agent already owns is never overwritten. The agent is listed in the factory's record,
//! and from that its factory rules carry the seat's instructions (`factory::jobs`). The write is `Agents set_seat`'s, with its rules,
//! as the calling agent. It is one change set: undo puts the agent's seat back (only when nobody changed it since), and retire
//! clears the seats the factory set. The agents themselves are made with `Agents create`, which asks the person for each.

use axum::http::StatusCode;
use serde::Deserialize;
use serde_json::{json, Value};

use agentmux_common::time::now_ms;

use crate::backend::factory::jobs::{instructions_of, seat_says as holds};
use crate::backend::rpc_types::SeatInput;
use crate::backend::storage::work_boards::Board;
use crate::backend::storage::work_factory::{FactoryChange, FactoryRecord};
use crate::registry::AgentSeat;

use super::factory_edit::record_change;
use super::factory_setup::{board_of, Refused};
use super::kanban::Actor;
use super::AppState;

/// A seat's name is at most this long, as a seat's qualifier is.
const MAX_SEAT_CHARS: usize = 40;

#[derive(Debug, Deserialize, Default)]
pub(crate) struct StaffRequest {
    #[serde(default)]
    pub board: String,
    #[serde(default)]
    pub seat: String,
    /// The agent's id or slug. The tool sends it as `staff_agent`: a body field named `agent` is read by the agent-token guard as
    /// the agent that is acting, and refused when it is another one.
    #[serde(default, alias = "staff_agent")]
    pub agent: String,
}

/// What a call found before anything is written.
struct Prepared {
    board: Board,
    id: String,
    slug: String,
    seat: String,
}

/// What the seat-locked step found: the field that carries the seat, and the seat the agent had stored, which undo puts back.
struct Took {
    field: &'static str,
    stored: Option<AgentSeat>,
}

/// The seats a plan names, from its stages and its staffing, once each.
fn named_seats(rec: &FactoryRecord) -> Vec<String> {
    let doc = &rec.record;
    let stages = doc["stages"].as_array().into_iter().flatten().filter_map(|s| s["seat"].as_str());
    let staffing = doc["staffing"].as_array().into_iter().flatten().filter_map(|w| w["seat"].as_str());
    let mut out: Vec<String> = Vec::new();
    for s in stages.chain(staffing).map(str::trim).filter(|s| !s.is_empty()) {
        if !out.iter().any(|o| o.eq_ignore_ascii_case(s)) {
            out.push(s.to_string());
        }
    }
    out
}

fn field_of<'a>(seat: &'a AgentSeat, field: &str) -> Option<&'a str> {
    if field == "area" { seat.area.as_deref() } else { seat.qualifier.as_deref() }
}

/// The part of an agent's seat that carries the factory seat: the one that already says it, else the qualifier when it is
/// empty, else the area when that is; none when both say something else.
fn field_for(seat: Option<&AgentSeat>, name: &str) -> Option<&'static str> {
    let Some(s) = seat else { return Some("qualifier") };
    let empty = |v: &Option<String>| v.as_deref().is_none_or(|t| t.trim().is_empty());
    if holds(s, "qualifier", name) {
        Some("qualifier")
    } else if holds(s, "area", name) {
        Some("area")
    } else if empty(&s.qualifier) {
        Some("qualifier")
    } else if empty(&s.area) {
        Some("area")
    } else {
        None
    }
}

fn prepare(state: &AppState, actor: &Actor, req: &StaffRequest) -> Result<Prepared, Refused> {
    let board = board_of(state, actor, &req.board)?;
    let rec = state
        .work_store
        .factory_record_get(&board.id)
        .map_err(|e| Refused::new(e.to_string()))?
        .ok_or_else(|| Refused::new(format!("board {} has no factory; make one with Factory create", board.slug)))?;
    if board.archived {
        return Err(Refused::new(format!("board {} is retired and read-only", board.slug)));
    }
    let wanted = req.seat.trim();
    let seats = named_seats(&rec);
    let seat = seats
        .iter()
        .find(|s| s.eq_ignore_ascii_case(wanted))
        .cloned()
        .ok_or_else(|| Refused::new(format!("INVALID_ARG: \"{wanted}\" is not a seat of board {}; its seats are: {}", board.slug, seats.join(", "))))?;
    if seat.chars().count() > MAX_SEAT_CHARS {
        return Err(Refused::new(format!("INVALID_ARG: a seat's name is at most {MAX_SEAT_CHARS} characters")));
    }
    let who = req.agent.trim();
    let defs = state.mstore.agent_def_list().map_err(|e| Refused::new(e.to_string()))?;
    let def = defs
        .iter()
        .find(|d| d.is_seeded == 0 && !who.is_empty() && (d.id == who || d.slug.eq_ignore_ascii_case(who)))
        .ok_or_else(|| Refused::new(format!("NOT_FOUND: no agent named \"{who}\" in My Agents; make it with Agents create")))?;
    Ok(Prepared { board, id: def.id.clone(), slug: def.slug.clone(), seat })
}

/// The seat to write: the agent's own (`base`: its stored seat, or the one a spawned worker is given) with the factory seat in
/// `field`; an agent with none is made a specialist under the caller.
fn input_for(base: Option<&AgentSeat>, id: &str, seat: &str, field: &str, caller_uid: &str) -> SeatInput {
    let lead = match base {
        Some(b) => crate::backend::agent_seat::primary_lead(b).map(str::to_string),
        None => Some(caller_uid.to_string()).filter(|c| c != id),
    };
    let mut input = SeatInput {
        role: base.map_or_else(|| "specialist".to_string(), |b| b.role.clone()),
        qualifier: base.and_then(|b| b.qualifier.clone()),
        lead,
        also_leads: None,
        area: base.and_then(|b| b.area.clone()),
        lane: base.and_then(|b| b.lane.clone()),
        // A factory's seat is not the steward duty.
        steward: None,
    };
    if field == "area" {
        input.area = Some(seat.to_string());
    } else {
        input.qualifier = Some(seat.to_string());
    }
    input
}

/// A refusal from `Agents set_seat`, with the code the route sends back.
fn refused_by_seats(status: StatusCode, message: String) -> Refused {
    let code = match status {
        StatusCode::NOT_FOUND => "NOT_FOUND",
        StatusCode::BAD_REQUEST => "INVALID_ARG",
        StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => "FORBIDDEN",
        _ => "CONFLICT",
    };
    Refused::new(format!("{code}: {message}"))
}

/// The record with `entries` in its `seats_set`.
fn put_seats_set(state: &AppState, board_id: &str, edit: impl FnOnce(&mut Vec<Value>), now: i64) -> Result<(), Refused> {
    let store = &state.work_store;
    let Some(rec) = store.factory_record_get(board_id).map_err(|e| Refused::new(e.to_string()))? else { return Ok(()) };
    let mut doc = rec.record.clone();
    let mut set = doc["seats_set"].as_array().cloned().unwrap_or_default();
    edit(&mut set);
    doc["seats_set"] = json!(set);
    let back = FactoryRecord { record: doc, rev: rec.rev + 1, updated_at: now, ..rec };
    store.factory_record_put(&back).map_err(|e| Refused::new(e.to_string()))
}

/// Put `entry` in the record's `seats_set`. One entry per agent and field: staffing an agent in a second seat keeps the
/// first.
fn list_in_record(state: &AppState, board_id: &str, entry: Value, now: i64) -> Result<(), Refused> {
    let replace = |set: &mut Vec<Value>| {
        set.retain(|e| !(e["agent"] == entry["agent"] && e["field"] == entry["field"]));
        set.push(entry);
    };
    put_seats_set(state, board_id, replace, now)
}

/// An agent that already holds the seat has nothing written to it, but the factory lists it, so that it is told the
/// seat's job. The entry is `kept`: undo and retire take it off the list and leave the seat. `None` when it is listed
/// already. It takes the right to set the agent's seat, as a write would.
fn list_kept(state: &AppState, actor: &Actor, p: &Prepared, field: &str) -> Result<Option<String>, Refused> {
    let store = &state.work_store;
    let rec = store.factory_record_get(&p.board.id).map_err(|e| Refused::new(e.to_string()))?;
    let listed = rec.is_some_and(|r| {
        r.record["seats_set"].as_array().into_iter().flatten().any(|e| {
            e["agent"] == p.id.as_str() && e["field"] == field && e["seat"].as_str().is_some_and(|s| s.eq_ignore_ascii_case(&p.seat))
        })
    });
    if listed {
        return Ok(None);
    }
    may_write(state, actor, &p.id).map_err(|why| Refused::new(format!("FORBIDDEN: {why}")))?;
    let now = now_ms();
    let summary = format!("Listed {} as {} by {}", p.slug, p.seat, actor.name);
    let entry = json!({ "agent": p.id, "slug": p.slug, "seat": p.seat, "field": field, "kept": true });
    let id = record_change(state, actor, &p.board, ("staff", summary), entry.clone(), json!({}), now)?;
    list_in_record(state, &p.board.id, entry, now)?;
    Ok(Some(id))
}

/// Seat an agent in one of the factory's seats, as the calling agent.
pub(crate) async fn staff(state: &AppState, who: (&str, &str), req: StaffRequest) -> Result<Value, Refused> {
    let actor = Actor::agent(who.1).with_uid(who.0);
    let p = {
        let (s, a) = (state.clone(), Actor::agent(who.1).with_uid(who.0));
        tokio::task::spawn_blocking(move || prepare(&s, &a, &req)).await.map_err(|e| Refused::new(format!("factory: {e}")))??
    };
    let named = json!({ "id": p.id, "slug": p.slug });
    let seat_name = p.seat.clone();
    // The seat is read, the field chosen and the seat written inside one seat-locked step, so two calls for one agent (or an
    // `Agents set_seat` meanwhile) never build from a stale seat.
    let (written, took) = {
        let (seat, id, caller) = (p.seat.clone(), p.id.clone(), who.0.to_string());
        crate::server::app_api::agent_seats::set_built(state, who.0, &p.id, move |mstore, def| {
            use crate::server::app_api::agent_seats::Built;
            let stored = mstore.agent_seat_get(&def.id);
            let base = crate::backend::agent_seat::effective_seat(mstore, def);
            if base.as_ref().is_some_and(|s| s.role == "super") {
                return Err((StatusCode::FORBIDDEN, "the super agent's seat is not a factory seat".to_string()));
            }
            let field = field_for(base.as_ref(), &seat).ok_or_else(|| {
                (StatusCode::CONFLICT, format!("{} already has a qualifier and an area of its own; clear one with Agents set_seat first", def.slug))
            })?;
            let took = Took { field, stored };
            if base.as_ref().is_some_and(|b| holds(b, field, &seat)) {
                return Ok(Built::Keep(took));
            }
            Ok(Built::Write(input_for(base.as_ref(), &id, &seat, field, &caller), took))
        })
        .await
        .map_err(|(status, m)| refused_by_seats(status, m))?
    };
    let Some(after) = written else {
        let summary = format!("{} already holds the seat {}", p.slug, p.seat);
        let s = state.clone();
        let listed = tokio::task::spawn_blocking(move || list_kept(&s, &actor, &p, took.field))
            .await
            .map_err(|e| Refused::new(format!("factory: {e}")))??;
        let mut answer = json!({ "ok": true, "already": true, "agent": named, "seat": seat_name, "summary": summary });
        if let Some(change) = listed {
            answer["change_set"] = json!(change);
        }
        return Ok(answer);
    };
    let s = state.clone();
    let done = tokio::task::spawn_blocking(move || -> Result<(String, String), Refused> {
        let now = now_ms();
        let summary = format!("Seated {} as {} by {}", p.slug, p.seat, actor.name);
        let entry = json!({ "agent": p.id, "slug": p.slug, "seat": p.seat, "field": took.field });
        // What undo needs: the seat before, and the seat as this change left it (the old seat goes back whole only while that holds).
        let previous = json!({ "seat": took.stored, "after": after });
        let id = record_change(&s, &actor, &p.board, ("staff", summary.clone()), entry.clone(), previous, now)?;
        list_in_record(&s, &p.board.id, entry, now)?;
        Ok((id, summary))
    })
    .await
    .map_err(|e| Refused::new(format!("factory: {e}")))??;
    Ok(json!({ "ok": true, "change_set": done.0, "agent": named, "seat": seat_name, "summary": done.1 }))
}

/// Whether `actor` may write `id`'s seat: the check `Agents set_seat` has (the agent itself, its lead, a leader or the super
/// agent). The operator, through the pane, always may. Access to a board does not give it.
fn may_write(state: &AppState, actor: &Actor, id: &str) -> Result<(), String> {
    use crate::backend::agent_seat::{may_change_seat, SeatCaller};
    if actor.is_operator {
        return Ok(());
    }
    let defs = state.mstore.agent_def_list().map_err(|e| e.to_string())?;
    let role = state.mstore.agent_seat_get(id).map(|s| s.role);
    may_change_seat(&state.mstore, &defs, SeatCaller::Agent(&actor.uid), id, role.as_deref())
}

/// Whether the agent `id` was deleted. The factory still lists it, but it is told nothing, so no right over its seat is
/// asked for. A failed read is not "deleted".
fn is_gone(state: &AppState, id: &str) -> Result<bool, Refused> {
    let def = state.mstore.agent_def_get_strict(id).map_err(|e| Refused::new(e.to_string()))?;
    Ok(def.is_none())
}

/// A seat's instructions go into the rules of every agent the factory lists in that seat, so changing them takes the
/// right to set each such agent's seat, as seating it did. `before` and `after` are the record's document.
pub(super) fn may_retell(state: &AppState, actor: &Actor, before: &Value, after: &Value) -> Result<(), Refused> {
    let listed = [before, after].into_iter().flat_map(|doc| doc["seats_set"].as_array().into_iter().flatten());
    for e in listed {
        let (id, seat) = (e["agent"].as_str().unwrap_or_default(), e["seat"].as_str().unwrap_or_default());
        if instructions_of(before, seat) != instructions_of(after, seat) && !is_gone(state, id)? {
            let slug = e["slug"].as_str().unwrap_or(id);
            may_write(state, actor, id).map_err(|why| Refused::new(format!("FORBIDDEN: this changes what {slug} is told as {seat}: {why}")))?;
        }
    }
    Ok(())
}

/// Tell the views that show seats (the agent lists, and the panes through `refresh_pane_seats`, which the async caller awaits).
fn seats_changed(state: &AppState) {
    state.broker.publish_event::<crate::backend::mps_events::AgentsChanged>(&(), vec![], 0);
}

/// Undo a `staff` change set. While the agent's seat is still as the change left it, the seat it had goes back whole. When it was
/// changed since (its lead, role or other field edited with `Agents set_seat`), only the field the factory set is cleared and the
/// later edits stay. Refused when `actor` may not change that seat.
pub(super) fn restore(state: &AppState, actor: &Actor, board: &Board, c: &FactoryChange, now: i64) -> Result<(), Refused> {
    let id = c.patch["agent"].as_str().unwrap_or_default();
    let (seat, field) = (c.patch["seat"].as_str().unwrap_or_default(), c.patch["field"].as_str().unwrap_or("qualifier"));
    // A seat the factory only listed (`kept`) was never written, so there is none to put back.
    let wrote = c.patch["kept"] != true;
    if !wrote && !is_gone(state, id)? {
        // Listing it took the right to set its seat. Unlisting takes the job out of its rules, so it does too.
        may_write(state, actor, id).map_err(|why| Refused::new(format!("FORBIDDEN: {why}")))?;
    }
    if let Some(current) = state.mstore.agent_seat_get(id).filter(|s| wrote && holds(s, field, seat)) {
        may_write(state, actor, id).map_err(|why| Refused::new(format!("FORBIDDEN: {why}")))?;
        let seat_of = |key: &str| c.previous.get(key).filter(|v| !v.is_null()).and_then(|v| serde_json::from_value::<AgentSeat>(v.clone()).ok());
        let untouched = seat_of("after").is_some_and(|after| after == current);
        let back = if untouched {
            seat_of("seat")
        } else {
            let mut kept = current;
            if field == "area" { kept.area = None } else { kept.qualifier = None }
            Some(kept)
        };
        state.mstore.agent_seat_set(id, back.as_ref()).map_err(|e| Refused::new(e.to_string()))?;
        seats_changed(state);
    }
    put_seats_set(state, &board.id, |set| set.retain(|e| !(e["agent"] == id && e["field"].as_str().unwrap_or("qualifier") == field)), now)
}

/// Retire: clear the factory seat from every agent that still holds it and that `actor` may change. Returns what was cleared, for
/// undo, and how many seats were left because `actor` may not change them.
pub(super) fn clear_for_retire(state: &AppState, actor: &Actor, rec: &FactoryRecord) -> (Vec<Value>, usize) {
    let (mut cleared, mut kept) = (Vec::new(), 0);
    // A `kept` seat is not the factory's to clear.
    for e in rec.record["seats_set"].as_array().into_iter().flatten().filter(|e| e["kept"] != true) {
        let (id, seat, field) = (e["agent"].as_str().unwrap_or_default(), e["seat"].as_str().unwrap_or_default(), e["field"].as_str().unwrap_or("qualifier"));
        let Some(mut current) = state.mstore.agent_seat_get(id).filter(|s| holds(s, field, seat)) else { continue };
        if may_write(state, actor, id).is_err() {
            kept += 1;
            continue;
        }
        if field == "area" { current.area = None } else { current.qualifier = None }
        if state.mstore.agent_seat_set(id, Some(&current)).is_ok() {
            cleared.push(json!({ "agent": id, "seat": seat, "field": field }));
        }
    }
    if !cleared.is_empty() {
        seats_changed(state);
    }
    (cleared, kept)
}

/// Undo a retire: the cleared seats are given back to agents whose field is still empty, where `actor` may change the seat.
pub(super) fn reseat(state: &AppState, actor: &Actor, cleared: &[Value]) {
    let mut given = false;
    for e in cleared {
        let (id, seat, field) = (e["agent"].as_str().unwrap_or_default(), e["seat"].as_str().unwrap_or_default(), e["field"].as_str().unwrap_or("qualifier"));
        let Some(mut current) = state.mstore.agent_seat_get(id) else { continue };
        if field_of(&current, field).is_some_and(|v| !v.trim().is_empty()) {
            continue;
        }
        if may_write(state, actor, id).is_err() {
            continue;
        }
        if field == "area" { current.area = Some(seat.to_string()) } else { current.qualifier = Some(seat.to_string()) }
        given |= state.mstore.agent_seat_set(id, Some(&current)).is_ok();
    }
    if given {
        seats_changed(state);
    }
}

#[cfg(test)]
#[path = "factory_staff_tests.rs"]
mod tests;
