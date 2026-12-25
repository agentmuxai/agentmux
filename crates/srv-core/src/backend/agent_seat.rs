// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Agent seats: an agent's role, the agent it reports to (its lead) and what
//! it owns (its area), `SPEC_AGENT_SEATS_IN_THE_UI_2026_10_23.md`.
//!
//! A seat is stored on the agent's shared definition record
//! (`DefinitionRecordV1::seat`), set by the operator through `agent.setSeat`
//! or by an agent through `Agents set_seat` (`app_api/agent_seats.rs`). This module holds what reads and writes have in common:
//! the validation of a new seat (§2), the effective seat of a spawned worker
//! that has none of its own, and the summary shown in MuxAPI's `Agents list`,
//! a LAN peer's agent list and My Agents (§4, §5). Seats inform, with one
//! exception: they decide who may change another agent's seat ([`may_change_seat`]).

use std::collections::HashSet;

use crate::backend::rpc_types::{SeatInput, SeatLead, SeatSummary};
use crate::backend::storage::store::Store;
use crate::backend::storage::AgentDefinition;
use crate::registry::AgentSeat;

/// The roles a seat may name, as stored.
pub const ROLES: [&str; 7] = [FOREMAN_ROLE, "leader", "worker", "specialist", "platform_tester", "analyst", SUPER_ROLE];
/// The role of the one agent the person works with, above the leaders: at most one in the shared agent roster, and never
/// the super agent. It does with seats and retiring what a leader does ([`leads_the_roster`]).
pub const FOREMAN_ROLE: &str = "foreman";
/// The role of the one agent that reviews sensitive operations
/// (`SPEC_SUPER_AGENT_2026_10_25.md`): at most one in the shared agent roster,
/// since a seat is stored on the shared definition.
pub const SUPER_ROLE: &str = "super";
/// The worker's leader, `{agent, id}`, kept on the worker's definition (agent
/// content) as well as on its pane, so a worker reopened from My Agents, whose
/// new pane has no `agent:coached_by`, is still a worker: it can't spawn and
/// still counts toward its leader's limit. srv writes it; `setagentcontent`
/// refuses it from a client, and a fork of a worker doesn't inherit it.
pub const WORKER_OF_CONTENT: &str = "agent:worker_of";

/// The leader definition `def_id` is a worker of, if any.
pub fn worker_of(mstore: &Store, def_id: &str) -> Option<String> {
    let content = mstore.agent_content_get(def_id, WORKER_OF_CONTENT).ok()??;
    let value: serde_json::Value = serde_json::from_str(&content.content).ok()?;
    value.get("id")?.as_str().map(str::to_string)
}

pub const MAX_QUALIFIER_CHARS: usize = 40;
pub const MAX_AREA_CHARS: usize = 120;
/// The spec gives `lane` no limit; it's a short name, like the qualifier.
pub const MAX_LANE_CHARS: usize = 40;
/// The most further leads (`also_leads`) a seat names.
pub const MAX_ALSO_LEADS: usize = 4;
/// A lead uid longer than this can't be one srv minted; it's cut, not kept,
/// when it arrives from a LAN peer.
const MAX_LEAD_ID_CHARS: usize = 128;
/// How far [`validate`] follows a chain of leads before calling it a cycle.
const MAX_CHAIN: usize = 256;
/// The qualifier of a spawned worker's effective seat.
pub const SPAWNED_QUALIFIER: &str = "spawned";

/// A lead that is an agent on another machine, `Name@host` as `Agents list` shows it. A uid srv minted
/// holds no `@`.
pub fn is_remote_lead(lead: &str) -> bool {
    lead.contains('@')
}

/// Whether a seat names its agent this computer's steward in words: the word itself in its qualifier or the line about
/// what it owns. A longer word ("stewards", for who leads them) is not it, since a wrong match tells an agent what it
/// is. It counts only while no agent holds the duty ([`is_steward`]).
pub fn seat_says_steward(seat: &AgentSeat) -> bool {
    [seat.qualifier.as_deref(), seat.area.as_deref()]
        .into_iter()
        .flatten()
        .any(|text| text.split(|c: char| !c.is_alphanumeric()).any(|word| word.eq_ignore_ascii_case("steward")))
}

/// Whether `role` is one a seat may name.
pub fn is_role(role: &str) -> bool {
    ROLES.contains(&role)
}

