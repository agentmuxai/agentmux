// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::backend::attachments::prompt::{append, list_block, Resolved};
use crate::backend::blockcontroller;
use crate::backend::rpc_types::AttachmentRef;
use crate::server::tests::test_state;

/// A block of agent `uid-r` with `messages` held for it, the way the person's window stores them.
fn block_holding(state: &AppState, messages: serde_json::Value) -> String {
    let mut block = Block { oid: uuid::Uuid::new_v4().to_string(), ..Default::default() };
    block.meta.insert("agentId".into(), "uid-r".into());
    state.mstore.insert(&mut block).unwrap();
    let held = serde_json::json!({ "agentId": "uid-r", "messages": messages, "proven": true });
    state.mstore.set_person_text(&block.oid, "agent:held_input", Some(held)).unwrap();
    block.oid
}

fn define_second_agent(state: &AppState) {
    state.mstore.conn().lock().unwrap().execute("INSERT INTO db_agents (id, name, provider) VALUES ('uid-before', 'B', 'claude')", []).unwrap();
}

fn define_agent(state: &AppState) {
    state.mstore.conn().lock().unwrap().execute("INSERT INTO db_agents (id, name, provider) VALUES ('uid-r', 'R', 'claude')", []).unwrap();
}

#[test]
fn queued_messages_come_before_held_ones_without_the_list_of_files_srv_added() {
    let typed = |text: &str| Typed { text: text.into(), ..Default::default() };
    let a = file('a', "a.txt");
    let messages = gather(vec!["queued first".to_string(), sent_with("look", &[a.clone()], &[])], Vec::new(), vec![typed("typed during an outage")]);
    assert_eq!(messages, [typed("queued first"), Typed { files: vec![a], ..typed("look") }, typed("typed during an outage")]);
    let quoted = format!("why does {} appear?", prompt::BLOCK_OPEN);
    assert_eq!(gather(vec![quoted.clone()], Vec::new(), Vec::new()), [typed(&quoted)]);
}

#[test]
fn what_the_box_holds_stays_and_what_does_not_fit_is_left_out() {
    let typed = |text: String| Typed { text, ..Default::default() };
    let messages = [typed("x".repeat(INPUT_HISTORY_MAX_TEXT)), typed("short".into())];
    let (draft, added) = add_to("half typed\n", &messages, "");
    assert_eq!((draft.as_str(), added), ("half typed\n\nshort", vec![&messages[1]]));
}

#[test]
fn what_the_process_had_goes_in_front_of_what_waited_behind_it() {
    let typed = |text: &str| Typed { text: text.into(), ..Default::default() };
    let messages = [typed("first"), typed("second")];
    let add = |draft: &str, last: &str| add_to(draft, &messages, last).0;
    assert_eq!(add("half typed\n\nthird", "third"), "half typed\n\nfirst\n\nsecond\n\nthird");
    assert_eq!(add("third", "third"), "first\n\nsecond\n\nthird");
    assert_eq!(add("third, and edited since", "third"), "third, and edited since\n\nfirst\n\nsecond");
    let long = "x".repeat(INPUT_HISTORY_MAX_TEXT - 6);
    assert_eq!(add_to(&long, &messages, &long), (long.clone(), Vec::new()), "what is there never makes room");
}

#[tokio::test]
async fn a_second_shut_down_adds_nothing_twice() {
    let state = test_state();
    define_agent(&state);
    let block = block_holding(&state, serde_json::json!([{ "id": "m1", "text": "held", "heldAt": 1, "attachments": [{ "id": "a" }] }]));
    let first = return_waiting_typed(&state, &block);
    assert_eq!((first.saved, first.unsaved, first.files), (1, 0, true));
    let second = return_waiting_typed(&state, &block);
    assert_eq!((second.saved, second.unsaved), (0, 0));
    assert_eq!(state.mstore.input_draft_get("uid-r").unwrap().as_deref(), Some("held"));
}

