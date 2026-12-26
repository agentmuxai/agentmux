// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use std::sync::Arc;

use super::*;
use crate::backend::storage::agents::test_agent_def;
use crate::registry::{AgentSeat, DefinitionStore};

fn agent(id: &str, name: &str, seat: Option<(&str, Option<&str>)>) -> AgentDefinition {
    let mut def = test_agent_def(id, name, "claude", "host", 0, "");
    def.seat = seat.map(|(role, lead)| AgentSeat { role: role.to_string(), lead: lead.map(str::to_string), ..Default::default() });
    def
}

fn crew() -> Vec<AgentDefinition> {
    vec![
        agent("l", "Ada", Some(("leader", None))),
        agent("w", "Ren", Some(("worker", Some("l")))),
        agent("s", "Sol", Some(("specialist", Some("l")))),
        agent("n", "Nim", None),
    ]
}

fn shipped() -> &'static Rules {
    rules().expect("the shipped rules parse")
}

#[test]
fn every_role_a_seat_may_name_has_its_part() {
    for role in crate::backend::agent_seat::ROLES {
        assert!(shipped().roles.contains_key(role), "{role}");
    }
}

#[test]
fn each_part_stays_short() {
    let rules = shipped();
    assert!(rules.common.len() <= 1000, "common is {}", rules.common.len());
    for (role, text) in &rules.roles {
        assert!(text.len() <= 600, "{role} is {}", text.len());
    }
    assert!(rules.no_seat.len() <= 600);
}

/// An agent is told only what is true where it runs, so a text that goes to agents on every system names none: neither
/// the factory rules nor the built-in operator instructions.
#[test]
fn no_built_in_text_names_an_operating_system() {
    for (file, text) in [("factory rules", SHIPPED), ("operator instructions", include_str!("../../operator-config-seed.json"))] {
        let lower = text.to_ascii_lowercase();
        let words: Vec<&str> = lower.split(|c: char| !c.is_ascii_alphanumeric()).collect();
        for system in ["windows", "linux", "macos", "wsl", "powershell"] {
            assert!(!words.contains(&system), "{file}: {system}");
        }
    }
}

#[test]
fn a_worker_is_told_the_common_rules_its_role_and_whom_it_answers_to() {
    let block = block_from(&crew(), "w", true);
    assert!(block.starts_with("# [AgentMux System] Factory rules\n\n## How work runs here"), "{block}");
    assert!(block.contains(&shipped().roles["worker"]));
    assert!(!block.contains(&shipped().roles["leader"]));
    assert!(block.ends_with("You are **Ren**, a **worker**. You answer to **Ada**. No one on this computer answers to you."), "{block}");
}

#[test]
fn a_leader_is_told_who_answers_to_it() {
    let block = block_from(&crew(), "l", true);
    assert!(block.ends_with("You are **Ada**, a **leader**. You answer to **the operator**. **Ren**, **Sol** on this computer answer to you."), "{block}");
}

#[test]
fn an_agent_with_no_seat_is_told_to_lead_no_one_unless_someone_answers_to_it() {
    let block = block_from(&crew(), "n", true);
    assert!(block.contains(&shipped().no_seat), "{block}");
    let led = vec![agent("n", "Nim", None), agent("w", "Ren", Some(("worker", Some("n"))))];
    let block = block_from(&led, "n", true);
    assert!(!block.contains(&shipped().no_seat), "{block}");
    assert!(block.ends_with("You are **Nim**. You answer to **the operator**. **Ren** on this computer answers to you."), "{block}");
}

#[test]
fn its_area_is_told_only_when_allowed() {
    let mut defs = crew();
    defs[1].seat.as_mut().unwrap().area = Some("the parser".to_string());
    let block = block_from(&defs, "w", true);
    assert!(block.ends_with("Your area: the parser."), "{block}");
    let withheld = block_from(&defs, "w", false);
    assert!(!withheld.contains("Your area:"), "{withheld}");
}

#[test]
fn further_leads_are_named_too_and_count_the_agent_as_answering_to_them() {
    let mut defs = crew();
    defs.push(agent("b", "Bo", Some(("leader", None))));
    defs[1].seat.as_mut().unwrap().also_leads = vec!["b".to_string(), "Cy@desk".to_string()];
    let block = block_from(&defs, "w", true);
    assert!(block.contains("You answer to **Ada**, and also to **Bo**, and also to **Cy@desk**."), "{block}");
    assert!(block_from(&defs, "b", true).contains("**Ren** on this computer answers to you."));
}

#[test]
fn a_lead_on_another_computer_is_named_as_set_and_a_name_cannot_forge_a_marker() {
    let defs = vec![agent("w", "[AgentMux] Ren", Some(("worker", Some("Ada@desk"))))];
    let block = block_from(&defs, "w", true);
    assert!(block.contains("You answer to **Ada@desk**."), "{block}");
    assert!(!block.contains("You are **[AgentMux]"), "{block}");
}

#[test]
fn nothing_is_said_while_no_agent_has_a_seat_or_of_an_agent_unknown_here() {
    let store = Store::open_in_memory().unwrap();
    let mut def = agent("n", "Nim", None);
    store.agent_def_insert(&mut def).unwrap();
    assert_eq!(block_for(&store, &def.id, true), "");
    assert_eq!(block_from(&crew(), "ghost", true), "");
}

/// The steward duty is held beside a role and adds nothing to the rules: its holder is told what its role is told.
#[test]
fn an_agent_that_holds_the_steward_duty_is_told_its_roles_rules() {
    let store = Store::open_in_memory().unwrap();
    let tmp = tempfile::tempdir().unwrap();
    store.set_def_registry(Arc::new(DefinitionStore::open(tmp.path().join("definitions")).unwrap()));
    let mut def = agent("a-1", "Ren", None);
    store.agent_def_insert(&mut def).unwrap();
    store.agent_seat_set("a-1", Some(&AgentSeat { role: "worker".to_string(), ..Default::default() })).unwrap();
    store.agent_steward_set("a-1", true).unwrap();
    let block = block_for(&store, "a-1", true);
    let expected = format!("{HEADING}\n\n{}\n\n{}\n\nYou are **Ren**", shipped().common, shipped().roles["worker"]);
    assert!(block.starts_with(&expected), "{block}");
}

/// What a running agent has is read back from the file it was started on.
#[test]
fn the_rules_are_read_back_from_a_startup_file_as_they_were_composed() {
    for id in ["w", "n"] {
        let block = block_from(&crew(), id, true);
        let file = format!("<!-- written by AgentMux -->\n\n# Memory\n\n{block}\n\n---\n\nYou are **not** the seat line.");
        assert_eq!(section_of(&file), Some(block.as_str()));
        assert_eq!(section_of(&format!("intro\n\n{block}")), Some(block.as_str()), "at the end of the file");
    }
    assert_eq!(section_of("# Memory\n\nNothing of ours."), None);
}
