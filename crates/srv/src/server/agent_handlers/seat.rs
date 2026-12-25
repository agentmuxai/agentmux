// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `agent.setSeat`: the operator sets or clears an agent's seat
//! (`SPEC_AGENT_SEATS_IN_THE_UI_2026_10_23.md` §3). A connection registered
//! as an agent is refused here; an agent sets seats through MuxAPI's `Agents
//! set_seat` (`app_api/agent_seats.rs`), which shares the checks below
//! ([`plan_seats`]) and records the agent as the one who set them.

use std::sync::Arc;

use crate::backend::rpc::engine::WshRpcEngine;
use crate::backend::rpc_types::{AgentSetSeatResult, CommandAgentSetSeatData, RpcContext, SeatInput, COMMAND_AGENT_SET_SEAT};
use crate::backend::storage::store::Store;
use crate::backend::storage::AgentDefinition;
use crate::registry::AgentSeat;

use super::super::AppState;

pub fn register(engine: &Arc<WshRpcEngine>, state: &AppState) {
    let state = state.clone();
    engine.register_typed(COMMAND_AGENT_SET_SEAT, move |cmd: CommandAgentSetSeatData, ctx| {
        let state = state.clone();
        async move {
            operator_only(&ctx)?;
            let mstore = state.mstore.clone();
            let result = tokio::task::spawn_blocking(move || set_seat(&mstore, cmd))
                .await
                .map_err(|e| format!("agent.setSeat: {e}"))??;
            state.broker.publish_event::<crate::backend::mps_events::AgentsChanged>(&(), vec![], 0);
            refresh_pane_seats(&state).await;
            Ok(result)
        }
    });
}

/// Bring the `agent:seat` of every open agent pane up to date, so the pane
/// header's tooltip shows the seat just set, or a lead's new name after a
/// rename (§4). Best-effort: a pane that
/// can't be patched shows the old seat until it's opened again.
pub(crate) async fn refresh_pane_seats(state: &AppState) {
    use crate::backend::agent_seat::{stale_seat_meta, summary_in, SEAT_META_KEY};
    let mstore = state.mstore.clone();
    let stale = tokio::task::spawn_blocking(move || {
        let blocks = mstore.get_all::<crate::backend::obj::Block>().unwrap_or_default();
        // Listed once: the overlaid definitions name each lead (#5382).
        let defs = mstore.agent_def_list().unwrap_or_default();
        stale_seat_meta(&blocks, |id| summary_in(&mstore, &defs, id))
    })
    .await
    .unwrap_or_default();
    for (block_id, value) in stale {
        let patch = serde_json::json!({ SEAT_META_KEY: value });
        let events = crate::server::service::dispatch_to_reducer(
            state,
            agentmux_common::ipc::Command::UpdateBlockMeta { block_id, meta_patch: patch },
        )
        .await;
        for ev in &events {
            if let Err(e) = crate::persist_subscriber::apply_event_to_mstore(ev, &state.mstore) {
                tracing::warn!("agent.setSeat: pane seat refresh failed: {e}");
            }
        }
        crate::server::service::publish_events(state, &events);
    }
}

/// Refuse a connection registered as an agent (`bus:register`), the same
/// rule as Tower's and the browser profiles' RPCs: only the operator's own
/// client sets a seat, an agent's own included.
fn operator_only(ctx: &RpcContext) -> Result<(), String> {
    ctx.operator_only("only the operator sets an agent's seat")
}

/// One seat to set (`Some`) or clear (`None`) on the agent whose uid is `agent_id`.
pub(crate) struct SeatChange {
    pub agent_id: String,
    pub seat: Option<SeatInput>,
}

/// A seat change that passed every check, ready to write.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PlannedSeat {
    pub agent_id: String,
    pub name: String,
    pub slug: String,
    pub seat: Option<AgentSeat>,
    /// What happens to the steward duty: `Some(true)` gives it, `Some(false)` takes it, `None` leaves it.
    pub steward: Option<bool>,
    /// The further leads the agent had before the change, for the audit line.
    pub also_leads_before: Vec<String>,
}