/// `text` on one line: trimmed, every run of whitespace (newlines included)
/// one space, control characters dropped. `None` when nothing is left.
fn one_line(text: Option<&str>) -> Option<String> {
    let cleaned: String = text?
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .filter(|c| !c.is_control())
        .collect();
    (!cleaned.is_empty()).then_some(cleaned)
}

fn within(field: &str, value: Option<String>, max: usize) -> Result<Option<String>, String> {
    match value {
        Some(v) if v.chars().count() > max => Err(format!("INVALID_ARG: {field} is at most {max} characters (got {})", v.chars().count())),
        v => Ok(v),
    }
}

/// Validate the seat the operator asks for on agent `agent_id`, and stamp it
/// with `now_ms` (§2). `is_agent` says whether a uid is an agent on this
/// machine; `lead_of` gives an agent's current lead (its effective seat's),
/// which is how a cycle is found: following leads from the new lead must not
/// come back to `agent_id`.
///
/// A lead is an agent this machine has a definition for, or one on another machine
/// (`Name@host`, [`is_remote_lead`]), which the caller has already checked against the LAN
/// directory and says so through `is_agent`: a peer lists agents by name, so there is no uid here
/// to check it against.
pub fn validate(
    agent_id: &str,
    input: &SeatInput,
    now_ms: i64,
    is_agent: impl Fn(&str) -> bool,
    lead_of: impl Fn(&str) -> Option<String>,
) -> Result<AgentSeat, String> {
    let role = input.role.trim();
    if !is_role(role) {
        return Err(format!("INVALID_ARG: unknown role '{role}'; one of: {}", ROLES.join(", ")));
    }
    let qualifier = within("qualifier", one_line(input.qualifier.as_deref()), MAX_QUALIFIER_CHARS)?;
    let area = within("area", one_line(input.area.as_deref()), MAX_AREA_CHARS)?;
    let lane = within("lane", one_line(input.lane.as_deref()), MAX_LANE_CHARS)?;
    let lead = input.lead.as_deref().map(str::trim).filter(|l| !l.is_empty()).map(str::to_string);
    if let Some(lead) = &lead {
        if lead == agent_id {
            return Err("INVALID_ARG: an agent can't be its own lead".to_string());
        }
        if !is_agent(lead) {
            return Err(format!("INVALID_ARG: lead {lead} is not an agent on this machine"));
        }
        no_cycle(agent_id, lead, lead_of)?;
    }
    // Absent leaves the agent's list as it is: the caller that holds the stored seat keeps it (`kept_also_leads`).
    let also_leads = match &input.also_leads {
        Some(list) => also_leads_of(agent_id, lead.as_deref(), list, &is_agent)?,
        None => Vec::new(),
    };
    Ok(AgentSeat { role: role.to_string(), qualifier, lead, also_leads, area, lane, prior_role: None, set_at_ms: now_ms })
}

/// The further leads `list` asks for, checked: at most [`MAX_ALSO_LEADS`] once blanks are dropped, no duplicate, never the agent
/// itself or its primary lead, each an agent on this machine (or one on another machine the caller has checked, as for `lead`).
/// They add no cycle: the tree is built from the primary lead only.
fn also_leads_of(agent_id: &str, primary: Option<&str>, list: &[String], is_agent: &impl Fn(&str) -> bool) -> Result<Vec<String>, String> {
    let named: Vec<&str> = list.iter().map(|l| l.trim()).filter(|l| !l.is_empty()).collect();
    if named.len() > MAX_ALSO_LEADS {
        return Err(format!("INVALID_ARG: also_leads is at most {MAX_ALSO_LEADS} (got {})", named.len()));
    }
    let mut out: Vec<String> = Vec::with_capacity(named.len());
    for lead in named {
        if lead == agent_id {
            return Err("INVALID_ARG: an agent can't also report to itself".to_string());
        }
        if primary.is_some_and(|p| p.eq_ignore_ascii_case(lead)) {
            return Err(format!("INVALID_ARG: {lead} is already the primary lead, so it is not also a lead"));
        }
        if out.iter().any(|o| o.eq_ignore_ascii_case(lead)) {
            return Err(format!("INVALID_ARG: {lead} appears twice in also_leads"));
        }
        if !is_agent(lead) {
            return Err(format!("INVALID_ARG: also lead {lead} is not an agent on this machine"));
        }
        out.push(lead.to_string());
    }
    Ok(out)
}

