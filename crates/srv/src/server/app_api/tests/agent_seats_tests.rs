// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `Agents set_seat` (`POST /api/v1/agent/seats`), through the handler.

use super::*;
use crate::backend::reactive::handler::get_global_handler;
use crate::backend::storage::agents::test_agent_def;
use crate::backend::storage::AgentDefinition;
use crate::registry::DefinitionStore;
use crate::server::tests::test_state;
use std::sync::Arc;

/// srv with a shared definition store, where seats live.
fn seated_state() -> (AppState, tempfile::TempDir) {
    let state = test_state();
    let dir = tempfile::tempdir().unwrap();
    state.mstore.set_def_registry(Arc::new(DefinitionStore::open(dir.path().join("definitions")).unwrap()));
    (state, dir)
}

fn agent(state: &AppState, agent_type: &str, seeded: bool) -> AgentDefinition {
    let id = uuid::Uuid::new_v4().to_string();
    let mut def = test_agent_def(&id, &format!("Seat {}", &id[..8]), "claude", agent_type, 1, "");
    def.is_seeded = i64::from(seeded);
    state.mstore.agent_def_insert(&mut def).unwrap();
    state.mstore.agent_def_get(&id).unwrap().unwrap()
}

/// An agent that holds the leader role: the caller of every test that sets seats for others.
fn leader(state: &AppState, agent_type: &str) -> AgentDefinition {
    let def = agent(state, agent_type, false);
    set_role(state, &def, "leader");
    def
}

/// The foreman, who alone here (with the super agent) makes another agent a leader.
fn foreman(state: &AppState) -> AgentDefinition {
    let def = agent(state, "host", false);
    set_role(state, &def, "foreman");
    def
}

fn set_role(state: &AppState, def: &AgentDefinition, role: &str) {
    let seat = crate::registry::AgentSeat { role: role.to_string(), ..Default::default() };
    state.mstore.agent_seat_set(&def.id, Some(&seat)).unwrap();
}