/// Who made a seat change, for the log: the operator's window, or an agent.
pub(crate) enum SeatActor<'a> {
    Operator,
    Agent { uid: &'a str, name: &'a str },
}

/// Check every change as it will stand once all of them are written: a lead
/// may be an agent set in the same call, and a cycle through two changes of one
/// call is a cycle. Nothing is written. `refuse` starts the message of the
/// two "no such agent" refusals, so each caller names itself. `remote` are the leads on other
/// machines (`Name@host`) the caller checked against the LAN directory and accepts in this call.
pub(crate) fn plan_seats(
    mstore: &Store,
    defs: &[AgentDefinition],
    changes: &[SeatChange],
    refuse: &str,
    remote: &[String],
) -> Result<Vec<PlannedSeat>, String> {
    use std::collections::HashMap;
    let now = agentmux_common::time::now_ms();
    // The lead each changed agent will have once every change is written.
    let mut pending: HashMap<String, Option<String>> = HashMap::new();
    // Each seat is checked on its own first (a lead is an agent here, it isn't
    // itself); cycles are checked below against the whole call, so the answer
    // doesn't depend on the order of the changes.
    let alone = |_: &str| None;
    let mut planned = Vec::with_capacity(changes.len());
    for change in changes {
        let agent_id = change.agent_id.trim().to_string();
        let Some(def) = defs.iter().find(|d| d.id == agent_id) else {
            return Err(format!("{refuse}agent {agent_id} not found"));
        };
        if def.is_seeded != 0 {
            return Err(format!("{refuse}{} is a template; only an agent has a seat", def.name));
        }
        let (seat, lead_after) = match &change.seat {
            None => {
                // A spawned worker's leader becomes its lead again (#5378).
                let leader = crate::server::app_api::agent_spawn::worker_of(mstore, &agent_id);
                (None, leader)
            }
            Some(input) => {
                let seat = crate::backend::agent_seat::validate(
                    &agent_id,
                    input,
                    now,
                    |id| defs.iter().any(|d| d.id == id && d.is_seeded == 0) || remote.iter().any(|r| r == id),
                    alone,
                )?;
                let mut seat = seat;
                if input.also_leads.is_none() {
                    // Absent leaves the list as it is.
                    let stored = mstore.agent_seat_get(&agent_id).map(|s| s.also_leads).unwrap_or_default();
                    seat.also_leads = crate::backend::agent_seat::kept_also_leads(&stored, seat.lead.as_deref());
                }
                let lead = seat.lead.clone();
                (Some(seat), lead)
            }
        };
        pending.insert(agent_id.clone(), lead_after);
        let also_leads_before = mstore.agent_seat_get(&agent_id).map(|s| s.also_leads).unwrap_or_default();
        // A cleared seat ends the duty: there is no duty without a seat.
        let steward = match &change.seat {
            Some(input) => input.steward,
            None => mstore.agent_steward_flag(&agent_id).then_some(false),
        };
        planned.push(PlannedSeat { agent_id, name: def.name.clone(), slug: def.slug.clone(), seat, steward, also_leads_before });
    }
    // The graph as it will stand: a changed agent has the lead of its change,
    // any other the lead it has now.
    let lead_of = |id: &str| match pending.get(id) {
        Some(lead) => lead.clone(),
        None => defs
            .iter()
            .find(|d| d.id == id)
            .and_then(|d| crate::backend::agent_seat::effective_seat(mstore, d))
            .and_then(|s| s.lead),
    };
    for p in &planned {
        if let Some(Some(lead)) = pending.get(&p.agent_id) {
            crate::backend::agent_seat::no_cycle(&p.agent_id, lead, lead_of)?;
        }
    }
    one_foreman(mstore, defs, &planned, refuse)?;
    one_super_agent(mstore, defs, &mut planned, refuse)?;
    one_steward(mstore, defs, &mut planned, refuse)?;
    Ok(planned)
}