/// The further leads a seat keeps when a change names none (`also_leads` absent): the stored ones, less any that became the
/// primary lead in the same change.
pub fn kept_also_leads(stored: &[String], primary: Option<&str>) -> Vec<String> {
    stored.iter().filter(|l| !primary.is_some_and(|p| p.eq_ignore_ascii_case(l))).cloned().collect()
}

/// Refuse `lead` as `agent_id`'s lead when following leads from it comes
/// back to `agent_id`. Also checked when a spawned worker's seat is cleared:
/// its leader becomes its lead again.
pub fn no_cycle(agent_id: &str, lead: &str, lead_of: impl Fn(&str) -> Option<String>) -> Result<(), String> {
    let mut seen = HashSet::new();
    let mut next = Some(lead.to_string());
    while let Some(id) = next {
        if id == agent_id {
            return Err(format!("INVALID_ARG: {lead} already reports to this agent, so it can't be its lead (a cycle)"));
        }
        if !seen.insert(id.clone()) || seen.len() > MAX_CHAIN {
            // A cycle above this agent, already stored: not this seat's.
            break;
        }
        next = lead_of(&id);
    }
    Ok(())
}

/// The seat a definition is shown with: its stored seat, or, for a spawned
/// worker (`agent:worker_of`) with none, role worker, qualifier "spawned"
/// and its leader as lead (§2). Computed when read, never stored; a seat the
/// operator sets wins. `def.seat` must be the stored one, as
/// `agent_def_list` reads it.
pub fn effective_seat(mstore: &Store, def: &AgentDefinition) -> Option<AgentSeat> {
    if def.seat.is_some() {
        return def.seat.clone();
    }
    if def.is_seeded != 0 {
        return None;
    }
    spawned_seat(worker_of(mstore, &def.id))
}

/// The effective seat of a worker of `leader`, if any.
fn spawned_seat(leader: Option<String>) -> Option<AgentSeat> {
    leader.map(|leader| AgentSeat {
        role: "worker".to_string(),
        qualifier: Some(SPAWNED_QUALIFIER.to_string()),
        lead: Some(leader),
        ..Default::default()
    })
}

/// [`effective_seat`] by uid, for a reader that has no definition list: the
/// stored seat from the shared record, else the spawned one.
pub fn effective_seat_by_id(mstore: &Store, id: &str) -> Option<AgentSeat> {
    mstore
        .agent_seat_get(id)
        .or_else(|| spawned_seat(worker_of(mstore, id)))
}

/// The uid of the agent whose stored seat is the super agent's, if any.
pub fn super_holder(mstore: &Store, defs: &[AgentDefinition]) -> Option<String> {
    holder_of(mstore, defs, SUPER_ROLE)
}

/// The uid of the agent whose stored seat is the foreman's, if any.
pub fn foreman_holder(mstore: &Store, defs: &[AgentDefinition]) -> Option<String> {
    holder_of(mstore, defs, FOREMAN_ROLE)
}

fn holder_of(mstore: &Store, defs: &[AgentDefinition], role: &str) -> Option<String> {
    defs.iter()
        .filter(|d| d.is_seeded == 0)
        .find(|d| mstore.agent_seat_get(&d.id).is_some_and(|s| s.role == role))
        .map(|d| d.id.clone())
}

/// The uid of the agent that holds this computer's steward duty, if any. There is no steward role: the duty is held beside a
/// role, and the steward is who the machine's own notes go to (a low disk, a flag of the record).
pub fn steward_holder(mstore: &Store, defs: &[AgentDefinition]) -> Option<String> {
    defs.iter()
        .filter(|d| d.is_seeded == 0)
        .find(|d| mstore.agent_steward_get(&d.id))
        .map(|d| d.id.clone())
}

/// Whether the agent `id`, whose seat is `seat`, is this computer's steward: the one holding the duty (`holder`, from
/// [`steward_holder`]); while nobody holds it, one whose seat says so ([`seat_says_steward`]).
pub fn is_steward(holder: Option<&str>, id: &str, seat: &AgentSeat) -> bool {
    match holder {
        Some(holder) => holder == id,
        None => seat_says_steward(seat),
    }
}

/// The role of a leader.
pub const LEADER_ROLE: &str = "leader";

/// Whether `role` may change any agent's seat and retire any agent: a leader, the foreman or the super agent.
pub fn leads_the_roster(role: &str) -> bool {
    [LEADER_ROLE, FOREMAN_ROLE, SUPER_ROLE].contains(&role)
}