async fn call(state: &AppState, caller: Option<&AgentDefinition>, body: Value) -> (StatusCode, Value) {
    let caller = caller.map(|d| Extension(Caller::Agent { uid: d.id.clone() }));
    let req: SetSeatsRequest = serde_json::from_value(body).unwrap();
    let resp = handle_agent_seats(State(state.clone()), caller, Json(req)).await;
    let status = resp.status();
    let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
    (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
}

fn seat_of(state: &AppState, def: &AgentDefinition) -> Option<crate::registry::AgentSeat> {
    state.mstore.agent_seat_get(&def.id)
}

fn audited(by: &AgentDefinition) -> Vec<crate::backend::reactive::AuditLogEntry> {
    get_global_handler()
        .get_audit_log(usize::MAX)
        .into_iter()
        .filter(|e| e.source_agent.as_deref() == Some(by.slug.as_str()))
        .collect()
}

#[tokio::test]
async fn an_agent_sets_a_whole_roster_in_one_call_with_no_words_from_the_operator() {
    let (state, _dir) = seated_state();
    let (me, lead, worker) = (foreman(&state), agent(&state, "host", false), agent(&state, "host", false));
    let (status, body) = call(
        &state,
        Some(&me),
        json!({ "seats": [
            { "agent": lead.slug, "seat": { "role": "leader", "qualifier": "platform", "area": "relay, CI" } },
            // The agent by id, its lead by slug, a lead set in this same call.
            { "agent": worker.id, "seat": { "role": "worker", "lead": lead.slug, "area": "docs" } },
        ] }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let l = seat_of(&state, &lead).expect("the lead's seat");
    assert_eq!((l.role.as_str(), l.qualifier.as_deref(), l.area.as_deref(), l.lead.clone()), ("leader", Some("platform"), Some("relay, CI"), None));
    let w = seat_of(&state, &worker).expect("the worker's seat");
    assert_eq!((w.role.as_str(), w.lead.as_deref()), ("worker", Some(lead.id.as_str())), "a lead named by slug is stored by uid");
    assert_eq!(body["changed"].as_array().unwrap().len(), 2, "{body}");
    assert_eq!(body["changed"][1]["seat"]["role"], "worker");
    // It shows in the directory My Agents, the pane header and the Swarm read.
    let listed = state.mstore.agent_def_list().unwrap();
    assert_eq!(listed.iter().find(|d| d.id == lead.id).unwrap().seat, Some(l));
    assert_eq!(seat_of(&state, &me).map(|s| s.role).as_deref(), Some("foreman"), "the caller's own seat is not touched");
}

#[tokio::test]
async fn an_agent_clears_a_seat_with_null() {
    let (state, _dir) = seated_state();
    let (me, other) = (leader(&state, "host"), agent(&state, "host", false));
    call(&state, Some(&me), json!({ "seats": [{ "agent": other.slug, "seat": { "role": "specialist" } }] })).await;
    assert!(seat_of(&state, &other).is_some());
    let (status, body) = call(&state, Some(&me), json!({ "seats": [{ "agent": other.slug, "seat": null }] })).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(seat_of(&state, &other).is_none());
    assert!(body["changed"][0]["seat"].is_null(), "{body}");
}

/// The change is the calling agent's, never the operator's: the audit log
/// names the caller and each agent whose seat changed.
#[tokio::test]
async fn the_audit_log_names_the_calling_agent_and_never_the_operator() {
    let (state, _dir) = seated_state();
    let (me, a, b) = (foreman(&state), agent(&state, "host", false), agent(&state, "host", false));
    let (status, body) = call(
        &state,
        Some(&me),
        json!({ "seats": [{ "agent": a.slug, "seat": { "role": "leader" } }, { "agent": b.slug, "seat": { "role": "worker", "lead": a.slug } }] }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let entries = audited(&me);
    assert_eq!(entries.len(), 2, "one entry per agent changed: {entries:?}");
    // The log's order is not part of the contract: match each entry to its agent.
    for target in [&a, &b] {
        let entry = entries.iter().find(|e| e.target_agent == target.slug).expect("an entry per agent changed");
        assert!(entry.success);
        let reason = entry.reason.as_deref().unwrap();
        assert!(reason.contains(&me.id) && reason.contains(&target.id), "names the caller and the agent: {reason}");
        assert!(!reason.to_lowercase().contains("operator") || reason.contains("reports to the operator"), "{reason}");
    }
    let ids: Vec<&str> = body["audit_ids"].as_array().unwrap().iter().filter_map(|v| v.as_str()).collect();
    assert!(entries.iter().all(|e| ids.contains(&e.request_id.as_str())), "{ids:?}");

    // A refused attempt is recorded as one, under the same name.
    let (status, _) = call(&state, Some(&me), json!({ "seats": [{ "agent": "no-such-agent", "seat": { "role": "worker" } }] })).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert!(audited(&me).iter().any(|e| !e.success && e.reason.as_deref().is_some_and(|r| r.contains("refused"))));
}

#[tokio::test]
async fn a_request_without_an_agent_token_is_refused_and_never_the_operator() {
    let (state, _dir) = seated_state();
    let target = agent(&state, "host", false);
    let (status, body) = call(&state, None, json!({ "seats": [{ "agent": target.slug, "seat": { "role": "leader" } }] })).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "{body}");
    assert!(seat_of(&state, &target).is_none());
}

#[tokio::test]
async fn a_container_agent_sets_seats_as_a_host_agent_does() {
    let (state, _dir) = seated_state();
    let (me, target) = (leader(&state, "container"), agent(&state, "container", false));
    let (status, body) = call(&state, Some(&me), json!({ "seats": [{ "agent": target.slug, "seat": { "role": "worker" } }] })).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(seat_of(&state, &target).map(|s| s.role.clone()).as_deref(), Some("worker"));
    // The same rules: a lead that is not an agent here is refused, and nothing is written.
    let (status, _) = call(&state, Some(&me), json!({ "seats": [{ "agent": target.slug, "seat": { "role": "worker", "lead": "ghost-lead" } }] })).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn an_unknown_agent_or_lead_or_a_template_is_refused_and_nothing_is_written() {
    let (state, _dir) = seated_state();
    let (me, a) = (leader(&state, "host"), agent(&state, "host", false));
    let template = agent(&state, "host", true);

    // The valid first entry is not written when a later one is refused.
    let (status, body) = call(
        &state,
        Some(&me),
        json!({ "seats": [{ "agent": a.slug, "seat": { "role": "leader" } }, { "agent": "nobody-here", "seat": { "role": "worker" } }] }),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    let message = body["error"].as_str().unwrap();
    assert!(message.contains("nobody-here") && message.contains("on this machine"), "a clear error: {message}");
    assert!(seat_of(&state, &a).is_none(), "all or none");

    let (status, body) = call(&state, Some(&me), json!({ "seats": [{ "agent": a.slug, "seat": { "role": "worker", "lead": "ghost-lead" } }] })).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    assert!(body["error"].as_str().unwrap().contains("ghost-lead"), "{body}");

    let (status, body) = call(&state, Some(&me), json!({ "seats": [{ "agent": template.slug, "seat": { "role": "leader" } }] })).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert!(body["error"].as_str().unwrap().contains("template"), "{body}");
    assert!(seat_of(&state, &template).is_none() && seat_of(&state, &a).is_none());
}

/// A seat's lead may be an agent on another machine on the LAN: named `Name@host` (any case), kept as the
/// LAN lists it and shown that way; one the LAN does not list is refused, with what is known.
#[tokio::test]
async fn a_lead_on_another_machine_is_accepted_when_the_lan_lists_it_and_shown_as_name_at_host() {
    let (state, _dir) = seated_state();
    let (me, a) = (leader(&state, "host"), agent(&state, "host", false));
    let known = vec!["AgentY@narko".to_string(), "AgentX@narko".to_string()];
    let body = json!({ "seats": [{ "agent": a.slug, "seat": { "role": "worker", "lead": "agenty@NARKO" } }] });
    let (changes, remote) = changes_of_with(&state, serde_json::from_value(body).unwrap(), &known).unwrap();
    assert_eq!(remote, vec!["AgentY@narko".to_string()], "kept as the LAN lists it");
    let actor = Actor { uid: me.id.clone(), slug: me.slug.clone(), name: me.name.clone(), install: String::new() };
    apply(&state, &actor, changes, &remote).unwrap();
    assert_eq!(seat_of(&state, &a).unwrap().lead.as_deref(), Some("AgentY@narko"));
    let shown = crate::backend::agent_seat::summary_by_id(&state.mstore, &a.id).unwrap().lead.unwrap();
    assert_eq!((shown.id.as_str(), shown.name.as_deref()), ("AgentY@narko", Some("AgentY@narko")));

    let ghost = json!({ "seats": [{ "agent": a.slug, "seat": { "role": "worker", "lead": "ghost@nowhere" } }] });
    let refused = changes_of_with(&state, serde_json::from_value(ghost).unwrap(), &known).err().expect("refused");
    assert_eq!(refused.status, StatusCode::NOT_FOUND);
    assert!(refused.message.contains("ghost@nowhere") && refused.message.contains("AgentY@narko, AgentX@narko"), "{}", refused.message);
    // Not listed on the LAN, through the handler: never accepted on a guess.
    let (status, body) = call(&state, Some(&me), json!({ "seats": [{ "agent": a.slug, "seat": { "role": "worker", "lead": "AgentY@narko" } }] })).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    assert!(body["error"].as_str().unwrap().contains("Known now: none right now"), "{body}");
}

/// A sibling channel on this machine is on the LAN list too, but its agents are this machine's own: they
/// are named by their local id, not offered as `Name@host`.
#[test]
fn an_agent_on_this_host_is_not_a_remote_lead() {
    let peers = vec![
        ("narko".to_string(), vec!["AgentY".to_string(), "AgentX".to_string()]),
        ("Area54".to_string(), vec!["Manoz".to_string()]),
        ("starpower".to_string(), vec!["Manoz".to_string()]),
    ];
    assert_eq!(remote_agents_on(peers, "area54"), vec!["AgentY@narko", "AgentX@narko", "Manoz@starpower"]);
}

/// The answer for a batch doesn't depend on the order of its changes: it is
/// judged against the leads as they will stand once every change is written.
#[tokio::test]
async fn a_batch_that_reverses_a_reporting_line_is_judged_as_a_whole_in_any_order() {
    let (state, _dir) = seated_state();
    let (me, a, b) = (leader(&state, "host"), agent(&state, "host", false), agent(&state, "host", false));
    // b reports to a.
    let (status, body) = call(&state, Some(&me), json!({ "seats": [{ "agent": b.slug, "seat": { "role": "worker", "lead": a.slug } }] })).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    // a now reports to b, and b's seat is cleared: acyclic whichever change comes first.
    let a_to_b = json!({ "agent": a.slug, "seat": { "role": "worker", "lead": b.slug } });
    let clear_b = json!({ "agent": b.slug, "seat": null });
    let (status, body) = call(&state, Some(&me), json!({ "seats": [a_to_b.clone(), clear_b.clone()] })).await;
    assert_eq!(status, StatusCode::OK, "a then b: {body}");
    assert!(seat_of(&state, &b).is_none());
    assert_eq!(seat_of(&state, &a).unwrap().lead.as_deref(), Some(b.id.as_str()));
    // Back to where it was, then the other order.
    call(&state, Some(&me), json!({ "seats": [{ "agent": a.slug, "seat": null }, { "agent": b.slug, "seat": { "role": "worker", "lead": a.slug } }] })).await;
    let (status, body) = call(&state, Some(&me), json!({ "seats": [clear_b, a_to_b] })).await;
    assert_eq!(status, StatusCode::OK, "b then a: {body}");
}

#[tokio::test]
async fn a_cycle_of_leads_is_refused_including_one_made_by_two_changes_in_a_call() {
    let (state, _dir) = seated_state();
    let (me, a, b, c) = (leader(&state, "host"), agent(&state, "host", false), agent(&state, "host", false), agent(&state, "host", false));
    // Within one call: a reports to b, b reports to a.
    let (status, body) = call(
        &state,
        Some(&me),
        json!({ "seats": [{ "agent": a.slug, "seat": { "role": "worker", "lead": b.slug } }, { "agent": b.slug, "seat": { "role": "worker", "lead": a.slug } }] }),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert!(body["error"].as_str().unwrap().contains("cycle"), "{body}");
    assert!(seat_of(&state, &a).is_none() && seat_of(&state, &b).is_none(), "nothing written");

    // Against a seat already stored: c reports to b reports to a; a under c would close the loop.
    let (status, _) = call(
        &state,
        Some(&me),
        json!({ "seats": [{ "agent": b.slug, "seat": { "role": "worker", "lead": a.slug } }, { "agent": c.slug, "seat": { "role": "worker", "lead": b.slug } }] }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, body) = call(&state, Some(&me), json!({ "seats": [{ "agent": a.slug, "seat": { "role": "worker", "lead": c.slug } }] })).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert!(body["error"].as_str().unwrap().contains("cycle"), "{body}");
    assert!(seat_of(&state, &a).is_none());

    // Its own lead.
    let (status, body) = call(&state, Some(&me), json!({ "seats": [{ "agent": a.slug, "seat": { "role": "worker", "lead": a.slug } }] })).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
}

#[tokio::test]
async fn a_bad_seat_the_same_size_and_shape_limits_as_the_windows_are_refused() {
    let (state, _dir) = seated_state();
    let (me, a) = (leader(&state, "host"), agent(&state, "host", false));
    for (seats, why) in [
        (json!([]), "empty"),
        (json!([{ "agent": a.slug, "seat": { "role": "boss" } }]), "unknown role"),
        (json!([{ "agent": a.slug, "seat": { "role": "worker", "area": "x".repeat(121) } }]), "area"),
        (json!([{ "agent": a.slug, "seat": { "role": "worker" } }, { "agent": a.id, "seat": null }]), "twice"),
    ] {
        let (status, body) = call(&state, Some(&me), json!({ "seats": seats })).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{why}: {body}");
        assert!(body["error"].as_str().unwrap().contains(why), "{why}: {body}");
    }
    let many: Vec<Value> = (0..=MAX_SEATS_PER_CALL).map(|_| json!({ "agent": a.slug, "seat": null })).collect();
    let (status, body) = call(&state, Some(&me), json!({ "seats": many })).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert!(seat_of(&state, &a).is_none());
}

#[test]
fn the_audit_summary_of_a_seat_change_says_when_an_agent_changed_its_own() {
    use crate::registry::AgentSeat;
    let planned = |seat| PlannedSeat { agent_id: "uid-1".into(), name: "Tansy".into(), slug: "tansy".into(), seat, steward: None, also_leads_before: Vec::new() };
    let seat = Some(AgentSeat { role: "worker".into(), qualifier: Some("docs".into()), ..Default::default() });
    assert_eq!(summary_of(&planned(seat.clone()), "uid-2"), "set the seat of Tansy (uid-1) to worker / docs, reports to the operator");
    assert_eq!(summary_of(&planned(seat), "uid-1"), "set its own seat to worker / docs, reports to the operator");
    assert_eq!(summary_of(&planned(None), "uid-2"), "cleared the seat of Tansy (uid-1)");
    assert_eq!(summary_of(&planned(None), "uid-1"), "cleared its own seat");
    assert_eq!(summary_of(&planned(None), ""), "cleared the seat of Tansy (uid-1)", "no actor id is never itself");
}


// --- Who may change a seat (#50773) -----------------------------------------------------------------------------------

#[tokio::test]
async fn a_peer_cannot_change_a_peers_seat_and_the_refusal_is_audited() {
    let (state, _dir) = seated_state();
    let (peer, target, lead) = (agent(&state, "host", false), agent(&state, "host", false), leader(&state, "host"));
    call(&state, Some(&lead), json!({ "seats": [{ "agent": target.slug, "seat": { "role": "worker", "lead": lead.slug } }] })).await;
    let before = seat_of(&state, &target);
    let (status, body) = call(&state, Some(&peer), json!({ "seats": [{ "agent": target.slug, "seat": { "role": "worker", "lead": peer.slug } }] })).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    let why = body["error"].as_str().unwrap();
    assert!(why.contains("its lead") && why.contains("ask"), "the refusal says whom to ask: {why}");
    assert_eq!(seat_of(&state, &target), before, "nothing is written");
    let (status, _) = call(&state, Some(&peer), json!({ "seats": [{ "agent": target.slug, "seat": null }] })).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert!(audited(&peer).iter().any(|e| !e.success && e.reason.as_deref().is_some_and(|r| r.contains("refused"))), "the refusal is in the Audit trail");
}

#[tokio::test]
async fn the_agents_lead_a_leader_and_the_super_agent_may_change_its_seat() {
    let (state, _dir) = seated_state();
    let (lead, other_leader, sup, target) = (agent(&state, "host", false), leader(&state, "host"), agent(&state, "host", false), agent(&state, "host", false));
    set_role(&state, &sup, "super");
    // The lead is a plain worker: being the agent's lead is enough.
    let seat = crate::registry::AgentSeat { role: "worker".into(), lead: Some(lead.id.clone()), ..Default::default() };
    state.mstore.agent_seat_set(&target.id, Some(&seat)).unwrap();
    for (caller, area) in [(&lead, "by its lead"), (&other_leader, "by a leader"), (&sup, "by the super agent")] {
        let (status, body) = call(&state, Some(caller), json!({ "seats": [{ "agent": target.slug, "seat": { "role": "worker", "lead": lead.slug, "area": area } }] })).await;
        assert_eq!(status, StatusCode::OK, "{area}: {body}");
        assert_eq!(seat_of(&state, &target).unwrap().area.as_deref(), Some(area));
    }
}

#[tokio::test]
async fn a_foreman_changes_any_seat_as_a_leader_does_and_no_agent_makes_itself_one() {
    let (state, _dir) = seated_state();
    let (foreman, target) = (agent(&state, "host", false), agent(&state, "host", false));
    let (status, body) = call(&state, Some(&target), json!({ "seats": [{ "agent": target.slug, "seat": { "role": "foreman" } }] })).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    set_role(&state, &foreman, "foreman");
    let (status, body) = call(&state, Some(&foreman), json!({ "seats": [{ "agent": target.slug, "seat": { "role": "leader" } }] })).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(seat_of(&state, &target).unwrap().role, "leader");
}

#[tokio::test]
async fn an_agent_sets_its_own_seat_and_names_its_lead_but_does_not_make_itself_a_leader() {
    let (state, _dir) = seated_state();
    let (worker, lead) = (agent(&state, "host", false), leader(&state, "host"));
    let (status, body) = call(&state, Some(&worker), json!({ "seats": [{ "agent": worker.slug, "seat": { "role": "worker", "lead": lead.slug, "area": "docs" } }] })).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(seat_of(&state, &worker).unwrap().lead.as_deref(), Some(lead.id.as_str()));
    let (status, body) = call(&state, Some(&worker), json!({ "seats": [{ "agent": worker.slug, "seat": { "role": "leader" } }] })).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert_eq!(seat_of(&state, &worker).unwrap().role, "worker");
    // A leader keeps its own role when it edits its own seat.
    let (status, body) = call(&state, Some(&lead), json!({ "seats": [{ "agent": lead.slug, "seat": { "role": "leader", "area": "platform" } }] })).await;
    assert_eq!(status, StatusCode::OK, "{body}");
}

#[tokio::test]
async fn the_super_seat_moves_only_from_its_holder_and_a_vacant_one_is_set_only_by_a_leader() {
    let (state, _dir) = seated_state();
    let (a, b, ldr, plain) = (agent(&state, "host", false), agent(&state, "host", false), leader(&state, "host"), agent(&state, "host", false));
    // Nobody holds it: a worker can neither take it for itself nor name another agent for it.
    for caller in [&a, &plain] {
        let (status, body) = call(&state, Some(caller), json!({ "seats": [{ "agent": caller.slug, "seat": { "role": "super" } }] })).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
        assert!(body["error"].as_str().unwrap().contains("vacant"), "{body}");
    }
    let (status, body) = call(&state, Some(&plain), json!({ "seats": [{ "agent": a.slug, "seat": { "role": "super" } }] })).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert!(seat_of(&state, &a).is_none() && seat_of(&state, &plain).is_none());
    // A leader sets it.
    let (status, body) = call(&state, Some(&ldr), json!({ "seats": [{ "agent": a.slug, "seat": { "role": "super" } }] })).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    // Held by a: a non-holder, a leader included, can neither take it nor name another agent for it, nor move the holder off it.
    for (caller, agent_to_set, role) in [(&b, &b, "super"), (&ldr, &b, "super"), (&ldr, &a, "worker"), (&ldr, &a, "super"), (&b, &a, "worker")] {
        let (status, body) = call(&state, Some(caller), json!({ "seats": [{ "agent": agent_to_set.slug, "seat": { "role": role } }] })).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{role} for {}: {body}", agent_to_set.slug);
        assert!(body["error"].as_str().unwrap().contains("super"), "{body}");
    }
    assert_eq!(seat_of(&state, &a).unwrap().role, "super");
    assert!(seat_of(&state, &b).is_none());
    // The holder names its successor, and the old holder goes back to a worker.
    let (status, body) = call(&state, Some(&a), json!({ "seats": [{ "agent": b.slug, "seat": { "role": "super" } }] })).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(seat_of(&state, &b).unwrap().role, "super");
    assert_eq!(seat_of(&state, &a).unwrap().role, "worker");
    // The holder may give the seat up itself.
    let (status, body) = call(&state, Some(&b), json!({ "seats": [{ "agent": b.slug, "seat": { "role": "worker" } }] })).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    // Vacant again: a leader may take it for itself, a worker may not.
    let (status, _) = call(&state, Some(&b), json!({ "seats": [{ "agent": b.slug, "seat": { "role": "super" } }] })).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, body) = call(&state, Some(&ldr), json!({ "seats": [{ "agent": ldr.slug, "seat": { "role": "super" } }] })).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    // A holder that was a leader gives the seat up and goes back to leader.
    let (status, body) = call(&state, Some(&ldr), json!({ "seats": [{ "agent": ldr.slug, "seat": { "role": "leader" } }] })).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(seat_of(&state, &ldr).unwrap().role, "leader");
}

#[tokio::test]
async fn an_agent_on_another_machine_changes_a_seat_only_as_its_lead_or_with_a_leader_or_super_role_there() {
    use crate::backend::agent_seat::{may_change_seat, SeatCaller};
    let (state, _dir) = seated_state();
    let (target, led) = (agent(&state, "host", false), agent(&state, "host", false));
    let seat = crate::registry::AgentSeat { role: "worker".into(), lead: Some("AgentY@narko".into()), ..Default::default() };
    state.mstore.agent_seat_set(&led.id, Some(&seat)).unwrap();
    let defs = state.mstore.agent_def_list().unwrap();
    let remote = |who, role| SeatCaller::Remote { who, role };
    assert!(may_change_seat(&state.mstore, &defs, remote("agenty@narko", None), &led.id, Some("worker")).is_ok(), "its lead, named Name@host in any case");
    assert!(may_change_seat(&state.mstore, &defs, remote("someone@narko", Some("leader")), &target.id, Some("worker")).is_ok(), "a leader on its own machine");
    assert!(may_change_seat(&state.mstore, &defs, remote("someone@narko", Some("worker")), &target.id, Some("worker")).is_err());
    assert!(may_change_seat(&state.mstore, &defs, remote("someone@narko", None), &target.id, Some("worker")).is_err(), "a role this machine can't confirm is no role");
}

#[tokio::test]
async fn further_leads_are_set_kept_replaced_and_cleared_with_the_seat() {
    let (state, _dir) = seated_state();
    let me = leader(&state, "host");
    let (worker, lead, one, two) = (agent(&state, "host", false), agent(&state, "host", false), agent(&state, "host", false), agent(&state, "host", false));
    let set = |seat: Value| json!({ "seats": [{ "agent": worker.slug, "seat": seat }] });
    let also = |state: &AppState| seat_of(state, &worker).map(|s| s.also_leads).unwrap_or_default();

    // Named by slug or id, stored by id, in the order given.
    let (status, body) = call(&state, Some(&me), set(json!({ "role": "worker", "lead": lead.slug, "also_leads": [one.slug, two.id] }))).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(also(&state), [one.id.clone(), two.id.clone()]);
    assert_eq!(seat_of(&state, &worker).and_then(|s| s.lead), Some(lead.id.clone()));
    let note = audited(&me).into_iter().find_map(|e| e.reason.filter(|r| r.contains("also reports to"))).expect("the audit line lists them");
    assert!(note.contains(&one.id) && note.contains("was none"), "{note}");

    // Absent leaves the list as it is: a change of the area, then one that leaves the primary lead.
    call(&state, Some(&me), set(json!({ "role": "worker", "lead": lead.slug, "area": "docs" }))).await;
    assert_eq!(also(&state), [one.id.clone(), two.id.clone()]);
    call(&state, Some(&me), set(json!({ "role": "worker" }))).await;
    assert_eq!(seat_of(&state, &worker).and_then(|s| s.lead), None, "no lead: it reports to the operator");
    assert_eq!(also(&state), [one.id.clone(), two.id.clone()], "the further leads stay");

    // A kept lead that becomes the primary lead leaves the list.
    call(&state, Some(&me), set(json!({ "role": "worker", "lead": one.slug }))).await;
    assert_eq!((seat_of(&state, &worker).and_then(|s| s.lead), also(&state)), (Some(one.id.clone()), vec![two.id.clone()]));

    // A list replaces it, `[]` clears it.
    call(&state, Some(&me), set(json!({ "role": "worker", "lead": lead.slug, "also_leads": [one.slug] }))).await;
    assert_eq!(also(&state), [one.id.clone()]);
    call(&state, Some(&me), set(json!({ "role": "worker", "lead": lead.slug, "also_leads": [] }))).await;
    assert!(also(&state).is_empty());

    // Clearing the seat clears the list with it.
    call(&state, Some(&me), set(json!({ "role": "worker", "also_leads": [one.slug] }))).await;
    let (status, _) = call(&state, Some(&me), set(Value::Null)).await;
    assert_eq!(status, StatusCode::OK);
    assert!(seat_of(&state, &worker).is_none());
    assert!(
        audited(&me).iter().any(|e| e.reason.as_deref().is_some_and(|r| r.contains("cleared the seat") && r.contains("also reports to: none (was"))),
        "clearing the seat records the list it had"
    );
    call(&state, Some(&me), set(json!({ "role": "worker" }))).await;
    assert!(also(&state).is_empty(), "a new seat starts with none");
}

#[tokio::test]
async fn a_list_of_further_leads_that_is_wrong_is_refused_whole() {
    let (state, _dir) = seated_state();
    let me = leader(&state, "host");
    let (worker, lead) = (agent(&state, "host", false), agent(&state, "host", false));
    let five: Vec<String> = (0..5).map(|_| agent(&state, "host", false).slug).collect();
    let try_set = |also: Value, primary: Option<&str>| {
        let mut seat = json!({ "role": "worker", "also_leads": also });
        if let Some(p) = primary {
            seat["lead"] = json!(p);
        }
        json!({ "seats": [{ "agent": worker.slug, "seat": seat }] })
    };
    for (what, also, primary, status, want) in [
        ("five", json!(five), None, StatusCode::BAD_REQUEST, "at most 4"),
        ("a duplicate", json!([lead.slug, lead.id]), None, StatusCode::BAD_REQUEST, "twice"),
        ("itself", json!([worker.slug]), None, StatusCode::BAD_REQUEST, "itself"),
        ("the primary", json!([lead.slug]), Some(lead.slug.as_str()), StatusCode::BAD_REQUEST, "already the primary lead"),
        ("a template", json!([agent(&state, "host", true).slug]), None, StatusCode::BAD_REQUEST, "not an agent on this machine"),
        ("nobody", json!(["no-such-agent"]), None, StatusCode::NOT_FOUND, "also lead"),
        ("another machine's agent that is not on the LAN", json!(["Ghost@nowhere"]), None, StatusCode::NOT_FOUND, "no agent 'Ghost@nowhere' on the LAN"),
    ] {
        let (got, body) = call(&state, Some(&me), try_set(also, primary)).await;
        assert_eq!(got, status, "{what}: {body}");
        assert!(body["error"].as_str().unwrap_or_default().contains(want), "{what}: {body}");
        assert!(seat_of(&state, &worker).is_none(), "{what}: nothing is written");
    }
}

/// An also-lead assigns work; it does not change the agent's seat, so it cannot write the list either, and the refusal is recorded.
#[tokio::test]
async fn only_those_who_may_change_a_seat_write_its_further_leads() {
    let (state, _dir) = seated_state();
    let (boss, worker, also, stranger) = (leader(&state, "host"), agent(&state, "host", false), agent(&state, "host", false), agent(&state, "host", false));
    let seated = json!({ "seats": [{ "agent": worker.slug, "seat": { "role": "worker", "lead": boss.slug, "also_leads": [also.slug] } }] });
    assert_eq!(call(&state, Some(&boss), seated).await.0, StatusCode::OK);

    let rewrite = |who: &str| json!({ "seats": [{ "agent": worker.slug, "seat": { "role": "worker", "lead": boss.slug, "also_leads": [who] } }] });
    // The also-lead and a stranger are refused, and it is in the audit trail under their names.
    for caller in [&also, &stranger] {
        let (status, body) = call(&state, Some(caller), rewrite(&caller.slug)).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
        assert!(audited(caller).iter().any(|e| !e.success), "the refusal is recorded");
    }
    assert_eq!(seat_of(&state, &worker).map(|s| s.also_leads), Some(vec![also.id.clone()]), "unchanged");
    // The primary lead and the agent itself may.
    let (status, body) = call(&state, Some(&boss), rewrite(&stranger.slug)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, body) = call(&state, Some(&worker), rewrite(&also.slug)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(seat_of(&state, &worker).map(|s| s.also_leads), Some(vec![also.id.clone()]));
}

/// A further lead may be an agent on another machine too, checked against the LAN like the primary lead and kept as it lists it.
#[tokio::test]
async fn a_further_lead_on_another_machine_is_checked_against_the_lan_like_a_lead() {
    let (state, _dir) = seated_state();
    let (a, lead) = (agent(&state, "host", false), agent(&state, "host", false));
    let known = vec!["AgentY@narko".to_string()];
    let body = json!({ "seats": [{ "agent": a.slug, "seat": { "role": "worker", "lead": lead.slug, "also_leads": ["agenty@NARKO", lead.slug] } }] });
    // The second entry is the primary lead again: the seat check refuses it later; here each name only resolves.
    let (changes, remote) = changes_of_with(&state, serde_json::from_value(body).unwrap(), &known).unwrap();
    assert_eq!(remote, vec!["AgentY@narko".to_string()]);
    let also = changes[0].seat.as_ref().unwrap().also_leads.clone().unwrap();
    assert_eq!(also, vec!["AgentY@narko".to_string(), lead.id.clone()], "the LAN's spelling and a uid");

    let ghost = json!({ "seats": [{ "agent": a.slug, "seat": { "role": "worker", "also_leads": ["ghost@nowhere"] } }] });
    let refused = changes_of_with(&state, serde_json::from_value(ghost).unwrap(), &known).err().expect("refused");
    assert_eq!(refused.status, StatusCode::NOT_FOUND);
    assert!(refused.message.contains("ghost@nowhere") && refused.message.contains("AgentY@narko"), "{}", refused.message);
}

#[test]
fn a_remote_callers_role_is_read_only_from_the_lan_entry_of_its_own_install() {
    use crate::backend::rpc_types::SeatSummary;
    use std::collections::BTreeMap;
    let seats = |role: &str| BTreeMap::from([("rop".to_string(), SeatSummary { role: role.into(), qualifier: None, lead: None, also_leads: None, area: None, steward: None })]);
    let (leader_seats, worker_seats, none) = (seats("leader"), seats("worker"), BTreeMap::new());
    // Two installs on one host name list the same agent name: the caller's own install decides, the other one lends nothing.
    let both = [("narko", "inst-a", &worker_seats), ("NARKO", "inst-b", &leader_seats)];
    assert_eq!(role_among(both, "rop@narko", "inst-a").as_deref(), Some("worker"));
    assert_eq!(role_among(both, "rop@narko", "inst-b").as_deref(), Some("leader"));
    assert_eq!(role_among([("narko", "inst-a", &none), ("narko", "inst-b", &leader_seats)], "rop@narko", "inst-a"), None, "the leader on the other install is not its role");
    // No verified install id, an unknown one, or two entries for one install: no role.
    assert_eq!(role_among(both, "rop@narko", ""), None);
    assert_eq!(role_among(both, "rop@narko", "inst-z"), None);
    assert_eq!(role_among([("narko", "inst-a", &leader_seats), ("narko", "inst-a", &leader_seats)], "rop@narko", "inst-a"), None);
    assert_eq!(role_among(both, "rop@elsewhere", "inst-b"), None, "another host name");
}

/// One rule decides every power: the primary lead has them, a further lead has the work and nothing else, a stranger nothing.
#[tokio::test]
async fn a_further_lead_has_no_power_of_a_lead_over_the_seat_the_agent_or_its_mutes() {
    use crate::backend::agent_seat::{lead_relation, may_change_seat, LeadRelation, SeatCaller};
    let (state, _dir) = seated_state();
    let (boss, also, worker, stranger) = (agent(&state, "host", false), agent(&state, "host", false), agent(&state, "host", false), agent(&state, "host", false));
    let seat = crate::registry::AgentSeat { role: "worker".into(), lead: Some(boss.id.clone()), also_leads: vec![also.id.clone()], ..Default::default() };
    state.mstore.agent_seat_set(&worker.id, Some(&seat)).unwrap();
    let defs = state.mstore.agent_def_list().unwrap();

    let relation = |who: &AgentDefinition| lead_relation(&state.mstore, &who.id, &worker.id);
    assert_eq!((relation(&boss), relation(&also), relation(&stranger)), (LeadRelation::Primary, LeadRelation::Also, LeadRelation::NotALead));
    // The seat: only the primary lead (a stranger and a further lead are refused, and told whom to ask).
    let may = |who: &AgentDefinition| may_change_seat(&state.mstore, &defs, SeatCaller::Agent(&who.id), &worker.id, Some("worker"));
    assert!(may(&boss).is_ok());
    assert!(may(&also).unwrap_err().contains("its lead"), "{:?}", may(&also));
    assert!(may(&stranger).is_err());
    // A mute (and the supervisor's reach, which it is the same check as): the primary lead only.
    assert!(crate::backend::quiet_watch::leads(&state.mstore, &boss.id, &worker.id));
    assert!(!crate::backend::quiet_watch::leads(&state.mstore, &also.id, &worker.id));
    // Clearing the agent's stale sign-in or limit: the primary lead, not a further lead.
    let may_clear = |who: &AgentDefinition| crate::server::account_episodes::clear_stale::may_clear(&state, &who.id, &worker.id);
    assert!(may_clear(&boss) && !may_clear(&also) && !may_clear(&stranger));
    // A lead on another machine, by name, as a further lead: it is a lead of the work there, and never of the seat here.
    let far = crate::registry::AgentSeat { role: "worker".into(), lead: Some(boss.id.clone()), also_leads: vec!["Tester@lab".into()], ..Default::default() };
    state.mstore.agent_seat_set(&worker.id, Some(&far)).unwrap();
    let remote = |who: &str| may_change_seat(&state.mstore, &defs, SeatCaller::Remote { who, role: None }, &worker.id, Some("worker"));
    assert!(remote("tester@lab").is_err(), "a further lead on another machine does not change the seat");
    // Clearing a stale state, asked by an agent on another machine (`remote:slug@machine`): its primary lead may, anyone else may not.
    let far_primary = crate::registry::AgentSeat { role: "worker".into(), lead: Some("Tester@lab".into()), also_leads: vec!["Helper@lab".into()], ..Default::default() };
    state.mstore.agent_seat_set(&worker.id, Some(&far_primary)).unwrap();
    let remote_may_clear = |uid: &str| crate::server::account_episodes::clear_stale::may_clear(&state, uid, &worker.id);
    assert!(remote_may_clear("remote:Tester@lab") && remote_may_clear("remote:tester@lab"), "the lead on another machine clears it");
    assert!(!remote_may_clear("remote:Helper@lab"), "a further lead on another machine does not");
    assert!(!remote_may_clear("remote:Stranger@lab") && !remote_may_clear("remote:Tester@elsewhere"), "nor does another agent or the same name on another machine");
}

/// The duty is given and taken by whoever may change the seat: a newcomer can't take it from the present steward alone.
#[tokio::test]
async fn the_steward_duty_is_taken_from_its_holder_only_by_who_may_change_the_holders_seat() {
    let (state, _dir) = seated_state();
    let (holder, newcomer, ldr) = (agent(&state, "host", false), agent(&state, "host", false), leader(&state, "host"));
    let give = |who: &AgentDefinition| json!({ "agent": who.slug, "seat": { "role": "worker", "steward": true } });
    let take = json!({ "agent": holder.slug, "seat": { "role": "worker", "steward": false } });
    // Nobody holds it: an agent may take it itself, as it sets its own seat.
    let (status, body) = call(&state, Some(&holder), json!({ "seats": [give(&holder)] })).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(state.mstore.agent_steward_get(&holder.id));

    let (status, body) = call(&state, Some(&newcomer), json!({ "seats": [give(&newcomer)] })).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert!(body["error"].as_str().unwrap().contains("already this computer's steward"), "{body}");
    let (status, body) = call(&state, Some(&newcomer), json!({ "seats": [take.clone(), give(&newcomer)] })).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert!(state.mstore.agent_steward_get(&holder.id) && !state.mstore.agent_steward_get(&newcomer.id), "nothing written");

    let (status, body) = call(&state, Some(&ldr), json!({ "seats": [take, give(&newcomer)] })).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(!state.mstore.agent_steward_get(&holder.id) && state.mstore.agent_steward_get(&newcomer.id));
}

#[tokio::test]
async fn only_the_foreman_or_the_super_agent_makes_a_leader() {
    let (state, _dir) = seated_state();
    let (lead, report, sup, other) = (agent(&state, "host", false), agent(&state, "host", false), agent(&state, "host", false), agent(&state, "host", false));
    let seat = crate::registry::AgentSeat { role: "worker".into(), lead: Some(lead.id.clone()), ..Default::default() };
    state.mstore.agent_seat_set(&report.id, Some(&seat)).unwrap();
    let one = |who: &AgentDefinition, seat: Value| json!({ "seats": [{ "agent": who.slug, "seat": seat }] });

    // Not for an agent it leads.
    for role in ["leader", "foreman"] {
        let (status, body) = call(&state, Some(&lead), one(&report, json!({ "role": role, "lead": lead.slug }))).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
        assert!(body["error"].as_str().unwrap().contains("the foreman makes"), "{body}");
    }
    assert_eq!(seat_of(&state, &report).unwrap().role, "worker");
    // A lead's ordinary change still works.
    let (status, body) = call(&state, Some(&lead), one(&report, json!({ "role": "specialist", "lead": lead.slug, "area": "docs" }))).await;
    assert_eq!(status, StatusCode::OK, "{body}");

    // Nor for its lead, by an agent that already is a leader.
    set_role(&state, &report, "leader");
    let (status, body) = call(&state, Some(&report), one(&lead, json!({ "role": "leader" }))).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert!(seat_of(&state, &lead).is_none());
    // A role already held is kept through an edit.
    let (status, body) = call(&state, Some(&report), one(&report, json!({ "role": "leader", "area": "platform" }))).await;
    assert_eq!(status, StatusCode::OK, "{body}");

    let boss = foreman(&state);
    let (status, body) = call(&state, Some(&boss), one(&lead, json!({ "role": "leader" }))).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    set_role(&state, &sup, "super");
    let (status, body) = call(&state, Some(&sup), one(&other, json!({ "role": "leader" }))).await;
    assert_eq!(status, StatusCode::OK, "{body}");
}

#[tokio::test]
async fn an_agent_on_another_machine_makes_no_leader_here() {
    use crate::backend::agent_seat::{may_change_seat, SeatCaller};
    let (state, _dir) = seated_state();
    let (led, target) = (agent(&state, "host", false), agent(&state, "host", false));
    let seat = crate::registry::AgentSeat { role: "worker".into(), lead: Some("AgentY@narko".into()), ..Default::default() };
    state.mstore.agent_seat_set(&led.id, Some(&seat)).unwrap();
    let defs = state.mstore.agent_def_list().unwrap();
    let may = |who: &str, role: Option<&str>, id: &str, new: &str| may_change_seat(&state.mstore, &defs, SeatCaller::Remote { who, role }, id, Some(new));

    // Not for an agent it leads here, whatever its role there; its ordinary changes still work.
    assert!(may("agenty@narko", None, &led.id, "leader").is_err());
    assert!(may("agenty@narko", Some("foreman"), &led.id, "foreman").is_err());
    assert!(may("agenty@narko", None, &led.id, "worker").is_ok());
    // Nor for any other agent here, as a leader or the foreman on its own machine.
    for role in ["leader", "foreman"] {
        assert!(may("someone@narko", Some(role), &target.id, "leader").is_err());
        assert!(may("someone@narko", Some(role), &target.id, "worker").is_ok());
    }
}