/// At most one agent holds the `foreman` seat: a second one is refused, naming the present one. An agent has one role, so
/// the foreman and the super agent are never the same agent.
fn one_foreman(mstore: &Store, defs: &[AgentDefinition], planned: &[PlannedSeat], refuse: &str) -> Result<(), String> {
    use crate::backend::agent_seat::{foreman_holder, FOREMAN_ROLE, SUPER_ROLE};
    let becomes = |p: &PlannedSeat, role: &str| p.seat.as_ref().is_some_and(|s| s.role == role);
    let had = |id: &str, role: &str| mstore.agent_seat_get(id).is_some_and(|s| s.role == role);
    if let Some(p) = planned.iter().find(|p| becomes(p, SUPER_ROLE) && had(&p.agent_id, FOREMAN_ROLE)) {
        let name = &p.name;
        return Err(format!("{refuse}{name} is the foreman, and one agent can't be both the foreman and the super agent: choose another agent, or give {name} another role first"));
    }
    let mut new = planned.iter().filter(|p| becomes(p, FOREMAN_ROLE) && !had(&p.agent_id, FOREMAN_ROLE));
    let Some(first) = new.next() else {
        return Ok(());
    };
    if new.next().is_some() {
        return Err(format!("{refuse}only one agent can be the foreman"));
    }
    if had(&first.agent_id, SUPER_ROLE) && !planned.iter().any(|p| p.agent_id != first.agent_id && becomes(p, SUPER_ROLE)) {
        let name = &first.name;
        return Err(format!("{refuse}{name} is the super agent, and one agent can't be both the super agent and the foreman: choose another agent, or move the super role first"));
    }
    let Some(holder) = foreman_holder(mstore, defs).filter(|h| *h != first.agent_id) else {
        return Ok(());
    };
    // The holder may be in the same call, set to another role: that makes room.
    if planned.iter().any(|p| p.agent_id == holder && !becomes(p, FOREMAN_ROLE)) {
        return Ok(());
    }
    let name = defs.iter().find(|d| d.id == holder).map_or(holder.as_str(), |d| d.name.as_str());
    Err(format!("{refuse}{name} is already the foreman: give {name} another role first (its Seat), then name the new one"))
}

/// At most one agent holds the `super` seat: naming a second one moves it. The
/// agent that held it goes back to the role it had (`prior_role`, else
/// worker), keeping its qualifier, lead and area. An agent made super
/// remembers the role it had.
fn one_super_agent(mstore: &Store, defs: &[AgentDefinition], planned: &mut Vec<PlannedSeat>, refuse: &str) -> Result<(), String> {
    use crate::backend::agent_seat::{super_holder, SUPER_ROLE};
    let is_super = |p: &PlannedSeat| p.seat.as_ref().is_some_and(|s| s.role == SUPER_ROLE);
    let mut new_supers = planned.iter().filter(|p| is_super(p));
    let Some(new_super) = new_supers.next().map(|p| p.agent_id.clone()) else {
        return Ok(());
    };
    if new_supers.next().is_some() {
        return Err(format!("{refuse}only one agent can be the super agent"));
    }
    for p in planned.iter_mut().filter(|p| is_super(p)) {
        let was = mstore.agent_seat_get(&p.agent_id);
        let seat = p.seat.as_mut().expect("a super seat");
        seat.prior_role = match was {
            Some(w) if w.role == SUPER_ROLE => w.prior_role,
            Some(w) => Some(w.role),
            None => None,
        };
    }
    let Some(holder) = super_holder(mstore, defs).filter(|h| *h != new_super) else {
        return Ok(());
    };
    // The holder may be in the same call, set to something else: that stands.
    if planned.iter().any(|p| p.agent_id == holder) {
        return Ok(());
    }
    let (Some(def), Some(mut seat)) = (defs.iter().find(|d| d.id == holder), mstore.agent_seat_get(&holder)) else {
        return Ok(());
    };
    seat.role = seat.prior_role.take().filter(|r| crate::backend::agent_seat::is_role(r) && r != SUPER_ROLE).unwrap_or_else(|| "worker".to_string());
    seat.set_at_ms = agentmux_common::time::now_ms();
    let also_leads_before = seat.also_leads.clone();
    planned.push(PlannedSeat { agent_id: holder, name: def.name.clone(), slug: def.slug.clone(), seat: Some(seat), steward: None, also_leads_before });
    Ok(())
}

