// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A message that waits for a turn of the Codex App Server: dropped with the person it is from, and what waits for its
//! notes runs only when it is written.

use super::*;
use crate::backend::message_origin::MessageOrigin;

#[test]
fn a_waiting_message_from_a_removed_person_is_dropped_and_no_other() {
    let controller = AppServerController::new("block-1".to_string(), None, None, None, None);
    let message = |text: &str, person: Option<&str>| {
        use crate::backend::message_origin::{OriginPerson, OriginRelation};
        let mut origin = MessageOrigin::from_sender("an-agent");
        origin.person = person.map(|id| OriginPerson { id: id.to_string(), name: "Pat".to_string(), relation: OriginRelation::Other });
        QueuedMessage { text: text.to_string(), images: Vec::new(), record: Some(RecordOrigin::new(origin)) }
    };
    {
        let mut inner = controller.inner.lock().unwrap();
        inner.pending_messages.push_back(message("theirs", Some("loc:pat")));
        inner.pending_messages.push_back(message("another's", Some("loc:kit")));
        inner.pending_messages.push_back(message("mine", None));
    }
    assert_eq!(controller.drop_queued_from(&["loc:pat".to_string()]), 1);
    let inner = controller.inner.lock().unwrap();
    assert_eq!(inner.pending_messages.iter().map(|m| m.text.as_str()).collect::<Vec<_>>(), ["another's", "mine"]);
}

async fn until(what: &str, done: impl Fn() -> bool) {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    while !done() {
        assert!(tokio::time::Instant::now() < deadline, "timed out waiting for {what}");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

#[tokio::test]
async fn a_note_and_a_disk_copy_count_as_written_only_once_the_app_server_has_the_words() {
    use crate::backend::reactive::held_notes;
    use crate::backend::reactive::queued_copy::{QueuedCopy, QueuedEnd};
    use std::sync::atomic::{AtomicBool, Ordering};
    let block = "blk-app-server-note";
    let controller = Arc::new(AppServerController::new(block.to_string(), Some(Arc::new(mps::Broker::new())), None, None, None));
    controller.set_self_ref();
    let mut meta = crate::backend::obj::MetaMapType::new();
    meta.insert("cmd".to_string(), serde_json::json!(crate::test_support::fake_app_server_binary().to_string_lossy()));
    meta.insert("cmd:env".to_string(), serde_json::json!({ "AGENTMUX_FAKE_APP_SERVER_MODE": "requeue-after-turn-completes" }));
    controller.start(meta, None, false).expect("the stand-in starts");
    until("the session", || controller.inner.lock().unwrap().session.is_some()).await;
    controller.send_message("first message".to_string()).unwrap();
    // The turn's id is known only once `turn/start` has been answered: a message sent after that waits for the turn's end.
    until("the first turn", || controller.inner.lock().unwrap().session.as_ref().and_then(|s| s.snapshot().turn_id).is_some()).await;
    held_notes::hold(block, "note", "[AgentMux] a bulletin");
    let seen = Arc::new(AtomicBool::new(false));
    let flag = seen.clone();
    held_notes::when_delivered(block, "note", "[AgentMux] a bulletin", move || flag.store(true, Ordering::SeqCst));
    let (message, attached) = held_notes::attach(block, "second");
    let (copy, ticket) = QueuedCopy::new();
    let mut origin = MessageOrigin::user();
    origin.copy = copy;
    let record = RecordOrigin { origin, notes: attached.note_texts(), resend: false, unshown: false };
    controller.send_message_from(message, Vec::new(), false, Some(&record)).unwrap();
    attached.queued();
    assert!(ticket.is_queued(), "the sender is answered before the words are written");
    until("the second message to wait", || controller.inner.lock().unwrap().pending_messages.len() == 1).await;
    assert!(!seen.load(Ordering::SeqCst), "it waits for the turn before it");
    assert_eq!(ticket.end(), None, "its copy stays");
    until("the note to count as delivered", || seen.load(Ordering::SeqCst)).await;
    until("the message to be written", || ticket.end() == Some(QueuedEnd::Written)).await;
    controller.stop(true, STATUS_DONE).unwrap();
}

#[test]
fn the_persons_stop_ends_the_message_of_the_turn_and_not_one_waiting_behind_it() {
    stop_ends_only_the_turns_message(|c| c.send_input(BlockInputUnion::signal("SIGINT"), None).unwrap());
}

#[test]
fn stopping_the_agent_ends_the_message_of_the_turn_and_not_one_waiting_behind_it() {
    stop_ends_only_the_turns_message(|c| {
        c.end_turn_for_stop();
        c.stop(true, STATUS_DONE).unwrap();
    });
}

fn stop_ends_only_the_turns_message(stop: impl Fn(&AppServerController)) {
    use crate::backend::reactive::queued_copy::{CopyTicket, QueuedCopy, QueuedEnd, Undelivered};
    let controller = AppServerController::new("blk-app-server-stop".to_string(), None, None, None, None);
    let message = |text: &str| -> (QueuedMessage, CopyTicket) {
        let (copy, ticket) = QueuedCopy::new();
        let mut origin = MessageOrigin::from_sender("an-agent");
        origin.copy = copy;
        (QueuedMessage { text: text.to_string(), images: Vec::new(), record: Some(RecordOrigin::new(origin)) }, ticket)
    };
    let (running, stopped) = message("running");
    let (refused, waits) = message("refused while it runs");
    controller.turn_takes(&running);
    controller.turn_takes(&refused);
    controller.turn_left(&refused);
    stop(&controller);
    drop((running, refused));
    assert_eq!(stopped.end(), Some(QueuedEnd::Undelivered(Undelivered::Stopped)));
    assert_eq!(waits.end(), Some(QueuedEnd::TryFailed), "not the stopped turn's");
}
