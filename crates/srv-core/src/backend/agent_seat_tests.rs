// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use std::collections::HashMap;
use std::sync::Arc;

use super::*;
use crate::backend::storage::store::AgentContent;
use crate::registry::DefinitionStore;

fn input(role: &str) -> SeatInput {
    SeatInput { role: role.to_string(), ..Default::default() }
}

/// `leads` is each agent's current lead; every key and value is an agent.
fn check(agent: &str, seat: &SeatInput, leads: &[(&str, &str)]) -> Result<AgentSeat, String> {
    let leads: HashMap<String, String> = leads.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect();
    let known = |id: &str| ["a", "b", "c", "d"].contains(&id);
    validate(agent, seat, 42, known, |id| leads.get(id).cloned())
}

#[test]
fn a_valid_seat_is_normalized_and_stamped() {
    let seat = SeatInput {
        role: " leader ".into(),
        qualifier: Some("  product ".into()),
        lead: Some("  ".into()),
        also_leads: None,
        area: Some(" agent pane,\n identity ".into()),
        lane: Some(String::new()),
        steward: None,
    };
    let got = check("a", &seat, &[]).unwrap();
    assert_eq!(
        got,
        AgentSeat {
            role: "leader".into(),
            qualifier: Some("product".into()),
            lead: None,
            also_leads: Vec::new(),
            area: Some("agent pane, identity".into()),
            lane: None,
            prior_role: None,
            set_at_ms: 42,
        }
    );
}

#[test]
fn every_role_is_accepted_and_an_unknown_one_refused() {
    for role in ROLES {
        assert!(check("a", &input(role), &[]).is_ok(), "{role}");
    }
    let err = check("a", &input("boss"), &[]).unwrap_err();
    assert!(err.contains("unknown role 'boss'"), "{err}");
}

#[test]
fn a_lead_must_be_another_agent_on_this_machine() {
    let mut seat = input("worker");
    seat.lead = Some("a".into());
    assert!(check("a", &seat, &[]).unwrap_err().contains("its own lead"));
    seat.lead = Some("ghost".into());
    assert!(check("a", &seat, &[]).unwrap_err().contains("not an agent on this machine"));
    seat.lead = Some("b".into());
    assert_eq!(check("a", &seat, &[]).unwrap().lead.as_deref(), Some("b"));
}

#[test]
fn a_lead_that_reports_to_the_agent_is_a_cycle() {
    let mut seat = input("worker");
    seat.lead = Some("c".into());
    // c reports to b, b to a: a can't report to c.
    let err = check("a", &seat, &[("c", "b"), ("b", "a")]).unwrap_err();
    assert!(err.contains("cycle"), "{err}");
    // A chain that reaches the operator is fine.
    assert!(check("a", &seat, &[("c", "b")]).is_ok());
    // A cycle above, not through this agent, isn't this seat's to refuse.
    assert!(check("a", &seat, &[("c", "d"), ("d", "c")]).is_ok());
}

#[test]
fn qualifier_area_and_lane_have_limits() {
    let mut seat = input("specialist");
    seat.qualifier = Some("q".repeat(MAX_QUALIFIER_CHARS));
    seat.area = Some("é".repeat(MAX_AREA_CHARS));
    seat.lane = Some("l".repeat(MAX_LANE_CHARS));
    assert!(check("a", &seat, &[]).is_ok(), "the limits themselves are allowed (in characters)");
    for (field, s) in [
        ("qualifier", SeatInput { qualifier: Some("q".repeat(MAX_QUALIFIER_CHARS + 1)), ..input("analyst") }),
        ("area", SeatInput { area: Some("a".repeat(MAX_AREA_CHARS + 1)), ..input("analyst") }),
        ("lane", SeatInput { lane: Some("l".repeat(MAX_LANE_CHARS + 1)), ..input("analyst") }),
    ] {
        let err = check("a", &s, &[]).unwrap_err();
        assert!(err.contains(field), "{err}");
    }
    // Surrounding blanks don't count toward a limit.
    let padded = SeatInput { qualifier: Some(format!("  {}  ", "q".repeat(MAX_QUALIFIER_CHARS))), ..input("analyst") };
    assert!(check("a", &padded, &[]).is_ok());
}