#[tokio::test]
async fn words_that_cannot_be_saved_are_counted_not_dropped_silently() {
    let state = test_state();
    let block = block_holding(&state, serde_json::json!([{ "id": "m1", "text": "held", "heldAt": 1 }]));
    let returned = return_waiting_typed(&state, &block);
    assert_eq!((returned.saved, returned.unsaved), (0, 1));
}

#[tokio::test]
async fn a_close_returns_what_srv_held_and_app_exit_leaves_it_on_the_block() {
    use crate::sagas::agent_teardown::{run, Policy};
    let state = test_state();
    define_agent(&state);
    let block = block_holding(&state, serde_json::json!([{ "id": "m1", "text": "held", "heldAt": 1 }]));
    run(&state, &block, Policy::app_exit()).await;
    assert_eq!(state.mstore.input_draft_get("uid-r").unwrap(), None);
    run(&state, &block, Policy::close()).await;
    assert_eq!(state.mstore.input_draft_get("uid-r").unwrap().as_deref(), Some("held"));
}

/// The agent on block `0`, with messages still in its queue, and those its process never began with.
struct Queue(String, std::sync::Mutex<Vec<String>>, std::sync::Arc<std::sync::Mutex<Vec<String>>>, std::sync::atomic::AtomicBool);

impl blockcontroller::Controller for Queue {
    fn start(&self, _: crate::backend::obj::MetaMapType, _: Option<serde_json::Value>, _: bool) -> Result<(), String> {
        Ok(())
    }
    fn stop(&self, _: bool, _: &str) -> Result<(), String> {
        // As the real one: the queue goes with the process.
        self.1.lock().unwrap().clear();
        self.3.store(true, std::sync::atomic::Ordering::SeqCst);
        Ok(())
    }
    fn take_waiting_typed(&self) -> Vec<String> {
        std::mem::take(&mut *self.1.lock().unwrap())
    }
    fn take_typed_left_by_process(&self) -> blockcontroller::TypedFuture {
        // Still in the registry and never stopped: its process has not been ended.
        let ended = blockcontroller::get_controller(&self.0).is_none() || self.3.load(std::sync::atomic::Ordering::SeqCst);
        Box::pin(std::future::ready(if ended { std::mem::take(&mut *self.2.lock().unwrap()) } else { Vec::new() }))
    }
    fn get_runtime_status(&self) -> blockcontroller::BlockControllerRuntimeStatus {
        blockcontroller::BlockControllerRuntimeStatus { blockid: self.0.clone(), ..Default::default() }
    }
    fn send_input(&self, _: blockcontroller::BlockInputUnion, _: Option<u64>) -> Result<(), String> {
        Ok(())
    }
    fn controller_type(&self) -> &str {
        "stub"
    }
    fn block_id(&self) -> &str {
        &self.0
    }
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}

/// Shut down and closing the pane ask twice: before the process ends for its queue, and after it for what it never began with.
#[tokio::test]
async fn what_the_process_never_began_with_comes_back_once_and_in_its_order() {
    use crate::sagas::agent_teardown::{run, Policy};
    for policy in [Policy::quit(), Policy::close()] {
        let state = test_state();
        define_agent(&state);
        let block = block_holding(&state, serde_json::json!([{ "id": "m1", "text": "third", "heldAt": 1 }]));
        state.mstore.input_draft_set("uid-r", "half typed", 1).unwrap();
        let left = std::sync::Arc::new(std::sync::Mutex::new(vec!["first".to_string()]));
        blockcontroller::register_controller(&block, std::sync::Arc::new(Queue(block.clone(), std::sync::Mutex::new(vec!["second".into()]), left, Default::default())));
        let report = run(&state, &block, policy).await;
        assert_eq!((report.typed.saved, report.typed.unsaved), (3, 0));
        run(&state, &block, policy).await;
        assert_eq!(state.mstore.input_draft_get("uid-r").unwrap().as_deref(), Some("half typed\n\nfirst\n\nsecond\n\nthird"));
        blockcontroller::unmark_closing(&block);
    }
}

