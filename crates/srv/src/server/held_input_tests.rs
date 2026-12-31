// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::backend::agent_state::test_support::register_stub;
use crate::backend::blockcontroller::{BLOCK_CONTROLLER_PERSISTENT, STATUS_DONE, STATUS_RUNNING};
use crate::backend::obj::MetaMapType;

fn meta(held: Value, parked: bool) -> MetaMapType {
    let mut m = MetaMapType::new();
    m.insert("agentId".into(), json!("ag"));
    m.insert(HELD_INPUT_META_KEY.into(), held);
    if parked {
        m.insert(PARKED_META_KEY.into(), json!(true));
    }
    m
}

fn held(messages: Value) -> Value {
    json!({ "agentId": "ag", "messages": messages, "proven": true })
}

fn msg(id: &str) -> Value {
    json!({ "id": id, "text": format!("text {id}"), "heldAt": 1 })
}

fn block_with(store: &Store, mut meta: MetaMapType) -> String {
    // The held list is stored as the person's window stores it: an ordinary insert has none of it.
    let held = meta.remove(HELD_INPUT_META_KEY);
    let mut block = Block::default();
    block.oid = uuid::Uuid::new_v4().to_string();
    block.meta = meta;
    store.insert(&mut block).unwrap();
    if let Some(held) = held {
        store.set_person_text(&block.oid, HELD_INPUT_META_KEY, Some(held)).unwrap();
    }
    block.oid
}

fn read(store: &Store, id: &str) -> Block {
    store.get::<Block>(id).unwrap().unwrap()
}

#[test]
fn the_oldest_message_goes_unless_it_may_have_gone_already() {
    let m = meta(held(json!([msg("a"), msg("b")])), true);
    assert_eq!(sendable(&m).unwrap()["id"], "a");
    let mut maybe_gone = msg("a");
    maybe_gone["unconfirmed"] = json!(true);
    let m = meta(held(json!([maybe_gone, msg("b")])), true);
    assert!(sendable(&m).is_none(), "the operator decides on one that may have gone, and on everything after it");
}

#[test]
fn only_messages_typed_to_this_blocks_agent_are_sent() {
    let mut m = meta(json!({ "agentId": "someone-else", "messages": [msg("a")], "proven": true }), true);
    assert!(sendable(&m).is_none(), "a pane switched to another agent never sends them there");
    m.insert("agentId".into(), json!("someone-else"));
    assert!(sendable(&m).is_some());
    m.insert(HELD_INPUT_META_KEY.into(), json!({ "agentId": "someone-else", "messages": [msg("a")] }));
    assert!(sendable(&m).is_none(), "nor one stored without the mark of the person's window");
    assert!(sendable(&meta(held(json!([])), true)).is_none());
    assert!(sendable(&MetaMapType::new()).is_none());
}

fn with_failure(mut meta: MetaMapType, failure: Value) -> MetaMapType {
    meta.insert("agent:last_failure".into(), failure);
    meta
}

/// Spec D1: text typed for a parked agent that is out of quota until a known reset, or signed out, stays
/// held until it can work; one whose reset is not known is sent it, and so is a healthy one.
#[test]
fn a_parked_agent_that_is_limited_or_signed_out_keeps_its_held_message() {
    let store = Store::open_in_memory().unwrap();
    let net = crate::connectivity::status();
    let now = agentmux_common::time::now_ms_u64();
    let decide_for = |meta: MetaMapType| {
        let id = block_with(&store, meta);
        // Its CLI runs, between turns: what a failure is read against.
        register_stub(&id, BLOCK_CONTROLLER_PERSISTENT, STATUS_RUNNING, false);
        let decision = held_input_decision(&store, &read(&store, &id), &net, now);
        crate::backend::blockcontroller::delete_controller(&id);
        decision
    };
    let failure = |code: &str, resets: Option<u64>| {
        let mut f = json!({ "code": code, "title": "t", "detail": "", "retryable": false });
        if let Some(r) = resets {
            f["resetsAtMs"] = json!(r);
        }
        f
    };
    let parked = || meta(held(json!([msg("a")])), true);

    let reset = now + 3_600_000;
    assert_eq!(
        decide_for(with_failure(parked(), failure("usage_limit", Some(reset)))),
        Decision::Wait { reason: crate::backend::agent_availability::WaitReason::UsageLimit, until_ms: Some(reset) },
        "out of quota until a known reset"
    );
    assert_eq!(
        decide_for(with_failure(parked(), failure("auth", None))),
        Decision::Wait { reason: crate::backend::agent_availability::WaitReason::NeedsLogin, until_ms: None },
        "signed out"
    );
    assert_eq!(decide_for(with_failure(parked(), failure("usage_limit", None))), Decision::Deliver, "a limit with no known reset is tried");
    assert_eq!(decide_for(parked()), Decision::Deliver, "a healthy agent");

    // Its CLI exited and the controller is still there: the text restarts it, as it did before this gate.
    let id = block_with(&store, parked());
    register_stub(&id, BLOCK_CONTROLLER_PERSISTENT, STATUS_DONE, false);
    let exited = held_input_decision(&store, &read(&store, &id), &net, now);
    crate::backend::blockcontroller::delete_controller(&id);
    assert_eq!(exited, Decision::Deliver, "an exited process under a controller");
    assert_eq!(
        decide_for(with_failure(parked(), failure("usage_limit", Some(now - 1_000)))),
        Decision::Deliver,
        "the reset has passed"
    );
}