fn store_with_registry() -> (Store, tempfile::TempDir) {
    let store = Store::open_in_memory().unwrap();
    let tmp = tempfile::tempdir().unwrap();
    store.set_def_registry(Arc::new(DefinitionStore::open(tmp.path().join("definitions")).unwrap()));
    (store, tmp)
}

fn agent(store: &Store, id: &str, name: &str) -> AgentDefinition {
    let mut def = crate::backend::storage::agents::test_agent_def(id, name, "claude", "host", 1, "");
    store.agent_def_insert(&mut def).unwrap();
    def
}

fn make_worker_of(store: &Store, worker: &str, leader: &str) {
    store
        .agent_content_set(&AgentContent {
            agent_id: worker.into(),
            content_type: crate::backend::agent_seat::WORKER_OF_CONTENT.into(),
            content: serde_json::json!({ "agent": "Leader", "id": leader }).to_string(),
            updated_at: 1,
        })
        .unwrap();
}

fn listed(store: &Store, id: &str) -> AgentDefinition {
    store.agent_def_list().unwrap().into_iter().find(|d| d.id == id).unwrap()
}

#[test]
fn a_spawned_worker_without_a_seat_reports_to_its_leader() {
    let (store, _tmp) = store_with_registry();
    agent(&store, "lead-1", "Leader");
    agent(&store, "work-1", "Worker");
    make_worker_of(&store, "work-1", "lead-1");

    let seat = effective_seat(&store, &listed(&store, "work-1")).unwrap();
    assert_eq!(seat.role, "worker");
    assert_eq!(seat.qualifier.as_deref(), Some(SPAWNED_QUALIFIER));
    assert_eq!(seat.lead.as_deref(), Some("lead-1"));
    assert_eq!(seat.set_at_ms, 0, "an effective seat is never stored");
    assert!(store.agent_seat_get("work-1").is_none(), "computed, not stored");
    assert_eq!(effective_seat_by_id(&store, "work-1"), Some(seat));
    // The leader itself has none.
    assert!(effective_seat(&store, &listed(&store, "lead-1")).is_none());
}

#[test]
fn a_stored_seat_wins_over_the_spawned_one() {
    let (store, _tmp) = store_with_registry();
    agent(&store, "lead-1", "Leader");
    agent(&store, "work-1", "Worker");
    make_worker_of(&store, "work-1", "lead-1");
    let stored = AgentSeat { role: "specialist".into(), area: Some("docs".into()), set_at_ms: 9, ..Default::default() };
    store.agent_seat_set("work-1", Some(&stored)).unwrap();

    assert_eq!(effective_seat(&store, &listed(&store, "work-1")), Some(stored.clone()));
    assert_eq!(effective_seat_by_id(&store, "work-1"), Some(stored));
}

#[test]
fn summary_in_names_the_lead() {
    let (store, _tmp) = store_with_registry();
    agent(&store, "lead-1", "Camper");
    agent(&store, "work-1", "Worker");
    let seat = AgentSeat { role: "worker".into(), lead: Some("lead-1".into()), area: Some("panes".into()), ..Default::default() };
    store.agent_seat_set("work-1", Some(&seat)).unwrap();
    let defs = store.agent_def_list().unwrap();
    let got = summary_in(&store, &defs, "work-1").unwrap();
    assert_eq!(
        got,
        SeatSummary {
            role: "worker".into(),
            qualifier: None,
            lead: Some(SeatLead { id: "lead-1".into(), name: Some("Camper".into()) }),
            also_leads: None,
            area: Some("panes".into()),
            steward: None,
        }
    );
    assert!(summary_in(&store, &defs, "lead-1").is_none());
    // A lead this machine doesn't know keeps its uid, with no name.
    let lone = summarize(&AgentSeat { role: "worker".into(), lead: Some("far".into()), ..Default::default() }, |_| None);
    assert_eq!(lone.lead, Some(SeatLead { id: "far".into(), name: None }));
}