/// At most one agent of a computer holds the steward duty. A second is refused, naming the holder, unless the same call takes
/// it from the holder, and then the caller must be allowed to change the holder's seat too. A flag left on an agent that was
/// handed over or moved away holds nothing, and is taken away so it can't come back beside the new steward.
fn one_steward(mstore: &Store, defs: &[AgentDefinition], planned: &mut Vec<PlannedSeat>, refuse: &str) -> Result<(), String> {
    let mut given = planned.iter().filter(|p| p.steward == Some(true));
    let Some(new) = given.next().map(|p| p.agent_id.clone()) else {
        return Ok(());
    };
    if given.next().is_some() {
        return Err(format!("{refuse}a computer has one steward: give the duty to one agent"));
    }
    for def in defs.iter().filter(|d| d.id != new && mstore.agent_steward_flag(&d.id)) {
        let change = planned.iter().position(|p| p.agent_id == def.id);
        if change.is_some_and(|i| planned[i].steward == Some(false)) {
            continue;
        }
        if mstore.agent_steward_get(&def.id) {
            let name = &def.name;
            return Err(format!("{refuse}{name} is already this computer's steward: take the duty from them first (their Seat), then give it to another"));
        }
        if let Some(i) = change {
            planned[i].steward = Some(false);
        } else {
            // With no seat too: an older build can clear a seat and leave the flag, which would count again once the
            // agent is given a seat.
            let seat = mstore.agent_seat_get(&def.id);
            let also_leads_before = seat.as_ref().map(|s| s.also_leads.clone()).unwrap_or_default();
            planned.push(PlannedSeat { agent_id: def.id.clone(), name: def.name.clone(), slug: def.slug.clone(), seat, steward: Some(false), also_leads_before });
        }
    }
    Ok(())
}

/// Write planned seats and log each as an identity change by `actor`. The
/// caller holds the seat lock from the check to here.
pub(crate) fn write_seats(mstore: &Store, planned: &[PlannedSeat], actor: &SeatActor<'_>) -> Result<(), String> {
    // Each seat and duty as it was, so a store error part-way puts the earlier ones back.
    let mut before: Vec<(&str, Option<crate::registry::AgentSeat>, bool)> = Vec::new();
    for p in planned {
        let (was, had) = (mstore.agent_seat_get(&p.agent_id), mstore.agent_steward_flag(&p.agent_id));
        let mut written = mstore.agent_seat_set(&p.agent_id, p.seat.as_ref());
        if written.is_ok() {
            // Listed before the duty is written: a seat can be written and its duty not.
            before.push((&p.agent_id, was, had));
            if let Some(steward) = p.steward {
                written = mstore.agent_steward_set(&p.agent_id, steward);
            }
        }
        if let Err(e) = written {
            for (id, seat, had) in before.iter().rev() {
                if let Err(undo) = mstore.agent_seat_set(id, seat.as_ref()).and_then(|()| mstore.agent_steward_set(id, *had)) {
                    tracing::warn!(target: "identity", agent_id = %id, "agent.setSeat: could not put the seat back: {undo}");
                }
            }
            return Err(format!("agent.setSeat: {e}"));
        }
        let (by, by_uid) = match actor {
            SeatActor::Operator => ("the operator", ""),
            SeatActor::Agent { uid, name } => (*name, *uid),
        };
        match &p.seat {
            Some(s) => tracing::info!(
                target: "identity",
                agent_id = %p.agent_id,
                agent = %p.name,
                role = %s.role,
                lead = %s.lead.as_deref().unwrap_or("the operator"),
                also_leads = %s.also_leads.join(", "),
                also_leads_before = %p.also_leads_before.join(", "),
                steward = ?p.steward,
                by_agent_id = %by_uid,
                "agent.setSeat: {by} set the seat"
            ),
            None => tracing::info!(
                target: "identity",
                agent_id = %p.agent_id,
                agent = %p.name,
                also_leads_before = %p.also_leads_before.join(", "),
                by_agent_id = %by_uid,
                "agent.setSeat: {by} cleared the seat"
            ),
        }
    }
    Ok(())
}

