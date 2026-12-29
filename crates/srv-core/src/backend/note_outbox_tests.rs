// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;

fn held(agent: &str, text: &str) -> Line {
    Line { agent: agent.into(), text: text.into(), held_key: Some(format!("quiet:{agent}")), about: None, closing: false }
}

fn urgent(agent: &str, text: &str) -> Line {
    Line { agent: agent.into(), text: text.into(), held_key: None, about: None, closing: false }
}

#[test]
fn a_lone_urgent_note_goes_at_once_and_opens_no_window() {
    let mut o = Outbox::default();
    let out = o.push("leader", urgent("a", "Your worker A stopped: its process exited."), 1_000).expect("sent now");
    assert_eq!(out.text, "[AgentMux] Your worker A stopped: its process exited.");
    assert_eq!(out.wait_key, None);
    assert!(o.is_empty());
}

#[test]
fn a_note_that_can_wait_opens_a_window_and_a_window_of_one_is_the_note_unchanged() {
    let mut o = Outbox::default();
    assert_eq!(o.push("leader", held("a", "Your agent A has been quiet for 22 min on #5."), 1_000), None);
    assert!(o.take_due(1_000 + WINDOW_MS - 1).is_empty(), "the window is not over");
    let due = o.take_due(1_000 + WINDOW_MS);
    assert_eq!(due.len(), 1);
    assert_eq!(due[0].text, "[AgentMux] Your agent A has been quiet for 22 min on #5.");
    assert_eq!(due[0].wait_key.as_deref(), Some("quiet:a"), "its own key, as before");
    assert!(o.is_empty());
}

#[test]
fn notes_in_one_window_leave_as_one_note_with_a_line_each() {
    let mut o = Outbox::default();
    assert_eq!(o.push("leader", held("a", "A is quiet."), 0), None);
    assert_eq!(o.push("leader", urgent("b", "B stopped."), 5_000), None, "joins the open window, even when urgent");
    assert_eq!(o.push("leader", held("c", "C is quiet."), 6_000), None);
    let due = o.take_due(WINDOW_MS);
    assert_eq!(due.len(), 1);
    assert_eq!(due[0].text, "[AgentMux] 3 of your agents need a look:\n- A is quiet.\n- B stopped.\n- C is quiet.");
    assert_eq!(due[0].wait_key, None, "one line must be heard now, so the note is not held");
}

#[test]
fn a_later_note_about_the_same_agent_replaces_its_line() {
    let mut o = Outbox::default();
    o.push("leader", held("a", "A is quiet."), 0);
    o.push("leader", held("b", "B is quiet."), 1_000);
    o.push("leader", urgent("a", "A stopped."), 2_000);
    let due = o.take_due(WINDOW_MS);
    assert_eq!(due[0].text, "[AgentMux] 2 of your agents need a look:\n- A stopped.\n- B is quiet.");
}

#[test]
fn a_group_of_notes_that_can_all_wait_waits_under_a_key_no_later_group_replaces() {
    let mut o = Outbox::default();
    o.push("leader", held("a", "A is quiet."), 0);
    o.push("leader", held("b", "B is quiet."), 1_000);
    let first = o.take_due(WINDOW_MS).remove(0);
    o.push("leader", held("c", "C is quiet."), 100_000);
    o.push("leader", held("d", "D is quiet."), 101_000);
    let second = o.take_due(100_000 + WINDOW_MS).remove(0);
    assert!(first.wait_key.is_some() && second.wait_key.is_some());
    assert_ne!(first.wait_key, second.wait_key);
}

#[test]
fn each_leader_has_its_own_window() {
    let mut o = Outbox::default();
    o.push("one", held("a", "A is quiet."), 0);
    o.push("two", held("a", "A is quiet."), 10_000);
    assert_eq!(o.take_due(WINDOW_MS).len(), 1, "only the first leader's window is over");
    assert_eq!(o.take_due(10_000 + WINDOW_MS).len(), 1);
    assert!(o.is_empty());
}

#[test]
fn an_urgent_note_after_a_window_closed_goes_at_once_again() {
    let mut o = Outbox::default();
    o.push("leader", held("a", "A is quiet."), 0);
    o.take_due(WINDOW_MS);
    assert!(o.push("leader", urgent("b", "B failed."), WINDOW_MS + 1).is_some());
}

#[test]
fn a_note_that_could_not_be_delivered_is_tried_again_and_then_let_go() {
    let outbox = parking_lot::Mutex::new(Outbox::default());
    let out = outbox.lock().push("leader", urgent("a", "Your worker A stopped: its process exited."), 1_000).expect("sent now");

    Outbox::hand_over(&outbox, vec![out.clone()], 1_000, |_| false);
    assert!(!outbox.lock().is_empty());
    let again = outbox.lock().take_due(6_000);
    assert_eq!(again, vec![out.clone()]);
    Outbox::hand_over(&outbox, again, 6_000, |_| true);
    assert!(outbox.lock().is_empty(), "taken, so not kept");

    Outbox::hand_over(&outbox, vec![out], 1_000 + UNDELIVERED_MS, |_| false);
    assert!(outbox.lock().is_empty(), "too old to try again");
}