/// A lead on another machine is shown as it was set ("AgentY@niche"), never as "not an agent here".
#[test]
fn a_lead_on_another_machine_is_named_as_set_and_a_uid_has_no_at_sign() {
    assert!(is_remote_lead("AgentY@niche") && !is_remote_lead("2f8c0c0e-uid") && !is_remote_lead("agenty"));
    let seat = AgentSeat { role: "worker".into(), lead: Some("AgentY@niche".into()), ..Default::default() };
    assert_eq!(summarize(&seat, |_| None).lead, Some(SeatLead { id: "AgentY@niche".into(), name: Some("AgentY@niche".into()) }));
    // A name this machine knows wins.
    assert_eq!(summarize(&seat, |_| Some("Renamed".into())).lead.unwrap().name.as_deref(), Some("Renamed"));
    // The checked remote lead is accepted by `validate`; a cycle through it cannot form (its own lead is on its machine).
    let input = SeatInput { lead: Some("AgentY@niche".into()), ..input("worker") };
    let ok = validate("me", &input, 1, |id| id == "AgentY@niche", |_| None).unwrap();
    assert_eq!(ok.lead.as_deref(), Some("AgentY@niche"));
    assert!(validate("me", &input, 1, |_| false, |_| None).unwrap_err().contains("is not an agent on this machine"));
}

#[test]
fn a_peer_summary_is_bounded_and_needs_a_known_role() {
    let ok = serde_json::json!({
        "role": "leader",
        "qualifier": "q".repeat(100),
        "lead": { "id": "uid-1", "name": "Camper\nX" },
        "area": "a".repeat(500),
    });
    let got = sanitize_peer_summary(&ok, 64).unwrap();
    assert_eq!(got.qualifier.as_ref().map(|q| q.chars().count()), Some(MAX_QUALIFIER_CHARS));
    assert_eq!(got.area.as_ref().map(|a| a.chars().count()), Some(MAX_AREA_CHARS));
    assert_eq!(got.lead, Some(SeatLead { id: "uid-1".into(), name: Some("Camper X".into()) }));

    for bad in [
        serde_json::json!({ "role": "boss", "qualifier": null, "lead": null, "area": null }),
        serde_json::json!({ "role": 7 }),
        serde_json::json!("leader"),
    ] {
        assert!(sanitize_peer_summary(&bad, 64).is_none(), "{bad}");
    }
    // A lead with a blank id is dropped, the seat kept.
    let blank = serde_json::json!({ "role": "worker", "qualifier": null, "lead": { "id": " ", "name": null }, "area": null });
    assert_eq!(sanitize_peer_summary(&blank, 64).unwrap().lead, None);
}

fn pane(oid: &str, view: &str, agent_id: &str, seat: Option<serde_json::Value>) -> crate::backend::obj::Block {
    let mut block = crate::backend::obj::Block { oid: oid.into(), ..Default::default() };
    block.meta.insert("view".into(), serde_json::json!(view));
    block.meta.insert("agentId".into(), serde_json::json!(agent_id));
    if let Some(seat) = seat {
        block.meta.insert(SEAT_META_KEY.into(), seat);
    }
    block
}

#[test]
fn only_agent_panes_whose_seat_changed_are_patched() {
    let leader = SeatSummary { role: "leader".into(), qualifier: Some("product".into()), lead: None, also_leads: None, area: None, steward: None };
    let current = seat_meta(Some(&leader));
    let blocks = vec![
        // Up to date: left alone.
        pane("b1", "agent", "a", Some(current.clone())),
        // Same agent, no seat yet: given it.
        pane("b2", "agent", "a", None),
        // Its seat was cleared: the key is removed (null).
        pane("b3", "agent", "b", Some(current.clone())),
        // No seat and none wanted: left alone.
        pane("b4", "agent", "c", None),
        // Not an agent pane, or an empty one: never touched.
        pane("b5", "term", "a", None),
        pane("b6", "agent", "", None),
        // An agent's history reader names it but is not its pane: never patched.
        {
            let mut reader = pane("b7", "agent", "a", None);
            reader.meta.insert(crate::backend::obj::HISTORY_READER_META_KEY.into(), serde_json::json!("a"));
            reader
        },
    ];
    let mut asked = Vec::new();
    let stale = stale_seat_meta(&blocks, |id| {
        asked.push(id.to_string());
        (id == "a").then(|| leader.clone())
    });
    assert_eq!(stale, vec![("b2".to_string(), current), ("b3".to_string(), serde_json::Value::Null)]);
    assert_eq!(asked, vec!["a", "b", "c"], "each agent is looked up once");
}

