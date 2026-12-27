// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::backend::message_origin::{OriginPerson, OriginRelation};
use crate::backend::reactive::sanitize::user_turn_message;

fn record(origin: MessageOrigin, notes: &[&str]) -> RecordOrigin {
    RecordOrigin { notes: notes.iter().map(|n| n.to_string()).collect(), ..RecordOrigin::new(origin) }
}

fn from_agent(text: &str) -> WaitingOther {
    WaitingOther::of(text, Some(&record(MessageOrigin::from_sender("agent1"), &[])), false).unwrap()
}

#[test]
fn another_agents_message_is_taken_with_its_marker_and_the_persons_is_not() {
    let marked = "[JEKT:V=2 FROM=agent1 TO=me MSGID=m1]\nplease look";
    let other = WaitingOther::of(&format!("{marked}\n\n[AgentMux] a note"), Some(&record(MessageOrigin::from_sender("agent1"), &["[AgentMux] a note"])), true).unwrap();
    assert_eq!((other.text.as_str(), other.recorded), (marked, true));
    assert_eq!(other.notes, [("[AgentMux] a note".to_string(), "[AgentMux] a note".to_string())]);
    assert_eq!(other.origin, MessageOrigin::from_sender("agent1"));

    assert_eq!(WaitingOther::of(&user_turn_message("mine"), Some(&record(MessageOrigin::user(), &[])), false), None);
    assert_eq!(WaitingOther::of("whose is this", None, false), None, "whose it is can't be told");
}

#[test]
fn messages_are_given_in_order_each_once_and_one_that_was_not_taken_stays() {
    let agent = format!("uid-{}", uuid::Uuid::new_v4());
    carry(&agent, vec![from_agent("one"), from_agent("two")], 0);
    carry(&agent, vec![from_agent("three")], 1);
    let first = next_for(&agent, 2).unwrap();
    assert_eq!(first.text, "one");
    assert_eq!(next_for(&agent, 2), Some(first.clone()), "not taken: it is still the next one");
    given(&agent, &first);
    given(&agent, &first);
    for text in ["two", "three"] {
        let next = next_for(&agent, 2).unwrap();
        assert_eq!(next.text, text);
        given(&agent, &next);
    }
    assert_eq!(next_for(&agent, 2), None);
    assert!(!agents().contains(&agent));
}

#[test]
fn a_message_past_its_time_is_not_given() {
    let agent = format!("uid-{}", uuid::Uuid::new_v4());
    let expires = WaitingOther { expires_at_ms: Some(50), ..from_agent("for a minute") };
    carry(&agent, vec![expires, from_agent("for a day")], 0);
    assert_eq!(next_for(&agent, 49).unwrap().text, "for a minute");
    assert_eq!(next_for(&agent, 50).unwrap().text, "for a day");
    assert_eq!(next_for(&agent, KEEP_MS), None);
}

#[test]
fn what_a_removed_person_sent_does_not_go_with_the_agent() {
    let agent = format!("uid-{}", uuid::Uuid::new_v4());
    let person = format!("loc:{agent}");
    let mut theirs = from_agent("theirs");
    theirs.origin.person = Some(OriginPerson { id: person.clone(), name: "Pat".to_string(), relation: OriginRelation::Other });
    carry(&agent, vec![theirs, from_agent("ours")], 0);
    assert_eq!(drop_from(&[person]), 1);
    let left = next_for(&agent, 1).unwrap();
    assert_eq!(left.text, "ours");
    given(&agent, &left);
}
