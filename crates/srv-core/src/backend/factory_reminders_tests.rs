// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::backend::storage::agents::test_agent_def;
use crate::registry::AgentSeat;

fn agent(id: &str, name: &str, role: &str, lead: Option<&str>) -> AgentDefinition {
    let mut def = test_agent_def(id, name, "claude", "host", 0, "");
    def.seat = Some(AgentSeat { role: role.to_string(), lead: lead.map(str::to_string), ..Default::default() });
    def
}

fn crew() -> Vec<AgentDefinition> {
    vec![
        agent("f", "Fay", "foreman", None),
        agent("l", "Ada", "leader", Some("f")),
        agent("w", "Ren", "worker", Some("l")),
        agent("s", "Sol", "specialist", Some("l")),
    ]
}

fn claim(defs: &[AgentDefinition], agent: &str, kind: &str, after: bool, busy: &[&str]) -> Option<String> {
    let busy: HashSet<String> = busy.iter().map(|s| s.to_string()).collect();
    claim_line(defs, &Claim { agent, kind, starts_after_something: after, busy: &busy })
}

#[test]
fn a_foreman_claiming_a_build_is_sent_to_the_agents_there_are() {
    let got = claim(&crew(), "f", "build", true, &[]).unwrap();
    assert!(got.contains("your team (Ada)"), "{got}");
    // No leader yet: the agents it has, and none is named that isn't there.
    let small = vec![agent("f", "Fay", "foreman", None), agent("w", "Ren", "worker", None)];
    let got = claim(&small, "f", "build", true, &[]).unwrap();
    assert!(got.contains("your team (Ren)") && !got.contains("leader"), "{got}");
    assert_eq!(claim(&small[..1], "f", "build", true, &[]), None, "alone, it builds");
}

#[test]
fn a_leader_is_reminded_only_while_someone_under_it_is_free() {
    let got = claim(&crew(), "l", "build", true, &["w"]).unwrap();
    assert!(got.starts_with("Reminder: Sol answers to you and holds no task"), "{got}");
    let both = claim(&crew(), "l", "build", true, &[]).unwrap();
    assert!(both.starts_with("Reminder: Ren, Sol answer to you and hold no task"), "{both}");
    assert_eq!(claim(&crew(), "l", "build", true, &["w", "s"]), None);
    assert_eq!(claim(&crew(), "l", "build", true, &["Ren", "sol"]), None, "a claim recorded by name");
}

#[test]
fn a_build_with_no_spec_behind_it_is_said_and_other_tasks_say_nothing() {
    let got = claim(&crew(), "Ren", "build", false, &[]).unwrap();
    assert!(got.contains("starts after no spec"), "{got}");
    assert_eq!(claim(&crew(), "w", "fix", false, &[]), None);
    assert_eq!(claim(&crew(), "w", "build", true, &[]), None);
    assert_eq!(claim(&crew(), "ghost", "build", false, &[]), None);
}

#[test]
fn a_worker_filing_for_someone_else_is_told_who_its_lead_is() {
    let got = filing_line(&crew(), "w", "Sol").unwrap();
    assert!(got.contains("your lead is Ada"), "{got}");
    for own in ["", "w", "Ren", "l", "Ada"] {
        assert_eq!(filing_line(&crew(), "w", own), None, "{own}");
    }
    assert_eq!(filing_line(&crew(), "s", "Ren"), None, "a specialist passes work to its owner");
}

fn message(defs: &[AgentDefinition], from: &str, to: &str, answers: bool, heard: &[(&str, &str)]) -> Option<String> {
    let heard: Vec<(String, String)> = heard.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect();
    message_line(defs, &Sent { from, to, answers, heard: &|| heard.clone() })
}

#[test]
fn who_wrote_lately_is_looked_up_only_when_a_reminder_would_be_given() {
    let asked = std::cell::Cell::new(0);
    let heard = || {
        asked.set(asked.get() + 1);
        Vec::new()
    };
    let send = |from, to, answers| message_line(&crew(), &Sent { from, to, answers, heard: &heard });
    for (from, to, answers) in [("l", "Fay", false), ("w", "Ada", false), ("w", "Sol", false), ("w", "Fay", true)] {
        assert_eq!(send(from, to, answers), None);
    }
    assert_eq!(asked.get(), 0);
    assert!(send("w", "Fay", false).is_some());
    assert_eq!(asked.get(), 1);
}

#[test]
fn an_answer_past_the_lead_says_nothing_and_a_first_message_does() {
    assert_eq!(message(&crew(), "w", "Fay", true, &[]), None, "it names the message it answers");
    assert_eq!(message(&crew(), "w", "Fay", false, &[("Fay", "Ren")]), None, "Fay wrote to it lately");
    assert!(message(&crew(), "w", "Fay", false, &[("Ren", "Fay"), ("Fay", "Ada"), ("Ada", "Ren")]).is_some(), "Fay did not");
}

#[test]
fn a_message_past_the_lead_is_answered_with_who_the_lead_is() {
    let got = message(&crew(), "w", "Fay", false, &[]).unwrap();
    assert!(got.contains("your lead is Ada"), "{got}");
    assert_eq!(message(&crew(), "w", "Ada", false, &[]), None, "its lead");
    assert_eq!(message(&crew(), "w", "Sol", false, &[]), None, "a peer");
    assert_eq!(message(&crew(), "l", "Fay", false, &[]), None, "a leader answers to the foreman");
}

#[test]
fn a_further_lead_is_not_past_the_lead() {
    let mut defs = crew();
    defs.push(agent("b", "Bo", "leader", None));
    defs[2].seat.as_mut().unwrap().also_leads = vec!["b".to_string()];
    assert_eq!(message(&defs, "w", "Bo", false, &[]), None);
}
