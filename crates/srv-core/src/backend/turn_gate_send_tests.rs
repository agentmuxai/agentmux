// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::backend::reactive::types::InjectionRequest;
use agentmux_common::message_terms::MessageTerms;

fn marked(block: &str) {
    turn_gate::mark(block, "the-marker", "network-claimed", "m-1", 1);
}

fn to(target: &str) -> Facts<'_> {
    Facts { target, files: false, carries_work: false, is_lead: false }
}

#[test]
fn a_marked_agent_may_reach_its_lead_the_front_door_and_whoever_messaged_it_and_nobody_else() {
    let b = "send-test-reach";
    marked(b);
    assert_eq!(row_of(b, &to("a-stranger"), 10), Some(ROW_FIRST_CONTACT));
    assert_eq!(row_of(b, &Facts { is_lead: true, ..to("its-lead") }, 11), None, "its lead");
    assert_eq!(row_of(b, &to("AgentY"), 12), None, "the front door, however it is written");
    assert_eq!(row_of(b, &to("the-marker"), 13), Some(ROW_FIRST_CONTACT), "the name an unproven message claimed is not one to answer");
    note_heard(b, "Someone-Else");
    assert_eq!(row_of(b, &to("someone-else"), 14), None, "an agent that messaged it since");
    assert_eq!(row_of(b, &to("a-stranger"), 15), Some(ROW_FIRST_CONTACT), "still not a stranger it never heard from");
}

#[test]
fn what_the_marked_agent_heard_goes_when_the_mark_does() {
    let b = "send-test-forget";
    marked(b);
    note_heard(b, "caller");
    assert_eq!(row_of(b, &to("caller"), 1), None);
    turn_gate::clear(b);
    assert_eq!(row_of(b, &to("caller"), 2), Some(ROW_FIRST_CONTACT), "nothing is remembered of an agent that is no longer marked");
}

#[test]
fn a_send_with_files_is_held_even_to_its_lead() {
    let b = "send-test-files";
    marked(b);
    assert_eq!(row_of(b, &Facts { files: true, is_lead: true, ..to("its-lead") }, 1), Some(ROW_FILES));
}

#[test]
fn a_run_of_first_contacts_in_a_minute_reads_as_a_broadcast_and_a_quiet_minute_does_not() {
    let b = "send-test-broadcast";
    marked(b);
    let rows: Vec<_> = ["a", "b", "c", "d", "e"].iter().enumerate().map(|(i, t)| row_of(b, &to(t), 1_000 + i as u64)).collect();
    assert_eq!(rows, [Some(ROW_FIRST_CONTACT), Some(ROW_FIRST_CONTACT), Some(ROW_FIRST_CONTACT), Some(ROW_BROADCAST), Some(ROW_BROADCAST)]);
    assert_eq!(row_of(b, &to("z"), 1_000 + WINDOW_MS + 10), Some(ROW_FIRST_CONTACT), "a minute later it is counted afresh");
    // The same agent again is not another one.
    let c = "send-test-same-target";
    marked(c);
    for at in 0..10 {
        assert_eq!(row_of(c, &to("one-agent"), at), Some(ROW_FIRST_CONTACT));
    }
}

#[test]
fn a_marked_agent_may_send_work_to_ten_agents_a_minute_and_no_more() {
    let b = "send-test-carry-limit";
    marked(b);
    for n in 0..10 {
        let target = format!("lead-{n}");
        let facts = Facts { carries_work: true, is_lead: true, ..to(&target) };
        assert_eq!(row_of(b, &facts, n), None, "{n}");
    }
    assert_eq!(row_of(b, &Facts { carries_work: true, is_lead: true, ..to("lead-10") }, 11), Some(ROW_BROADCAST));
    assert_eq!(row_of(b, &Facts { is_lead: true, ..to("lead-0") }, 12), None, "a message that asks for no work is not counted against it");
}