/// Shut down that keeps the agent's programs stops it and does not close it, and its message box gets the same.
#[tokio::test]
async fn a_shut_down_that_keeps_programs_returns_what_was_typed_too() {
    use crate::sagas::agent_teardown::stop_keeping_programs;
    let state = test_state();
    define_agent(&state);
    let block = block_holding(&state, serde_json::json!([{ "id": "m1", "text": "third", "heldAt": 1 }]));
    let left = std::sync::Arc::new(std::sync::Mutex::new(vec!["first".to_string()]));
    let queue = Queue(block.clone(), std::sync::Mutex::new(vec!["second".into()]), left, Default::default());
    blockcontroller::register_controller(&block, std::sync::Arc::new(queue));
    let report = stop_keeping_programs(&state, &block).await.expect("stopped");
    assert_eq!((report.typed.saved, report.typed.unsaved), (3, 0));
    assert_eq!(state.mstore.input_draft_get("uid-r").unwrap().as_deref(), Some("first\n\nsecond\n\nthird"));
    blockcontroller::delete_controller(&block);
}

fn file(id: char, name: &str) -> AttachmentRef {
    AttachmentRef { id: id.to_string().repeat(64), name: name.into() }
}

/// `text` sent with `files`, as it waits in the queue.
fn sent_with(text: &str, files: &[AttachmentRef], missing: &[&str]) -> String {
    let item = |(at, f): (usize, &AttachmentRef)| Resolved {
        number: at + 1,
        name: f.name.clone(),
        path: format!("/data/attachments/named/{}/{}", f.id, f.name).into(),
        mime: "text/plain".into(),
        page_count: None,
        note: None,
    };
    let items: Vec<_> = files.iter().enumerate().map(item).collect();
    append(text, &list_block(&items, &missing.iter().map(|m| m.to_string()).collect::<Vec<_>>(), &[]))
}

/// What comes back for `queued` and `held`, and the draft with its files afterwards.
fn returned(queued: Vec<String>, held: serde_json::Value) -> (Returned, String, Vec<AttachmentRef>) {
    let state = test_state();
    define_agent(&state);
    let block = block_holding(&state, held);
    blockcontroller::register_controller(&block, std::sync::Arc::new(Queue(block.clone(), std::sync::Mutex::new(queued), Default::default(), Default::default())));
    let returned = return_waiting_typed(&state, &block);
    let draft = state.mstore.input_draft_get("uid-r").unwrap().unwrap_or_default();
    (returned, draft, state.mstore.input_draft_files_take("uid-r").unwrap())
}

#[tokio::test]
async fn the_files_of_queued_and_held_messages_go_with_the_draft() {
    let (a, b, c) = (file('a', "notes.md"), file('b', "plan.txt"), file('c', "log.txt"));
    let queued = vec![sent_with("look", &[a.clone(), b.clone()], &[]), sent_with("", &[a.clone()], &[])];
    let held = serde_json::json!([{ "id": "m1", "text": "held", "heldAt": 1, "attachments": [c.clone()] }]);
    let (back, draft, files) = returned(queued, held);
    assert_eq!((back.saved, back.unsaved, back.files), (2, 0, false));
    assert_eq!(draft, "look\n\nheld");
    assert_eq!(files, [a, b, c]);
}

#[tokio::test]
async fn a_file_that_is_gone_or_whose_words_did_not_fit_is_said_to_be_missing() {
    let (a, b) = (file('a', "a.txt"), file('b', "b.txt"));
    let (back, _, files) = returned(vec![sent_with("look", &[a.clone()], &["swept.txt"])], serde_json::json!([]));
    assert!(back.files);
    assert_eq!(files, [a.clone()]);
    let queued = vec![sent_with(&"x".repeat(INPUT_HISTORY_MAX_TEXT + 1), &[a], &[]), sent_with("short", &[b.clone()], &[])];
    let (back, draft, files) = returned(queued, serde_json::json!([]));
    assert_eq!((back.saved, back.unsaved, back.files), (1, 1, true));
    assert_eq!((draft.as_str(), files), ("short", vec![b]));
}