/// Validate and store (or clear) the seat, and log it as an identity change.
pub(super) fn set_seat(mstore: &Store, cmd: CommandAgentSetSeatData) -> Result<AgentSetSeatResult, String> {
    // Held from reading every seat to writing this one, across channels and
    // instances, so two writes can't each pass the cycle check (#5378).
    let _seats = mstore.agent_seat_lock().map_err(|e| format!("agent.setSeat: {e}"))?;
    let defs = mstore.agent_def_list().map_err(|e| format!("agent.setSeat: {e}"))?;
    let change = SeatChange { agent_id: cmd.agent_id.trim().to_string(), seat: cmd.seat };
    let agent_id = change.agent_id.clone();
    // The old foreman steps down first, so there are never two while the seats are written.
    let step_down = cmd.move_foreman.unwrap_or(false).then(|| foreman_steps_down(mstore, &defs, &change)).flatten();
    let changes: Vec<SeatChange> = step_down.into_iter().chain([change]).collect();
    // A lead on another machine, set through MuxAPI, stays when the operator edits the seat's other fields:
    // the window sends the stored lead back. A new one is set with `Agents set_seat`, which checks the LAN.
    let kept_remote: Vec<String> = changes
        .iter()
        .filter_map(|c| defs.iter().find(|d| d.id == c.agent_id))
        .filter_map(|d| crate::backend::agent_seat::effective_seat(mstore, d))
        .flat_map(|s| s.lead.into_iter().chain(s.also_leads))
        .filter(|lead| crate::backend::agent_seat::is_remote_lead(lead))
        .collect();
    let planned = plan_seats(mstore, &defs, &changes, "agent.setSeat: ", &kept_remote)?;
    write_seats(mstore, &planned, &SeatActor::Operator)?;
    Ok(AgentSetSeatResult { seat: planned.into_iter().find(|p| p.agent_id == agent_id).and_then(|p| p.seat) })
}

/// The change that makes room when `change` names a new foreman: the present one keeps the rest of its seat and becomes a
/// leader. `None` when `change` names no foreman, or nobody else is it.
fn foreman_steps_down(mstore: &Store, defs: &[AgentDefinition], change: &SeatChange) -> Option<SeatChange> {
    use crate::backend::agent_seat::{foreman_holder, FOREMAN_ROLE, LEADER_ROLE};
    if !change.seat.as_ref().is_some_and(|s| s.role.trim() == FOREMAN_ROLE) {
        return None;
    }
    let holder = foreman_holder(mstore, defs).filter(|h| *h != change.agent_id)?;
    let was = mstore.agent_seat_get(&holder)?;
    let seat = SeatInput { role: LEADER_ROLE.to_string(), qualifier: was.qualifier, lead: was.lead, also_leads: None, area: was.area, lane: was.lane, steward: None };
    Some(SeatChange { agent_id: holder, seat: Some(seat) })
}

#[cfg(test)]
#[path = "seat_tests.rs"]
mod tests;
