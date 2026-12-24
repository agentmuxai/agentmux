// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use serde_json::{json, Value};

use super::person_text::{HELD_INPUT, PROVEN, RETRIED_TURN};
use super::store::Store;
use crate::backend::obj::{Block, MetaMapType};

fn store() -> Store {
    Store::open_in_memory().unwrap()
}

fn held(text: &str) -> Value {
    json!({ "agentId": "ag", "messages": [{ "id": "m1", "text": text, "heldAt": 1 }] })
}

fn block(store: &Store, meta: Value) -> String {
    let meta: MetaMapType = serde_json::from_value(meta).unwrap();
    let mut block = Block { oid: uuid::Uuid::new_v4().to_string(), meta, ..Default::default() };
    store.insert(&mut block).unwrap();
    block.oid
}

fn meta_of(store: &Store, id: &str) -> MetaMapType {
    store.get::<Block>(id).unwrap().unwrap().meta
}

#[test]
fn a_new_block_has_none_of_the_persons_text_whatever_it_was_made_with() {
    let s = store();
    let id = block(&s, json!({ "view": "agent", HELD_INPUT: held("a"), RETRIED_TURN: { "agentId": "ag", "text": "b" } }));
    let meta = meta_of(&s, &id);
    assert!(!meta.contains_key(HELD_INPUT) && !meta.contains_key(RETRIED_TURN), "{meta:?}");
    assert_eq!(meta.get("view"), Some(&json!("agent")), "the rest is written");
}

#[test]
fn an_ordinary_write_of_a_block_neither_sets_changes_nor_removes_it() {
    let s = store();
    let id = block(&s, json!({ "view": "agent" }));
    let mut b = s.get::<Block>(&id).unwrap().unwrap();
    b.meta.insert(HELD_INPUT.into(), held("not theirs"));
    s.update(&mut b).unwrap();
    assert!(!meta_of(&s, &id).contains_key(HELD_INPUT), "not set");

    s.set_person_text(&id, HELD_INPUT, Some(held("theirs"))).unwrap();
    let mut b = s.get::<Block>(&id).unwrap().unwrap();
    b.meta.insert(HELD_INPUT.into(), held("not theirs"));
    b.meta.insert("frame:title".into(), json!("t"));
    s.update(&mut b).unwrap();
    assert_eq!(meta_of(&s, &id)[HELD_INPUT]["messages"][0]["text"], "theirs", "not changed");
    assert_eq!(meta_of(&s, &id)["frame:title"], "t");

    s.with_tx(|tx| {
        let mut b = tx.must_get::<Block>(&id)?;
        b.meta.remove(HELD_INPUT);
        tx.update(&mut b)
    })
    .unwrap();
    assert!(meta_of(&s, &id).contains_key(HELD_INPUT), "not removed");

    let mut row = s.get_raw("block", &id).unwrap().unwrap();
    row["meta"][HELD_INPUT] = held("not theirs");
    s.update_raw("block", &id, &row).unwrap();
    assert_eq!(meta_of(&s, &id)[HELD_INPUT]["messages"][0]["text"], "theirs", "nor by a raw row");
}

#[test]
fn what_the_person_set_is_marked_and_can_be_removed_the_same_way() {
    let s = store();
    let id = block(&s, json!({ "view": "agent" }));
    s.set_person_text(&id, HELD_INPUT, Some(held("a"))).unwrap();
    assert_eq!(meta_of(&s, &id)[HELD_INPUT][PROVEN], true);
    s.set_person_text(&id, HELD_INPUT, None).unwrap();
    assert!(!meta_of(&s, &id).contains_key(HELD_INPUT));
}

#[test]
fn what_was_stored_without_the_mark_may_have_gone_once_and_marked_values_are_left_alone() {
    let s = store();
    assert_eq!(s.quarantine_person_text().unwrap(), 0, "the first pass, with nothing stored");
    let old = block(&s, json!({ "view": "agent" }));
    let new = block(&s, json!({ "view": "agent" }));
    s.set_person_text(&new, HELD_INPUT, Some(held("new"))).unwrap();
    // As a build before the mark stored it.
    s.with_tx(|tx| {
        let mut b = tx.must_get::<Block>(&old)?;
        b.meta.insert(HELD_INPUT.into(), held("old"));
        b.meta.insert(RETRIED_TURN.into(), json!({ "agentId": "ag", "text": "t", "at": 1, "auto": false, "state": "sent" }));
        tx.update_person_text(&mut b)
    })
    .unwrap();
    assert_eq!(s.quarantine_person_text().unwrap(), 1);
    let meta = meta_of(&s, &old);
    assert_eq!(meta[HELD_INPUT]["messages"][0]["unconfirmed"], true);
    assert_eq!(meta[HELD_INPUT]["messages"][0]["text"], "old", "it is kept");
    assert_eq!(meta[RETRIED_TURN]["state"], "unknown");
    assert!(meta_of(&s, &new)[HELD_INPUT]["messages"][0].get("unconfirmed").is_none());
    assert_eq!(s.quarantine_person_text().unwrap(), 0, "once");
}

/// As a build before the first pass left it: `value` in the row, with whatever mark it carries.
fn stored_before(store: &Store, id: &str, value: Value) {
    store
        .with_tx(|tx| {
            let mut b = tx.must_get::<Block>(id)?;
            b.meta.insert(HELD_INPUT.into(), value.clone());
            tx.update_person_text(&mut b)
        })
        .unwrap();
}

#[test]
fn the_first_pass_takes_no_stored_mark_on_trust_and_the_next_leaves_the_persons_alone() {
    let s = store();
    let old = block(&s, json!({ "view": "agent" }));
    let mut marked = held("old");
    marked[PROVEN] = json!(true);
    stored_before(&s, &old, marked);
    assert_eq!(s.quarantine_person_text().unwrap(), 1);
    assert_eq!(meta_of(&s, &old)[HELD_INPUT]["messages"][0]["unconfirmed"], true);

    let new = block(&s, json!({ "view": "agent" }));
    s.set_person_text(&new, HELD_INPUT, Some(held("new"))).unwrap();
    assert_eq!(s.quarantine_person_text().unwrap(), 0, "the next start");
    assert!(meta_of(&s, &new)[HELD_INPUT]["messages"][0].get("unconfirmed").is_none());
}

#[test]
fn a_block_that_cannot_be_read_does_not_stop_the_others_being_marked() {
    let s = store();
    let unreadable = |oid: &str| {
        let conn = s.conn.lock().unwrap();
        conn.execute("INSERT INTO db_block (oid, version, data) VALUES (?1, 1, x'6e6f')", [oid]).unwrap();
    };
    unreadable("0-unreadable");
    let old = block(&s, json!({ "view": "agent" }));
    stored_before(&s, &old, held("old"));
    unreadable("z-unreadable");
    assert_eq!(s.quarantine_person_text().unwrap(), 1);
    assert_eq!(meta_of(&s, &old)[HELD_INPUT]["messages"][0]["unconfirmed"], true);
}