#[test]
fn a_pane_is_seeded_with_its_agents_seat() {
    let (store, _tmp) = store_with_registry();
    agent(&store, "lead-1", "Camper");
    agent(&store, "work-1", "Worker");
    make_worker_of(&store, "work-1", "lead-1");
    let mut meta = crate::backend::obj::MetaMapType::new();
    seed_meta(&store, "work-1", &mut meta);
    let seeded: SeatSummary = serde_json::from_value(meta[SEAT_META_KEY].clone()).unwrap();
    assert_eq!(seeded.qualifier.as_deref(), Some(SPAWNED_QUALIFIER));
    assert_eq!(seeded.lead, Some(SeatLead { id: "lead-1".into(), name: Some("Camper".into()) }));
    let mut none = crate::backend::obj::MetaMapType::new();
    seed_meta(&store, "lead-1", &mut none);
    assert!(none.is_empty(), "no seat, no key");
}

/// `validate` with every name an agent, for the checks of the further leads.
fn with_also(primary: Option<&str>, also: Option<&[&str]>) -> Result<AgentSeat, String> {
    let seat = SeatInput {
        lead: primary.map(str::to_string),
        also_leads: also.map(|l| l.iter().map(|s| s.to_string()).collect()),
        ..input("worker")
    };
    validate("me", &seat, 1, |id| id != "ghost", |_| None)
}

#[test]
fn a_seat_can_name_further_leads_and_a_list_without_them_is_unchanged() {
    let got = with_also(Some("lead-1"), Some(&[" lead-2 ", "", "lead-3@far"])).unwrap();
    assert_eq!(got.lead.as_deref(), Some("lead-1"));
    assert_eq!(got.also_leads, ["lead-2", "lead-3@far"], "trimmed, blanks dropped, order kept");
    // Absent: validate stores none; the caller that holds the stored seat keeps its list (`kept_also_leads`).
    assert!(with_also(Some("lead-1"), None).unwrap().also_leads.is_empty());
    // `[]` clears.
    assert!(with_also(Some("lead-1"), Some(&[])).unwrap().also_leads.is_empty());
    // Further leads with no primary lead are fine: the agent reports to the operator and is also led by them.
    assert_eq!(with_also(None, Some(&["lead-2"])).unwrap().also_leads, ["lead-2"]);
}

#[test]
fn the_list_of_further_leads_has_limits() {
    let four = ["l1", "l2", "l3", "l4"];
    assert_eq!(with_also(None, Some(&four)).unwrap().also_leads.len(), MAX_ALSO_LEADS);
    let five = ["l1", "l2", "l3", "l4", "l5"];
    assert!(with_also(None, Some(&five)).unwrap_err().contains("at most 4"));
    // Blanks do not count against the limit.
    assert!(with_also(None, Some(&["l1", "", "l2", " ", "l3", "l4"])).is_ok());
    for (what, also, primary, want) in [
        ("a duplicate", &["l1", "l1"][..], None, "twice"),
        ("a duplicate in another case", &["Far@Host", "far@host"][..], None, "twice"),
        ("the agent itself", &["me"][..], None, "itself"),
        ("the primary lead", &["l1"][..], Some("l1"), "already the primary lead"),
        ("an unknown agent", &["ghost"][..], None, "not an agent on this machine"),
    ] {
        let err = with_also(primary, Some(also)).unwrap_err();
        assert!(err.starts_with("INVALID_ARG") && err.contains(want), "{what}: {err}");
    }
}