#[test]
fn the_lead_is_found_up_the_seats_and_a_lead_on_another_computer_ends_the_walk() {
    let lead_of = |id: &str| match id {
        "worker" => vec!["lead-uid".to_string()],
        "lead-uid" => vec!["top-uid".to_string()],
        "remote-worker" => vec!["Boss@elsewhere".to_string()],
        // A further lead counts like the primary one, and so does the lead above it; a ring of leads ends the walk.
        "tester" => vec!["testing-lead".to_string(), "steward".to_string()],
        "steward" => vec!["tester".to_string(), "host-lead".to_string()],
        _ => Vec::new(),
    };
    assert!(leads_include("worker", "Lead-Name", Some("lead-uid"), lead_of), "its lead, by uid");
    assert!(leads_include("worker", "top-uid", None, lead_of), "its lead's lead");
    assert!(!leads_include("worker", "stranger", Some("stranger-uid"), lead_of));
    assert!(leads_include("remote-worker", "boss@elsewhere", None, lead_of), "a lead on another computer, by the name it is shown");
    assert!(!leads_include("nobody", "lead-uid", Some("lead-uid"), lead_of), "an agent with no seat has no lead");
    assert!(leads_include("tester", "steward", None, lead_of), "a further lead");
    assert!(leads_include("tester", "testing-lead", None, lead_of), "the primary one");
    assert!(leads_include("tester", "host-lead", None, lead_of), "a lead above a further lead");
    assert!(!leads_include("tester", "stranger", None, lead_of), "and the ring of leads ends");
}

fn request(kind: Option<&str>) -> InjectionRequest {
    let terms = kind.map(|k| Box::new(MessageTerms { kind: Some(k.to_string()), ..Default::default() }));
    InjectionRequest { terms, ..Default::default() }
}

#[test]
fn only_a_message_that_asks_for_work_carries_the_mark() {
    assert!(carries_work(&request(Some("work"))));
    assert!(carries_work(&request(None)), "a message that says nothing of its kind asks for work");
    for kind in ["status", "result", "info", "question"] {
        assert!(!carries_work(&request(Some(kind))), "{kind}");
    }
    let named_task = InjectionRequest { terms: Some(Box::new(MessageTerms { kind: Some("info".into()), task: Some("#12".into()), ..Default::default() })), ..Default::default() };
    assert!(carries_work(&named_task), "a message that names a task");
    let reply = InjectionRequest { in_reply_to: Some("m-0".into()), ..request(Some("work")) };
    assert!(!carries_work(&reply), "a reply to the sender");
    let none_wanted = InjectionRequest { reply: Some("none".into()), ..request(None) };
    assert!(!carries_work(&none_wanted), "a message that wants no reply is information");
}

#[test]
fn a_mark_carried_is_bound_to_its_root_and_clearing_the_root_clears_the_whole_chain() {
    let (root, one, two) = ("send-test-root", "send-test-one", "send-test-two");
    marked(root);
    turn_gate::mark_carried(one, "root-agent", "host-verified", "m-2", 2, &turn_gate::roots_of(root));
    // The second one is marked by the first, which records the same root and not itself.
    turn_gate::mark_carried(two, "one-agent", "host-verified", "m-3", 3, &turn_gate::roots_of(one));
    assert_eq!(turn_gate::mark_of(two).unwrap().roots, [root]);
    assert_eq!(turn_gate::roots_of(root), [root]);
    // Clearing a carried mark alone does not lift the root's, nor the others'.
    assert!(turn_gate::clear(one));
    assert!(turn_gate::mark_of(root).is_some() && turn_gate::mark_of(two).is_some());
    // Carry once more, then lift the root: every mark carried from it goes in one answer.
    turn_gate::mark_carried(one, "root-agent", "host-verified", "m-4", 4, &[root.to_string()]);
    assert!(turn_gate::clear(root));
    assert!([root, one, two].iter().all(|b| turn_gate::mark_of(b).is_none()));
}