#[test]
fn a_claim_marks_the_message_and_only_while_the_block_is_parked() {
    let store = Store::open_in_memory().unwrap();
    let id = block_with(&store, meta(held(json!([msg("a"), msg("b")])), true));
    assert!(claim(&store, &id, "a", "srv_1").unwrap());
    let first = read(&store, &id).meta[HELD_INPUT_META_KEY]["messages"][0].clone();
    assert_eq!((first["unconfirmed"].clone(), first["attempt"].clone()), (json!(true), json!("srv_1")));
    assert!(!claim(&store, &id, "a", "srv_2").unwrap(), "claimed once");

    // A pane attached in between: the parked mark is gone, so nothing is claimed.
    let attached = block_with(&store, meta(held(json!([msg("a")])), false));
    assert!(!claim(&store, &attached, "a", "srv_1").unwrap());
    assert!(read(&store, &attached).meta[HELD_INPUT_META_KEY]["messages"][0].get("unconfirmed").is_none());

    // Only the first message, and only the one asked for.
    let two = block_with(&store, meta(held(json!([msg("a"), msg("b")])), true));
    assert!(!claim(&store, &two, "b", "srv_1").unwrap());
}

#[test]
fn an_accepted_message_leaves_the_list_and_an_empty_list_leaves_the_meta() {
    let store = Store::open_in_memory().unwrap();
    let id = block_with(&store, meta(held(json!([msg("a"), msg("b")])), true));
    assert!(settle(&store, &id, "a").unwrap());
    assert_eq!(read(&store, &id).meta[HELD_INPUT_META_KEY]["messages"].as_array().unwrap().len(), 1);
    assert!(settle(&store, &id, "b").unwrap());
    assert!(read(&store, &id).meta.get(HELD_INPUT_META_KEY).is_none());
    assert!(!settle(&store, &id, "b").unwrap(), "settled once");
}

/// A stopped agent has no controller (a stop deletes it): its held message is left as it is, unmarked,
/// until a start registers one.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stopped_agents_message_waits_untouched_for_its_start() {
    let state = crate::server::tests::test_state();
    let id = block_with(&state.mstore, meta(held(json!([msg("a")])), true));
    deliver_next(&state, &id).await;
    assert_eq!(read(&state.mstore, &id).meta[HELD_INPUT_META_KEY], held(json!([msg("a")])));
}

#[test]
fn a_send_that_failed_is_held_again_but_a_later_send_is_left_alone() {
    let store = Store::open_in_memory().unwrap();
    let id = block_with(&store, meta(held(json!([msg("a")])), true));
    claim(&store, &id, "a", "srv_1").unwrap();
    assert!(!release(&store, &id, "a", "srv_other").unwrap(), "another attempt's mark is not ours to clear");
    assert!(release(&store, &id, "a", "srv_1").unwrap());
    assert_eq!(read(&store, &id).meta[HELD_INPUT_META_KEY]["messages"][0]["unconfirmed"], json!(false));
}

#[test]
fn shut_down_reads_the_texts_held_for_this_blocks_agent() {
    let m = meta(held(json!([msg("a"), msg("b")])), false);
    assert_eq!(held_typed(&m), ["a", "b"].map(|id| Typed { text: format!("text {id}"), held_id: Some(id.into()), ..Default::default() }));
    assert!(held_typed(&MetaMapType::new()).is_empty());
}

/// The same words held twice: the one that went is taken off, not the first that reads like it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn of_two_held_with_the_same_words_the_one_that_went_is_taken_off() {
    let state = crate::server::tests::test_state();
    let again = json!({ "id": "b", "text": "text a", "heldAt": 2 });
    let id = block_with(&state.mstore, meta(held(json!([msg("a"), again])), false));
    let both = held_typed(&read(&state.mstore, &id).meta);
    let taken = take_held(&state.mstore, &state.event_bus, &id, both, |message| message.held_id.as_deref() == Some("b"));
    assert_eq!(taken.len(), 1);
    assert_eq!(read(&state.mstore, &id).meta[HELD_INPUT_META_KEY]["messages"], json!([msg("a")]));
}