/// The `agent-words-returned` events of `state` from now on, with the scopes each was sent to.
fn told(state: &AppState) -> Arc<std::sync::Mutex<Vec<(WordsReturnedEvent, Vec<String>)>>> {
    let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
    let sink = seen.clone();
    state.broker.add_observer(Arc::new(move |e: &crate::backend::mps::MuxEvent| {
        if e.event == crate::backend::mps::EVENT_AGENT_WORDS_RETURNED {
            sink.lock().unwrap().push((serde_json::from_value(e.data.clone().unwrap()).unwrap(), e.scopes.clone()));
        }
    }));
    seen
}

#[tokio::test]
async fn an_agent_that_changes_panes_takes_what_waited_and_what_was_held_along_once_with_the_files() {
    let state = test_state();
    define_agent(&state);
    let (a, b) = (file('a', "a.txt"), file('b', "b.txt"));
    let held = serde_json::json!([{ "id": "m1", "text": "held", "heldAt": 1, "attachments": [b.clone()] }]);
    let from = block_holding(&state, held);
    let queue = Queue(from.clone(), std::sync::Mutex::new(vec!["first".to_string(), sent_with("look", &[a.clone()], &[])]), Default::default(), Default::default());
    blockcontroller::register_controller(&from, Arc::new(queue));
    state.mstore.input_draft_set("uid-r", "half typed", 1).unwrap();
    let told = told(&state);

    for _ in 0..2 {
        hand_over(&state.mstore, &state.event_bus, &state.broker, "uid-r", &from, "pane-to", take_queued(&from));
    }
    let message = |text: &str, files: Vec<AttachmentRef>, held: bool| ReturnedMessage { text: text.into(), files, held };
    let (stored, saved_at) = state.mstore.input_draft_saved("uid-r").unwrap().unwrap();
    let event = WordsReturnedEvent {
        from_block: from.clone(),
        to_block: "pane-to".into(),
        agent_id: "uid-r".into(),
        messages: vec![message("first", vec![], false), message("look", vec![a.clone()], false), message("held", vec![b.clone()], true)],
        in_draft: true,
        draft_saved_at: Some(saved_at),
        still_held: Vec::new(),
    };
    assert_eq!(*told.lock().unwrap(), [(event, vec![format!("block:{from}"), "block:pane-to".to_string()])]);
    assert_eq!(stored, "half typed\n\nfirst\n\nlook\n\nheld");
    assert_eq!(state.mstore.input_draft_files_take("uid-r").unwrap(), [a, b]);
}

/// A message box that opens during the hand-over reads the draft and is told the words as well: it knows them only when the draft
/// has all of them or none, so they are stored in one write.
#[tokio::test]
async fn what_waited_and_what_was_held_come_into_the_draft_in_one_write() {
    let state = test_state();
    define_agent(&state);
    let writes = "CREATE TABLE draft_writes (text TEXT);
        CREATE TRIGGER t1 AFTER INSERT ON db_agent_input_drafts BEGIN INSERT INTO draft_writes VALUES (NEW.text); END;
        CREATE TRIGGER t2 AFTER UPDATE ON db_agent_input_drafts BEGIN INSERT INTO draft_writes VALUES (NEW.text); END;";
    state.mstore.conn().lock().unwrap().execute_batch(writes).unwrap();
    let long = "x".repeat(INPUT_HISTORY_MAX_TEXT + 1);
    let held = serde_json::json!([{ "id": "m1", "text": long, "heldAt": 1 }, { "id": "m2", "text": "held", "heldAt": 2 }]);
    let from = block_holding(&state, held);
    let queued = ["first", "second"].map(|text| Typed { text: text.into(), ..Default::default() }).to_vec();
    assert_eq!(hand_over(&state.mstore, &state.event_bus, &state.broker, "uid-r", &from, "pane-to", queued), [""; 0]);
    let conn = state.mstore.conn().lock().unwrap();
    let seen: Vec<String> = conn.prepare("SELECT text FROM draft_writes").unwrap().query_map([], |r| r.get(0)).unwrap().map(Result::unwrap).collect();
    assert_eq!(seen, ["first\n\nsecond\n\nheld"]);
}