#[test]
fn further_leads_add_no_cycle_and_a_stored_list_is_kept_less_the_new_primary() {
    // Both agents also report to each other: two lines, not a cycle (the tree follows the primary lead only).
    let mut seat = input("worker");
    seat.lead = Some("c".into());
    seat.also_leads = Some(vec!["b".into()]);
    assert!(check("a", &seat, &[("b", "a")]).is_ok());
    let stored = vec!["l1".to_string(), "l2".to_string()];
    assert_eq!(kept_also_leads(&stored, None), stored);
    assert_eq!(kept_also_leads(&stored, Some("L1")), ["l2"], "the new primary lead leaves the list");
}

#[test]
fn further_leads_are_shown_with_their_names_and_left_out_when_there_are_none() {
    let seat = AgentSeat { role: "worker".into(), also_leads: vec!["lead-2".into(), "AgentY@niche".into(), "gone".into()], ..Default::default() };
    let got = summarize(&seat, |id| (id == "lead-2").then(|| "Camper".to_string())).also_leads.unwrap();
    assert_eq!(
        got,
        [
            SeatLead { id: "lead-2".into(), name: Some("Camper".into()) },
            SeatLead { id: "AgentY@niche".into(), name: Some("AgentY@niche".into()) },
            SeatLead { id: "gone".into(), name: None },
        ]
    );
    let plain = summarize(&AgentSeat { role: "worker".into(), ..Default::default() }, |_| None);
    assert_eq!(plain.also_leads, None);
    assert!(serde_json::to_value(&plain).unwrap().get("also_leads").is_none(), "left out of the answer, so an older reader sees what it did");
}

#[test]
fn a_peers_further_leads_are_bounded() {
    let many: Vec<_> = (0..9).map(|i| serde_json::json!({ "id": format!("uid-{i}"), "name": "N\nX" })).chain([serde_json::json!({ "id": " ", "name": null })]).collect();
    let peer = serde_json::json!({ "role": "worker", "qualifier": null, "lead": null, "also_leads": many, "area": null });
    let got = sanitize_peer_summary(&peer, 64).unwrap().also_leads.unwrap();
    assert_eq!(got.len(), MAX_ALSO_LEADS);
    assert_eq!(got[0], SeatLead { id: "uid-0".into(), name: Some("N X".into()) });
    // None readable, or an older peer without the field: no list.
    let blank = serde_json::json!({ "role": "worker", "qualifier": null, "lead": null, "also_leads": [{ "id": " ", "name": null }], "area": null });
    assert_eq!(sanitize_peer_summary(&blank, 64).unwrap().also_leads, None);
    let old = serde_json::json!({ "role": "worker", "qualifier": null, "lead": null, "area": null });
    assert_eq!(sanitize_peer_summary(&old, 64).unwrap().also_leads, None);
}

#[test]
fn a_lead_relation_tells_the_primary_lead_from_a_further_one() {
    let seat = AgentSeat { role: "worker".into(), lead: Some("boss".into()), also_leads: vec!["steward".into(), "Far@host".into()], ..Default::default() };
    let same = |a: &str, b: &str| a.eq_ignore_ascii_case(b);
    let of = |who: &str| lead_relation_in(Some(&seat), who, same);
    assert_eq!((of("boss"), of("steward"), of("far@HOST"), of("stranger")), (LeadRelation::Primary, LeadRelation::Also, LeadRelation::Also, LeadRelation::NotALead));
    assert_eq!(lead_relation_in(None, "boss", same), LeadRelation::NotALead, "an agent with no seat has no lead");
    let alone = AgentSeat { role: "worker".into(), also_leads: vec!["steward".into()], ..Default::default() };
    assert_eq!(lead_relation_in(Some(&alone), "steward", same), LeadRelation::Also, "further leads with no primary lead");
    assert!(LeadRelation::Primary.is_primary() && LeadRelation::Primary.is_lead());
    assert!(!LeadRelation::Also.is_primary() && LeadRelation::Also.is_lead());
    assert!(!LeadRelation::NotALead.is_primary() && !LeadRelation::NotALead.is_lead());
    assert_eq!(all_leads(&seat).collect::<Vec<_>>(), ["boss", "steward", "Far@host"], "the primary lead first");
    assert_eq!(primary_lead(&AgentSeat { lead: Some(String::new()), ..Default::default() }), None, "a blank lead is none");
}