/// Whether the agent `uid` (`None`: an agent on another machine) may give an agent whose role is `current` the role
/// `new_role`. A leader's role and the foreman's are given only by the super agent or this computer's foreman, and by
/// the person in their own window. A role already held, or a lower one, is not checked here.
pub fn may_give_rank(mstore: &Store, defs: &[AgentDefinition], uid: Option<&str>, current: Option<&str>, new_role: &str) -> Result<(), String> {
    let (raises, what) = match new_role {
        FOREMAN_ROLE => (current != Some(FOREMAN_ROLE), "the foreman"),
        LEADER_ROLE => (!matches!(current, Some(LEADER_ROLE | FOREMAN_ROLE)), "a leader"),
        _ => (false, ""),
    };
    let ranks = || uid.is_some() && (super_holder(mstore, defs).as_deref() == uid || foreman_holder(mstore, defs).as_deref() == uid);
    if !raises || ranks() {
        return Ok(());
    }
    Err(format!("only the person, the super agent or the foreman makes an agent {what}: ask one of them"))
}

/// How one agent stands to another's seat: its primary lead (`lead`, which holds a lead's powers over the seat), one of its further
/// leads (`also_leads`, which assign and unblock its work and are given nothing more), or neither.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LeadRelation {
    Primary,
    Also,
    NotALead,
}

impl LeadRelation {
    /// A primary lead: the only relation that changes the seat, retires or exports the agent, reads its history, changes its
    /// scheduled jobs, mutes it, or approves what needs a lead's approval.
    pub fn is_primary(self) -> bool {
        self == Self::Primary
    }

    /// Primary or further: what assigns and unblocks its work.
    pub fn is_lead(self) -> bool {
        self != Self::NotALead
    }
}

/// The primary lead of `seat`, as written: an agent's uid, or `Name@host` for one on another machine. Every reader of a seat's lead
/// comes through here, [`all_leads`] or [`lead_relation`], and so says which one it means (`no_direct_reads_of_a_seats_lead`).
pub fn primary_lead(seat: &AgentSeat) -> Option<&str> {
    seat.lead.as_deref().filter(|l| !l.is_empty())
}

/// The primary lead of the agent `id` (its effective seat's), as written.
pub fn primary_lead_of(mstore: &Store, id: &str) -> Option<String> {
    effective_seat_by_id(mstore, id).and_then(|seat| primary_lead(&seat).map(str::to_string))
}

/// Every lead of `seat`, the primary one first: for the question "does anyone report to this agent".
pub fn all_leads(seat: &AgentSeat) -> impl Iterator<Item = &str> {
    primary_lead(seat).into_iter().chain(seat.also_leads.iter().map(String::as_str))
}

/// How `actor` (an agent's uid) stands to the agent whose effective seat is `seat`, `same` saying whether two names are one agent.
pub fn lead_relation_in(seat: Option<&AgentSeat>, actor: &str, same: impl Fn(&str, &str) -> bool) -> LeadRelation {
    let Some(seat) = seat else { return LeadRelation::NotALead };
    if primary_lead(seat).is_some_and(|lead| same(lead, actor)) {
        LeadRelation::Primary
    } else if seat.also_leads.iter().any(|lead| same(lead, actor)) {
        LeadRelation::Also
    } else {
        LeadRelation::NotALead
    }
}

/// How `actor` (an agent's uid) stands to the agent `target_id`: the one rule behind every power a lead has (the spec's section 4).
pub fn lead_relation(mstore: &Store, actor: &str, target_id: &str) -> LeadRelation {
    let seat = effective_seat_by_id(mstore, target_id);
    let canon = |name: &str| crate::backend::ack_policy::canon(mstore, name);
    lead_relation_in(seat.as_ref(), actor, |a, b| a == b || canon(a) == canon(b))
}

/// Who asks to change a seat through `Agents set_seat`.
#[derive(Debug, Clone, Copy)]
pub enum SeatCaller<'a> {
    /// An agent on this machine, by uid.
    Agent(&'a str),
    /// An agent on another machine, `slug@machine`, with the role its own machine lists for it, when it lists one.
    Remote { who: &'a str, role: Option<&'a str> },
}

