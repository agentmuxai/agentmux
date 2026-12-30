// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What another person sent that the agent has not been given yet goes when that person is removed; nothing else does.

use super::super::*;
use crate::backend::message_origin::{OriginPerson, OriginRelation};

fn from_person(id: &str) -> RecordOrigin {
    let mut origin = MessageOrigin::from_sender("their-agent");
    origin.person = Some(OriginPerson { id: id.to_string(), name: "Pat".to_string(), relation: OriginRelation::Other });
    RecordOrigin::new(origin)
}

#[test]
fn a_waiting_message_from_a_removed_person_is_dropped_and_no_other() {
    let c = PersistentSubprocessController::new("tab".to_string(), "block-people".to_string(), None, None, None, None);
    let deferred = |line: &str, record: RecordOrigin| Deferred { line: line.to_string(), record, expires_at_ms: None, notes: Vec::new() };
    {
        let mut inner = c.inner.lock().unwrap();
        inner.deferred_deliveries.push_back(deferred("theirs", from_person("loc:pat")));
        inner.deferred_deliveries.push_back(deferred("another's", from_person("loc:kit")));
        inner.deferred_deliveries.push_back(deferred("mine", RecordOrigin::new(MessageOrigin::from_sender("agent1"))));
        inner.pending_send_messages.push_back(QueuedMessage::fresh(1, "theirs too".to_string(), from_person("loc:pat")));
        inner.pending_send_messages.push_back(QueuedMessage::already_persisted(2, "a retry".to_string()));
    }

    assert_eq!(c.drop_queued_from(&["loc:pat".to_string()]), 2);

    let inner = c.inner.lock().unwrap();
    assert_eq!(inner.deferred_deliveries.iter().map(|d| d.line.as_str()).collect::<Vec<_>>(), ["another's", "mine"]);
    assert_eq!(inner.pending_send_messages.iter().map(|m| m.seq).collect::<Vec<_>>(), [2]);
}

/// Claude has the message already, and its process ends before it began with it: the agent's next pane is not given it.
#[test]
fn what_claude_never_began_with_is_not_given_again_when_its_sender_was_removed() {
    let c = PersistentSubprocessController::new("tab".to_string(), "block-people-unread".to_string(), None, None, None, None);
    let line = |text: &str| serde_json::json!({ "type": "user", "uuid": text, "message": { "role": "user", "content": text } }).to_string();
    {
        let inner = c.inner.lock().unwrap();
        inner.sent.keep(&line("begun"), &from_person("loc:pat"), None, 0);
        inner.sent.keep(&line("theirs"), &from_person("loc:pat"), None, 0);
        inner.sent.keep(&line("another's"), &from_person("loc:kit"), None, 0);
        inner.sent.keep(&line("mine"), &RecordOrigin::new(MessageOrigin::from_sender("agent1")), None, 0);
        inner.sent.done_with("begun");
    }

    assert_eq!(c.drop_queued_from(&["loc:pat".to_string()]), 0, "Claude was given it");

    assert_eq!(c.take_others().iter().map(|m| m.text.as_str()).collect::<Vec<_>>(), ["another's", "mine"]);
}