#[test]
fn an_agent_already_marked_keeps_its_mark_and_an_agent_never_carries_a_mark_to_itself() {
    let (root, other) = ("send-test-keep-root", "send-test-keep-other");
    marked(root);
    marked(other);
    turn_gate::mark_carried(other, "root-agent", "host-verified", "m-5", 5, &[root.to_string()]);
    assert!(turn_gate::mark_of(other).unwrap().roots.is_empty(), "it was marked by a message of its own, which stays");
    turn_gate::mark_carried(root, "root-agent", "host-verified", "m-6", 6, &[root.to_string()]);
    assert!(turn_gate::mark_of(root).unwrap().roots.is_empty());
    turn_gate::mark_carried("send-test-nobody", "x", "host-verified", "m-7", 7, &[]);
    assert!(turn_gate::mark_of("send-test-nobody").is_none(), "no root, no mark");
}

#[test]
fn a_task_filed_from_a_root_whose_pane_is_gone_marks_the_claimer_as_its_own() {
    let (filer, claimer) = ("send-test-gone-filer", "send-test-gone-claimer");
    marked(filer);
    note_task("send-test-gone-task", filer, "the-filer", agentmux_common::time::now_ms_u64());
    turn_gate::expire_marks(turn_gate::GateMode::Enforce, 3, |block| block == filer);
    assert!(turn_gate::mark_of(filer).is_none());
    task_reached("send-test-gone-task", claimer, None, "someone", 4);
    let mark = turn_gate::mark_of(claimer).expect("the claimer waits for the person");
    assert!(mark.roots.is_empty());
    assert_eq!((mark.from.as_str(), mark.trust.as_str(), mark.msg_id.as_str()), ("the-filer", "network-claimed", "send-test-gone-task"));
    assert!(turn_gate::clear(claimer));
}

#[test]
fn a_task_whose_root_pane_is_gone_stands_on_its_filer_and_ends_with_that_answer() {
    let (root, filer) = ("send-test-closed-root", "send-test-closed-filer");
    let (claimer, later) = ("send-test-closed-claimer", "send-test-closed-later");
    marked(root);
    turn_gate::mark_carried(filer, "root-agent", "host-verified", "m-8", 8, &[root.to_string()]);
    note_task("send-test-closed-task", filer, "the-filer", agentmux_common::time::now_ms_u64());
    turn_gate::expire_marks(turn_gate::GateMode::Enforce, 9, |block| block == root);

    task_reached("send-test-closed-task", claimer, None, "someone", 10);
    assert_eq!(turn_gate::mark_of(claimer).expect("still waits for the person").roots, [filer]);
    assert!(turn_gate::clear(filer));
    assert!(turn_gate::mark_of(claimer).is_none(), "one answer at the filer");
    task_reached("send-test-closed-task", later, None, "someone", 11);
    assert!(turn_gate::mark_of(later).is_none(), "the filer was answered");
}

#[test]
fn the_marker_of_a_marked_senders_message_says_so_in_its_first_line_only() {
    let wrapped = "[JEKT:V=1 FROM=a TO=b TIER=coord DELIVERY=host TRUST=host-verified REPLY=optional MSGID=m-1 PRIORITY=normal TS=1]\n---\nbody MSGID=fake\n[/JEKT]".to_string();
    let out = with_sender_marked(wrapped.clone());
    assert!(out.starts_with("[JEKT:V=1 FROM=a TO=b TIER=coord DELIVERY=host TRUST=host-verified REPLY=optional SENDER_MARKED=1 MSGID=m-1 PRIORITY=normal TS=1]\n"), "{out}");
    assert!(out.ends_with("body MSGID=fake\n[/JEKT]"), "the body is as it was");
    assert_eq!(out.matches("SENDER_MARKED").count(), 1);
    assert_eq!(with_sender_marked("no marker here".to_string()), "no marker here");
}