/// Whether the caller may change the seat of agent `target_id`, to `new_role` (`None`: clear the seat). The rule (#50773):
///
/// - An agent may set its own seat.
/// - Only the super agent or the foreman makes an agent, itself included, a leader or the foreman ([`may_give_rank`]).
/// - Another agent's seat is changed only by its current lead, by a leader, the foreman or the super agent. (A person's own window sets
///   seats through `agent.setSeat`, which does not come here.)
/// - The super seat moves only from its holder: nobody else names another agent super, or takes the seat from the holder.
///
/// `Err` is the refusal, saying why and whom to ask.
pub fn may_change_seat(mstore: &Store, defs: &[AgentDefinition], caller: SeatCaller<'_>, target_id: &str, new_role: Option<&str>) -> Result<(), String> {
    let holder = super_holder(mstore, defs);
    let caller_uid = match caller {
        SeatCaller::Agent(uid) => Some(uid),
        SeatCaller::Remote { .. } => None,
    };
    let itself = caller_uid == Some(target_id);
    let is_holder = holder.as_deref().is_some() && holder.as_deref() == caller_uid;
    let ask = "ask the agent's lead or a leader to change it";
    let role = match caller {
        SeatCaller::Agent(uid) => effective_seat_by_id(mstore, uid).map(|s| s.role),
        SeatCaller::Remote { role, .. } => role.map(str::to_string),
    };
    let leads = role.as_deref().is_some_and(leads_the_roster);
    if new_role == Some(SUPER_ROLE) {
        match holder.as_deref() {
            // Nobody holds it: only a leader (or the person, through the window) sets it, for itself or another agent.
            None if !leads => return Err("the super seat is vacant: only a leader or the person sets it; ask one".to_string()),
            Some(h) if h != target_id && !is_holder => {
                let name = defs.iter().find(|d| d.id == h).map_or(h, |d| d.name.as_str());
                return Err(format!("only the super agent ({name}) or the person can move the super seat; ask them"));
            }
            _ => {}
        }
    }
    if holder.as_deref() == Some(target_id) && !itself {
        return Err("the super agent's seat is changed only by the super agent or the person: ask them".to_string());
    }
    if let Some(new_role) = new_role {
        let current = effective_seat_by_id(mstore, target_id).map(|s| s.role);
        may_give_rank(mstore, defs, caller_uid, current.as_deref(), new_role)?;
    }
    if itself {
        return Ok(());
    }
    // Only the primary lead changes a seat: a further lead assigns work and nothing more.
    let led = match caller {
        SeatCaller::Agent(uid) => lead_relation(mstore, uid, target_id).is_primary(),
        SeatCaller::Remote { who, .. } => effective_seat_by_id(mstore, target_id).is_some_and(|s| primary_lead(&s).is_some_and(|lead| lead.eq_ignore_ascii_case(who))),
    };
    if led || leads {
        return Ok(());
    }
    let name = defs.iter().find(|d| d.id == target_id).map_or(target_id, |d| d.name.as_str());
    Err(format!("only {name}, its lead, a leader, the foreman or the super agent can change its seat: {ask}"))
}

/// Give every definition in `defs` (as `agent_def_list` returns them) its
/// effective seat.
pub fn apply_effective_seats(mstore: &Store, defs: &mut [AgentDefinition]) {
    for def in defs.iter_mut() {
        if def.seat.is_none() {
            def.seat = effective_seat(mstore, def);
        }
    }
}

/// A seat as shown, with its lead's name from `name_of` (§4).
pub fn summarize(seat: &AgentSeat, name_of: impl Fn(&str) -> Option<String>) -> SeatSummary {
    // A lead on another machine is named as it was set: "AgentY@narko".
    let lead_of = |id: &String| SeatLead { id: id.clone(), name: name_of(id).or_else(|| is_remote_lead(id).then(|| id.clone())) };
    SeatSummary {
        role: seat.role.clone(),
        qualifier: seat.qualifier.clone(),
        lead: seat.lead.as_ref().map(lead_of),
        also_leads: (!seat.also_leads.is_empty()).then(|| seat.also_leads.iter().map(lead_of).collect()),
        area: seat.area.clone(),
        // Not part of the seat: [`summary_in`] reads it from the record.
        steward: None,
    }
}

/// The summary of the seat definition `def_id` is shown with (its effective
/// seat), its lead named from `defs`. `defs` is `agent_def_list`'s, so each
/// carries its stored seat. `None` when it has no seat.
pub fn summary_in(mstore: &Store, defs: &[AgentDefinition], def_id: &str) -> Option<SeatSummary> {
    let def = defs.iter().find(|d| d.id == def_id)?;
    let seat = effective_seat(mstore, def)?;
    let mut summary = summarize(&seat, |id| defs.iter().find(|d| d.id == id).map(|d| d.name.clone()));
    summary.steward = mstore.agent_steward_get(def_id).then_some(true);
    Some(summary)
}