#[tokio::test]
async fn a_pane_its_agent_has_not_left_keeps_what_it_holds_for_an_outage() {
    let state = test_state();
    define_agent(&state);
    let pane = block_holding(&state, serde_json::json!([{ "id": "m1", "text": "held", "heldAt": 1 }]));
    let told = told(&state);
    hand_over(&state.mstore, &state.event_bus, &state.broker, "uid-r", &pane, &pane, Vec::new());
    assert!(told.lock().unwrap().is_empty());
    assert_eq!(held_input::held_typed(&state.mstore.get::<Block>(&pane).unwrap().unwrap().meta).len(), 1);
}

#[tokio::test]
async fn words_the_draft_cannot_take_are_still_told() {
    let state = test_state();
    let pane = block_holding(&state, serde_json::json!([]));
    let told = told(&state);
    hand_over(&state.mstore, &state.event_bus, &state.broker, "uid-r", &pane, "pane-to", vec![Typed { text: "first".into(), ..Default::default() }]);
    let told = told.lock().unwrap();
    assert_eq!((told.len(), told[0].0.in_draft, told[0].0.messages[0].text.as_str()), (1, false, "first"));
}

#[tokio::test]
async fn a_held_message_the_draft_cannot_take_stays_held_and_is_not_told() {
    let state = test_state();
    define_agent(&state);
    let long = "x".repeat(INPUT_HISTORY_MAX_TEXT + 1);
    let held = serde_json::json!([{ "id": "m1", "text": long, "heldAt": 1 }, { "id": "m2", "text": "short", "heldAt": 2 }]);
    let from = block_holding(&state, held);
    let told = told(&state);
    for _ in 0..2 {
        hand_over(&state.mstore, &state.event_bus, &state.broker, "uid-r", &from, "pane-to", Vec::new());
    }
    let texts = |typed: Vec<Typed>| typed.into_iter().map(|t| t.text).collect::<Vec<_>>();
    assert_eq!(texts(held_input::held_typed(&state.mstore.get::<Block>(&from).unwrap().unwrap().meta)), [long]);
    assert_eq!(state.mstore.input_draft_get("uid-r").unwrap().as_deref(), Some("short"));
    let told = told.lock().unwrap();
    assert_eq!(told.iter().map(|(e, _)| (e.in_draft, e.messages[0].text.as_str(), e.messages.len())).collect::<Vec<_>>(), [(true, "short", 1)]);
}

/// A queued message and one held for an outage say the same, and the draft has no room for the held one.
#[tokio::test]
async fn a_held_message_that_stays_is_not_told_as_the_queued_one_with_its_words() {
    let state = test_state();
    define_agent(&state);
    let words = "x".repeat(INPUT_HISTORY_MAX_TEXT / 2 + 1);
    let from = block_holding(&state, serde_json::json!([{ "id": "m1", "text": words, "heldAt": 1 }]));
    let told = told(&state);
    let queued = Typed { text: words.clone(), ..Default::default() };
    hand_over(&state.mstore, &state.event_bus, &state.broker, "uid-r", &from, "pane-to", vec![queued]);
    assert_eq!(held_input::held_typed(&state.mstore.get::<Block>(&from).unwrap().unwrap().meta).len(), 1);
    let told = told.lock().unwrap();
    assert_eq!(told.iter().flat_map(|(e, _)| e.messages.iter().map(|m| m.held)).collect::<Vec<_>>(), [false]);
}

#[tokio::test]
async fn held_messages_of_an_agent_without_a_draft_stay_held() {
    let state = test_state();
    let from = block_holding(&state, serde_json::json!([{ "id": "m1", "text": "held", "heldAt": 1 }]));
    let told = told(&state);
    hand_over(&state.mstore, &state.event_bus, &state.broker, "uid-r", &from, "pane-to", Vec::new());
    assert!(told.lock().unwrap().is_empty());
    assert_eq!(held_input::held_typed(&state.mstore.get::<Block>(&from).unwrap().unwrap().meta).len(), 1);
}