#[test]
fn a_line_about_a_failed_try_is_not_tried_again_by_the_note_it_left_in() {
    let outbox = parking_lot::Mutex::new(Outbox::default());
    outbox.lock().push("leader", held("b", "B is quiet."), 0);
    outbox.lock().push("leader", Line { about: Some("msg-1".into()), ..urgent("a", "A could not start.") }, 1_000);
    let due = outbox.lock().take_due(WINDOW_MS);

    Outbox::hand_over(&outbox, due, WINDOW_MS, |_| false);
    let again = outbox.lock().take_due(WINDOW_MS + 1);
    assert_eq!(again.len(), 1);
    assert_eq!((again[0].text.as_str(), again[0].about.len()), ("[AgentMux] B is quiet.", 0), "the next try of the held message says the other again");

    let lone = outbox.lock().push("other", Line { about: Some("msg-2".into()), ..urgent("c", "C could not start.") }, 0).expect("sent now");
    Outbox::hand_over(&outbox, vec![lone], 0, |_| false);
    assert!(outbox.lock().is_empty(), "nothing left to keep");
}

#[test]
fn a_line_replaced_before_it_left_is_reported_as_read_by_nobody() {
    let mut o = Outbox::default();
    let failed = Line { about: Some("msg-1".into()), ..urgent("a", "A stopped.") };
    let lone = o.push("other", failed.clone(), 0).expect("sent now");
    assert_eq!(lone.about, ["msg-1"]);
    o.push("leader", held("b", "B is quiet."), 0);
    o.push("leader", failed, 1_000);
    assert!(o.take_replaced().is_empty());
    o.push("leader", held("a", "A is quiet."), 2_000);
    assert_eq!(o.take_replaced(), ["msg-1"]);
    assert!(o.take_due(WINDOW_MS)[0].about.is_empty());
}

#[test]
fn a_held_message_counts_as_told_while_a_copy_is_on_its_way_or_arrived() {
    use crate::backend::worker_failure_note::{note_expected, note_queued, note_sent, take_failed_note, told_of};
    note_expected("one-of-two");
    note_expected("none-of-two");
    note_queued("one-of-two", 2);
    assert!(told_of("one-of-two"), "on its way");
    note_sent("one-of-two", true);
    note_sent("one-of-two", false);
    assert!(told_of("one-of-two"), "one watcher has it");
    assert_eq!(take_failed_note("one-of-two"), Some(true));
    note_queued("none-of-two", 2);
    note_sent("none-of-two", false);
    assert!(told_of("none-of-two"), "the other copy is still on its way");
    note_sent("none-of-two", false);
    assert!(!told_of("none-of-two"), "nobody was told");
    assert_eq!(take_failed_note("none-of-two"), Some(false), "a note was due all the same");
    assert_eq!(take_failed_note("none-of-two"), None);
}

#[test]
fn a_failed_try_composed_after_the_end_does_not_replace_how_it_ended() {
    let mut o = Outbox::default();
    o.push("leader", held("b", "B is quiet."), 0);
    o.push("leader", Line { closing: true, ..urgent("a", "A's message was refused.") }, 1_000);
    o.push("leader", Line { about: Some("msg-1".into()), ..urgent("a", "A could not start.") }, 2_000);
    assert_eq!(o.take_due(WINDOW_MS)[0].text, "[AgentMux] 3 updates about your agents:\n- B is quiet.\n- A's message was refused.\n- A could not start.");
}

#[test]
fn how_two_messages_for_one_agent_ended_are_both_said() {
    let mut o = Outbox::default();
    o.push("leader", held("b", "B is quiet."), 0);
    o.push("leader", Line { closing: true, ..urgent("a", "One message for A expired.") }, 1_000);
    o.push("leader", Line { closing: true, ..urgent("a", "Another message for A was refused.") }, 2_000);
    o.push("leader", urgent("a", "A stopped."), 3_000);
    assert_eq!(
        o.take_due(WINDOW_MS)[0].text,
        "[AgentMux] 4 updates about your agents:\n- B is quiet.\n- One message for A expired.\n- Another message for A was refused.\n- A stopped."
    );
}

#[test]
fn nothing_is_kept_of_a_held_message_whose_note_never_came_or_came_after_its_end() {
    use crate::backend::worker_failure_note::{note_dropped, note_expected, note_queued, take_failed_note};
    note_expected("no-note");
    note_dropped("no-note");
    assert_eq!(take_failed_note("no-note"), None);
    note_expected("ended-first");
    assert_eq!(take_failed_note("ended-first"), None, "no note was due yet");
    note_queued("ended-first", 1);
    assert_eq!(take_failed_note("ended-first"), None, "and the late one leaves nothing behind");
}