/// [`summary_in`] by uid, for a reader that has no definition list. The
/// list is `agent_def_list`'s, which lays each shared record over the local
/// row, so a lead renamed in another channel is named as My Agents names it
/// (`agent_def_get` returns the local row as it is).
pub fn summary_by_id(mstore: &Store, id: &str) -> Option<SeatSummary> {
    let defs = mstore.agent_def_list().ok()?;
    summary_in(mstore, &defs, id)
}

/// The block meta key an agent pane keeps its agent's seat summary under,
/// for the pane header's tooltip (§4). Seeded at `agent.open`, as `ui:color`
/// is, and refreshed by `agent.setSeat` ([`stale_seat_meta`]).
pub const SEAT_META_KEY: &str = "agent:seat";

/// `agent:seat` as a meta value: the summary, or `null` for none, which a
/// meta patch reads as "remove the key".
pub fn seat_meta(summary: Option<&SeatSummary>) -> serde_json::Value {
    summary.and_then(|s| serde_json::to_value(s).ok()).unwrap_or(serde_json::Value::Null)
}

/// Put agent `id`'s seat into the meta of a pane being opened for it, when
/// it has one.
pub fn seed_meta(mstore: &Store, id: &str, meta: &mut crate::backend::obj::MetaMapType) {
    if let Some(seat) = summary_by_id(mstore, id) {
        meta.insert(SEAT_META_KEY.to_string(), seat_meta(Some(&seat)));
    }
}

/// The agent panes among `blocks` whose `agent:seat` no longer matches the
/// seat `summary_of` gives their agent now, each with the value to patch in.
/// `summary_of` is asked once per agent.
pub fn stale_seat_meta(
    blocks: &[crate::backend::obj::Block],
    mut summary_of: impl FnMut(&str) -> Option<SeatSummary>,
) -> Vec<(String, serde_json::Value)> {
    let mut by_agent: std::collections::HashMap<String, serde_json::Value> = std::collections::HashMap::new();
    let mut stale = Vec::new();
    for block in blocks {
        if crate::backend::obj::meta_get_string(&block.meta, "view", "") != "agent" || crate::backend::obj::is_history_reader(&block.meta) {
            continue;
        }
        let agent_id = crate::backend::obj::meta_get_string(&block.meta, "agentId", "");
        if agent_id.is_empty() {
            continue;
        }
        let want = by_agent
            .entry(agent_id.clone())
            .or_insert_with(|| seat_meta(summary_of(&agent_id).as_ref()))
            .clone();
        let have = block.meta.get(SEAT_META_KEY).cloned().unwrap_or(serde_json::Value::Null);
        if have != want {
            stale.push((block.oid.clone(), want));
        }
    }
    stale
}

/// A seat summary a LAN peer sent, made safe to show (§5): a known role
/// only, each text on one line and within its limit (cut, not refused: the
/// peer validated it, this only bounds it). `None` when it can't be read.
pub fn sanitize_peer_summary(value: &serde_json::Value, max_name_chars: usize) -> Option<SeatSummary> {
    let summary: SeatSummary = serde_json::from_value(value.clone()).ok()?;
    if !is_role(&summary.role) {
        return None;
    }
    let cut = |text: Option<&str>, max: usize| one_line(text).map(|t| t.chars().take(max).collect::<String>());
    Some(SeatSummary {
        role: summary.role,
        qualifier: cut(summary.qualifier.as_deref(), MAX_QUALIFIER_CHARS),
        lead: summary.lead.and_then(|l| {
            let id = cut(Some(&l.id), MAX_LEAD_ID_CHARS)?;
            Some(SeatLead { id, name: cut(l.name.as_deref(), max_name_chars) })
        }),
        also_leads: summary
            .also_leads
            .map(|list| {
                list.into_iter()
                    .take(MAX_ALSO_LEADS)
                    .filter_map(|l| {
                        let id = cut(Some(&l.id), MAX_LEAD_ID_CHARS)?;
                        Some(SeatLead { id, name: cut(l.name.as_deref(), max_name_chars) })
                    })
                    .collect::<Vec<_>>()
            })
            .filter(|list| !list.is_empty()),
        area: cut(summary.area.as_deref(), MAX_AREA_CHARS),
        steward: summary.steward.filter(|held| *held),
    })
}

#[cfg(test)]
#[path = "agent_seat_tests.rs"]
mod tests;