/// The agent leaves while its pane is sending the message it held: the queue has that send, and the list still has the row. It is
/// one message, also beside a queued one with the same words, and when the move failed. When the draft has no room for it, it
/// stays held, where it is stored, and no box is told of it.
#[tokio::test]
async fn a_held_message_its_pane_was_sending_goes_once_and_is_held_no_more() {
    let words = |long: bool| if long { "x".repeat(INPUT_HISTORY_MAX_TEXT / 2 + 1) } else { "same".to_string() };
    let sent = |text: &str, id: &str| Typed { text: text.into(), held_id: Some(id.into()), ..Default::default() };
    for (long, queued_too, moved) in [(false, false, true), (false, true, true), (true, true, true), (false, true, false)] {
        let (state, text) = (test_state(), words(long));
        define_agent(&state);
        let row = serde_json::json!({ "id": "held-1", "text": text, "heldAt": 1, "unconfirmed": true, "attempt": "1_0" });
        let from = block_holding(&state, serde_json::json!([row]));
        let told = told(&state);
        let mut queued = vec![sent(&text, "held-1")];
        if queued_too {
            queued.insert(0, Typed { text: text.clone(), ..Default::default() });
        }
        let count = queued.len();
        let to = if moved { "pane-to" } else { from.as_str() };
        let stayed = hand_over(&state.mstore, &state.event_bus, &state.broker, "uid-r", &from, to, queued);
        let case = format!("long {long}, queued too {queued_too}, moved {moved}");
        let still_held = held_input::held_typed(&state.mstore.get::<Block>(&from).unwrap().unwrap().meta).len();
        assert_eq!((stayed, still_held), (if long { vec!["held-1".to_string()] } else { vec![] }, usize::from(long)), "{case}");
        let flags: Vec<bool> = told.lock().unwrap().iter().flat_map(|(e, _)| e.messages.iter().map(|m| m.held)).collect();
        let wanted = [(queued_too, false), (!long, true)].into_iter().filter(|(told, _)| *told).map(|(_, held)| held);
        assert_eq!(flags, wanted.collect::<Vec<_>>(), "{case}");
        let draft = state.mstore.input_draft_get("uid-r").unwrap().unwrap();
        assert_eq!(draft.matches(text.as_str()).count(), if long { 1 } else { count }, "{case}");
    }
}

/// The same, but the send comes only after the row went, when the pane had not even stored that it was sending it: it is known,
/// once, also when it was kept while the row went.
#[tokio::test]
async fn a_send_that_comes_after_its_held_message_went_is_known() {
    let state = test_state();
    define_agent(&state);
    let from = block_holding(&state, serde_json::json!([{ "id": "h1", "text": "one", "heldAt": 1 }, { "id": "h2", "text": "two", "heldAt": 1 }]));
    let told = told(&state);
    let give = |queued| hand_over(&state.mstore, &state.event_bus, &state.broker, "uid-r", &from, "pane-to", queued);
    assert!(!went_before_it_came(&from, "h1"));
    give(Vec::new());
    assert!(!went_before_it_came("another pane", "h1"));
    assert_eq!((went_before_it_came(&from, "h1"), went_before_it_came(&from, "h1")), (true, false));
    give(vec![Typed { text: "two".into(), held_id: Some("h2".into()), ..Default::default() }]);
    let texts: Vec<String> = told.lock().unwrap().iter().flat_map(|(e, _)| e.messages.iter().map(|m| m.text.clone())).collect();
    assert_eq!(texts, ["one", "two"]);
}

