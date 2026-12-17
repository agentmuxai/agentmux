// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::backend::storage::pollination_offers::{intent, kind, state as ostate, NewOffer, Outcome, Placed};

const NOW: i64 = 1_800_000_000_000;

fn add_agent(state: &AppState, id: &str, name: &str) {
    let mut def = crate::backend::storage::agents::test_agent_def(id, name, "claude", "host", 0, "");
    state.mstore.agent_def_insert(&mut def).unwrap();
}

fn place(state: &AppState, source: &str, receiver: &str, note: &str, at: i64) -> String {
    let text = format!("---\nname: {note}\ndescription: about {note}\nmetadata:\n  type: project\n---\nA fact about {note}.\n");
    let n = NewOffer {
        source_agent: source,
        receiver_agent: receiver,
        source_note: note,
        source_version: "v1",
        text: &text,
        kind: kind::FACT,
        intent: intent::HAND_OVER,
        reason: "their area",
        source_dream_id: "sp1",
        source_op_id: "",
        now_ms: at,
    };
    match state.id_store.offer_place(&n).unwrap() {
        Placed::Placed(o) => o.id,
        Placed::Refused(why) => panic!("refused: {why}"),
    }
}

#[tokio::test]
async fn offers_come_newest_first_with_the_names_of_both_agents_and_what_became_of_them() {
    let state = crate::server::tests::test_state();
    add_agent(&state, "src", "Korp");
    add_agent(&state, "rcv", "Rafe");
    let first = place(&state, "src", "rcv", "cache", NOW);
    let second = place(&state, "src", "rcv", "build", NOW + 1000);
    let outcome = Outcome { receiver_dream_id: "d1", receiver_op_id: "d1-op0", receipt: "cache-kept.md:abc", ..Default::default() };
    assert!(state.id_store.offer_move(&first, ostate::ACCEPTED, &outcome, NOW + 2000).unwrap());
    let v = offers(&state, None).unwrap();
    let rows = v["offers"].as_array().unwrap();
    assert_eq!(rows.iter().map(|r| r["id"].as_str().unwrap()).collect::<Vec<_>>(), [second.as_str(), first.as_str()]);
    let kept = &rows[1];
    assert_eq!((kept["source_name"].as_str(), kept["receiver_name"].as_str()), (Some("Korp"), Some("Rafe")));
    assert_eq!((kept["state"].as_str(), kept["intent"].as_str(), kept["source_note"].as_str()), (Some("accepted"), Some("hand_over"), Some("cache")));
    assert_eq!((kept["receiver_dream_id"].as_str(), kept["receiver_op_id"].as_str(), kept["receipt"].as_str()), (Some("d1"), Some("d1-op0"), Some("cache-kept.md:abc")));
    assert_eq!((rows[0]["state"].as_str(), rows[0]["receipt"].as_str()), (Some("offered"), Some("")));
}

#[tokio::test]
async fn an_agent_that_is_gone_is_shown_by_its_id_and_the_limit_is_kept_in_range() {
    let state = crate::server::tests::test_state();
    add_agent(&state, "rcv", "Rafe");
    place(&state, "gone", "rcv", "cache", NOW);
    place(&state, "gone", "rcv", "build", NOW + 1);
    let v = offers(&state, Some(1)).unwrap();
    let rows = v["offers"].as_array().unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["source_name"].as_str(), Some("gone"));
    assert_eq!(offers(&state, Some(0)).unwrap()["offers"].as_array().unwrap().len(), 1, "a limit of none still reads one");
    assert_eq!(offers(&state, Some(9999)).unwrap()["offers"].as_array().unwrap().len(), 2);
}

#[tokio::test]
async fn nothing_offered_is_an_empty_list() {
    let state = crate::server::tests::test_state();
    assert_eq!(offers(&state, None).unwrap()["offers"].as_array().unwrap().len(), 0);
}
