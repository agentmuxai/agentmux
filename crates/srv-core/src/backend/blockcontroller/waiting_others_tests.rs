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
    let first = next_for(&agent).unwrap();
    assert_eq!(first.text, "one");
    assert_eq!(next_for(&agent), Some(first.clone()), "not taken: it is still the next one");
    given(&agent, &first);
    given(&agent, &first);
    for text in ["two", "three"] {
        let next = next_for(&agent).unwrap();
        assert_eq!(next.text, text);
        given(&agent, &next);
    }
    assert_eq!(next_for(&agent), None);
    assert!(!agents().contains(&agent));
}

#[test]
fn a_message_past_its_time_is_not_given() {
    let agent = format!("uid-{}", uuid::Uuid::new_v4());
    let expires = WaitingOther { expires_at_ms: Some(50), ..from_agent("for a minute") };
    carry(&agent, vec![expires, from_agent("for a day")], 0);
    let over = |now| take_expired(&agent, now).into_iter().map(|m| m.text).collect::<Vec<_>>();
    assert!(over(49).is_empty());
    assert_eq!(over(50), ["for a minute"]);
    assert_eq!(next_for(&agent).unwrap().text, "for a day");
    assert_eq!(over(KEEP_MS), ["for a day"]);
    assert_eq!(next_for(&agent), None);
    assert!(over(KEEP_MS).is_empty() && !agents().contains(&agent));
}

#[test]
fn what_a_removed_person_sent_does_not_go_with_the_agent() {
    let agent = format!("uid-{}", uuid::Uuid::new_v4());
    let person = format!("loc:{agent}");
    let mut theirs = from_agent("theirs");
    theirs.origin.person = Some(OriginPerson { id: person.clone(), name: "Pat".to_string(), relation: OriginRelation::Other });
    carry(&agent, vec![theirs, from_agent("ours")], 0);
    assert_eq!(drop_from(&[person]), 1);
    let left = next_for(&agent).unwrap();
    assert_eq!(left.text, "ours");
    given(&agent, &left);
}

#[test]
fn a_message_the_agent_goes_on_refusing_is_tried_less_and_less_often_and_then_given_up() {
    let agent = format!("uid-{}", uuid::Uuid::new_v4());
    carry(&agent, vec![from_agent("one"), from_agent("two"), from_agent("three")], 0);
    let refuse = |now| failed(&agent, &next_for(&agent).unwrap(), Some(("pane".to_string(), "no".to_string())), now);
    let (mut now, mut waits) = (0, Vec::new());
    for _ in 1..MAX_TRIES {
        assert!(due(&agent, now));
        assert!(!refuse(now), "not given up yet");
        assert_eq!((refusal(&agent, "pane").as_deref(), refusal(&agent, "another")), (Some("no"), None));
        let from = now;
        while !due(&agent, now) {
            now += 10_000;
        }
        waits.push((now - from) / 1000);
    }
    assert_eq!(waits[..6], [30, 60, 120, 240, 480, 600]);
    assert!(waits[6..].iter().all(|w| *w == 600), "{waits:?}");
    assert!(refuse(now), "given up");
    assert_eq!(next_for(&agent).unwrap().text, "two", "it no longer stands in the way");
    assert!(due(&agent, now), "which is tried at once");
    assert!(refuse(now), "the same refusal: this one has waited as long");
    assert_eq!(given(&agent, &next_for(&agent).unwrap()), MAX_TRIES - 1);
    assert!(!agents().contains(&agent));
}

#[test]
fn a_message_the_agent_takes_ends_the_waiting() {
    let agent = format!("uid-{}", uuid::Uuid::new_v4());
    carry(&agent, vec![from_agent("one"), from_agent("two")], 0);
    let one = next_for(&agent).unwrap();
    assert!(!failed(&agent, &one, Some(("pane".to_string(), "no".to_string())), 0));
    assert!(!due(&agent, 0));
    assert_eq!(given(&agent, &one), 1);
    assert!(due(&agent, 0), "the next one does not wait for what the first had to");
    assert_eq!(refusal(&agent, "pane"), None);
    given(&agent, &next_for(&agent).unwrap());
}

/// A message ended here, on purpose, says so: its copy on disk goes with it (`reactive::queued_copy`).
#[test]
fn a_message_dropped_on_purpose_says_so() {
    use crate::backend::reactive::queued_copy::{QueuedCopy, QueuedEnd};
    let agent = format!("uid-{}", uuid::Uuid::new_v4());
    let (copy, ticket) = QueuedCopy::new();
    let mut message = WaitingOther { expires_at_ms: Some(50), ..from_agent("for a minute") };
    message.origin.copy = copy;
    carry(&agent, vec![message], 0);
    assert_eq!(take_expired(&agent, 100).len(), 1);
    assert_eq!(ticket.end(), Some(QueuedEnd::Undelivered(crate::backend::reactive::queued_copy::Undelivered::Expired)));
}
