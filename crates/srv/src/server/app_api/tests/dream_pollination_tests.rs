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

fn proposed(title: &str) -> crate::backend::memory::pollination_global::Proposed {
    crate::backend::memory::pollination_global::Proposed {
        title: title.into(),
        text: format!("# {title}\n\nDo it first."),
        reason: "it cost an hour".into(),
        source: "s1".into(),
        quote: "a quote from the session".into(),
    }
}

#[tokio::test]
async fn the_entries_a_lessons_pass_proposed_for_global_memory_are_listed_with_how_they_stand() {
    let state = crate::server::tests::test_state();
    assert_eq!(offers(&state, None).unwrap()["proposals"].as_array().unwrap().len(), 0);
    crate::backend::memory::pollination_global::record(&state.id_store, "p1", "agent-a", &[proposed("Ask before a lab"), proposed("Run the gates")], NOW);
    crate::backend::memory::pollination_global::record(&state.id_store, "p2", "agent-a", &[proposed("Name agents by nickname")], NOW + 1000);
    // A Global dream that is not a proposal (a tidy pass: a rewrite, no routed file) is not listed.
    let other = crate::backend::storage::dreams::Dream::queued("g9", memory_kind::GLOBAL, "", trigger::LESSONS, NOW + 2000);
    state.id_store.dream_insert(&other).unwrap();
    let v = offers(&state, None).unwrap();
    let rows = v["proposals"].as_array().unwrap();
    assert_eq!(rows.len(), 3);
    assert_eq!(rows[0]["title"].as_str(), Some("Name agents by nickname"), "newest first");
    assert_eq!((rows[0]["dream_id"].as_str(), rows[0]["state"].as_str()), (Some("p2-global"), Some("ready")));
    assert_eq!(rows[0]["text"].as_str(), Some("# Name agents by nickname\n\nDo it first."));
    assert!(rows[0]["reason"].as_str().unwrap().contains("it cost an hour"));
    assert_eq!(rows[1]["op_id"].as_str(), Some("p1-global-op0"));
    assert_eq!(rows[2]["title"].as_str(), Some("Run the gates"));
    assert_eq!(offers(&state, Some(1)).unwrap()["proposals"].as_array().unwrap().len(), 1, "the limit holds");
}

#[tokio::test]
async fn a_waiting_proposal_is_not_hidden_by_newer_global_dreams_that_are_not_proposals() {
    let state = crate::server::tests::test_state();
    crate::backend::memory::pollination_global::record(&state.id_store, "p1", "agent-a", &[proposed("Ask before a lab")], NOW);
    // More non-proposal Global dreams than one read used to fetch: the proposal still shows.
    for i in 0..=MAX_OFFERS {
        let other = crate::backend::storage::dreams::Dream::queued(
            &format!("t{i}"),
            memory_kind::GLOBAL,
            "",
            trigger::NIGHTLY,
            NOW + 1000 + i as i64,
        );
        state.id_store.dream_insert(&other).unwrap();
    }
    let v = offers(&state, None).unwrap();
    let rows = v["proposals"].as_array().unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["title"].as_str(), Some("Ask before a lab"));
    assert_eq!(rows[0]["dream_id"].as_str(), Some("p1-global"));
}