/// Every reader of a seat's lead says which one it means: the primary lead by `primary_lead`, `primary_lead_of` or `lead_relation`, or
/// every lead by `all_leads`. A new `.lead` read in server code fails here until it does, so a new power is never given to a further
/// lead by accident (or withheld by one).
#[test]
fn no_direct_reads_of_a_seats_lead() {
    // The files that handle the seat itself (validate, plan, write, show), and the ones whose `.lead` is another struct's field.
    const OWN: [&str; 7] = [
        "backend/agent_seat.rs",
        "agent_handlers/seat.rs",
        "app_api/agent_seats.rs",
        "agent_spawn/import.rs",
        "quiet_remote.rs",
        "storage/jekt_waiting.rs",
        "backend/jekt_wait_panel.rs",
    ];
    fn rust_files(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
        let Ok(entries) = std::fs::read_dir(dir) else { return };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                rust_files(&path, out);
            } else if path.extension().is_some_and(|x| x == "rs") {
                out.push(path);
            }
        }
    }
    let crates = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).parent().expect("the crates folder");
    let mut files = Vec::new();
    for krate in ["srv-core", "srv"] {
        rust_files(&crates.join(krate).join("src"), &mut files);
    }
    assert!(files.len() > 100, "the source was found ({} files)", files.len());
    let mut offenders = Vec::new();
    for path in files {
        let name = path.to_string_lossy().replace('\\', "/");
        let is_test_file = name.ends_with("_test.rs") || name.ends_with("_tests.rs") || name.ends_with("/tests.rs") || name.contains("/tests/");
        if is_test_file || OWN.iter().any(|own| name.ends_with(own)) {
            continue;
        }
        let text = std::fs::read_to_string(&path).unwrap_or_default();
        let code = text.split("#[cfg(test)]").next().unwrap_or_default();
        for (n, line) in code.lines().enumerate() {
            if line.trim_start().starts_with("//") {
                continue;
            }
            for (at, _) in line.match_indices(".lead") {
                let before = line[..at].chars().next_back();
                let after = line[at + ".lead".len()..].chars().next();
                let a_field_read = before.is_some_and(|c| c.is_alphanumeric() || matches!(c, '_' | ')' | ']'));
                let a_longer_name = after.is_some_and(|c| c.is_alphanumeric() || c == '_' || c == '(');
                if a_field_read && !a_longer_name {
                    offenders.push(format!("{}:{}: {}", name, n + 1, line.trim()));
                }
            }
        }
    }
    assert!(offenders.is_empty(), "read a seat's lead through agent_seat::{{primary_lead_of, lead_relation, all_leads}}:\n{}", offenders.join("\n"));
}

#[test]
fn the_seat_text_names_the_steward_only_while_nobody_holds_the_duty() {
    let (store, _tmp) = store_with_registry();
    agent(&store, "a-1", "Alder");
    agent(&store, "a-2", "Birch");
    let says = AgentSeat { role: "specialist".into(), area: Some("this computer's steward".into()), ..Default::default() };
    let other = AgentSeat { role: "worker".into(), ..Default::default() };
    store.agent_seat_set("a-1", Some(&says)).unwrap();
    store.agent_seat_set("a-2", Some(&other)).unwrap();
    let steward = |id: &str, seat: &AgentSeat| is_steward(steward_holder(&store, &store.agent_def_list().unwrap()).as_deref(), id, seat);
    assert!(steward("a-1", &says) && !steward("a-2", &other), "nobody holds the duty: the text decides");

    store.agent_steward_set("a-2", true).unwrap();
    assert!(steward("a-2", &other) && !steward("a-1", &says), "one holds it: the text no longer counts");
    let defs = store.agent_def_list().unwrap();
    assert_eq!(summary_in(&store, &defs, "a-2").unwrap().steward, Some(true));
    assert_eq!(summary_in(&store, &defs, "a-1").unwrap().steward, None);
    assert_eq!(listed(&store, "a-2").steward, Some(true));

    // A build that does not know the duty can clear a seat and leave the flag: no seat, no duty.
    store.agent_seat_set("a-2", None).unwrap();
    assert!(steward("a-1", &says));
    assert_eq!(listed(&store, "a-2").steward, None);
}