/// A message the window still held comes back in a quit, whose closes ask no page. One that was sent does not, and in any
/// other close the page puts it away itself, so taking it here would leave it in the box twice.
#[tokio::test]
async fn a_quit_returns_what_the_window_still_held_and_nothing_that_was_sent() {
    use crate::sagas::queued_copy::{forget, keep};
    let state = test_state();
    define_agent(&state);
    define_second_agent(&state);
    let block = block_holding(&state, serde_json::json!([]));
    let typed = |text: &str| Typed { text: text.into(), ..Default::default() };
    keep(&block, "m1", None, typed("sent already"));
    keep(&block, "m2", Some("uid-r".into()), typed("waiting first"));
    keep(&block, "m3", None, typed("waiting second"));
    keep(&block, "m4", Some("uid-before".into()), typed("typed to the agent this pane had before"));
    forget(&block, "m1");
    keep(&block, "m1", None, typed("sent already"));

    assert_eq!(return_waiting_typed(&state, &block).saved, 0, "no quit: the page's to handle");
    let quit = serde_json::json!({ "saved_for": "quit", "saved_at_ms": agentmux_common::time::now_ms() });
    crate::server::service::session_restore::save_last_session_snapshot(&state.mstore, quit);
    assert_eq!(return_waiting_typed(&state, &block).saved, 2);
    assert_eq!(return_waiting_typed(&state, &block).saved, 0);
    assert_eq!(state.mstore.input_draft_get("uid-r").unwrap().as_deref(), Some("waiting first\n\nwaiting second"));
    let before = state.mstore.input_draft_get("uid-before").unwrap();
    assert_eq!(before.as_deref(), Some("typed to the agent this pane had before"), "to its own agent's box");
}

/// The quit ends the turn while the page is still there, and the page sends what it held. Started, that came back twice.
#[tokio::test]
async fn what_a_quit_returned_starts_nothing_when_the_window_still_sends_it() {
    use crate::server::agent_handlers::{input::agent_input, AgentTurnDeps};
    let state = test_state();
    define_agent(&state);
    let block = block_holding(&state, serde_json::json!([]));
    crate::sagas::queued_copy::keep(&block, "late1", None, Typed { text: "queued".into(), ..Default::default() });
    let quit = serde_json::json!({ "saved_for": "quit", "saved_at_ms": agentmux_common::time::now_ms() });
    crate::server::service::session_restore::save_last_session_snapshot(&state.mstore, quit);
    assert_eq!(return_waiting_typed(&state, &block).saved, 1);

    let send = serde_json::json!({ "blockid": block, "message": "queued", "message_id": "late1", "held": true });
    let window = crate::backend::rpc_types::RpcContext::operator_for_tests();
    agent_input(&AgentTurnDeps::from_state(&state), &window, serde_json::from_value(send).unwrap())
        .await
        .expect("srv has it: nothing is started");
}

/// macOS Dock Quit closes no window, so app exit is the only thing that reads the queues. What is held for an outage is not
/// its business: that stays on the block and is sent after the next start.
#[tokio::test]
async fn a_quit_that_closes_no_window_still_returns_what_was_queued() {
    use crate::sagas::agent_teardown::{run, Policy};
    use crate::sagas::queued_copy::{blocks, keep};
    let state = test_state();
    define_agent(&state);
    let block = block_holding(&state, serde_json::json!([{ "id": "h1", "text": "held", "heldAt": 1 }]));
    let left = std::sync::Arc::new(std::sync::Mutex::new(vec!["given, never begun".to_string()]));
    let queue = Queue(block.clone(), std::sync::Mutex::new(vec!["in srv's queue".into()]), left, Default::default());
    blockcontroller::register_controller(&block, std::sync::Arc::new(queue));
    keep(&block, "m1", None, Typed { text: "in the window".into(), ..Default::default() });

    across_app_exit(&state, std::slice::from_ref(&block), async {}).await;
    assert_eq!(state.mstore.input_draft_get("uid-r").unwrap(), None, "no quit: the page still has it");
    assert!(blocks().contains(&block));

    let quit = serde_json::json!({ "saved_for": "quit", "saved_at_ms": agentmux_common::time::now_ms() });
    crate::server::service::session_restore::save_last_session_snapshot(&state.mstore, quit);
    across_app_exit(&state, std::slice::from_ref(&block), async { drop(run(&state, &block, Policy::app_exit()).await) }).await;
    let draft = state.mstore.input_draft_get("uid-r").unwrap();
    assert_eq!(draft.as_deref(), Some("given, never begun\n\nin srv's queue\n\nin the window"));
    assert!(!blocks().contains(&block));
    assert_eq!(held_input::held_typed(&state.mstore.get::<Block>(&block).unwrap().unwrap().meta).len(), 1);
}
