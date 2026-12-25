// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A meta event applied by the persist subscriber and another writer of the same object.

use super::*;

const ROUNDS: usize = 300;

fn store() -> Arc<Store> {
    Arc::new(Store::open_in_memory().expect("in-memory mstore"))
}

/// A pane-setting event and another writer of the same block (a session id, a parked mark) don't write over each other.
#[test]
fn a_block_meta_event_keeps_the_keys_another_writer_sets_meanwhile() {
    let s = store();
    let block_id = uuid::Uuid::new_v4().to_string();
    let mut block = Block {
        oid: block_id.clone(),
        ..Default::default()
    };
    s.insert(&mut block).unwrap();
    let start = Arc::new(std::sync::Barrier::new(2));

    let events = {
        let (s, block_id, start) = (s.clone(), block_id.clone(), start.clone());
        std::thread::spawn(move || {
            start.wait();
            for i in 0..ROUNDS {
                let mut patch = serde_json::Map::new();
                patch.insert(format!("event:{i}"), serde_json::Value::Bool(true));
                apply_block_meta_updated(&s, &block_id, &serde_json::Value::Object(patch)).unwrap();
            }
        })
    };
    let oref = format!("block:{block_id}");
    start.wait();
    for i in 0..ROUNDS {
        let mut update = crate::backend::obj::MetaMapType::new();
        update.insert(format!("direct:{i}"), serde_json::Value::Bool(true));
        crate::backend::wcore::object_meta::update_object_meta(&s, &oref, &update).unwrap();
    }
    events.join().unwrap();

    let meta = s.must_get::<Block>(&block_id).unwrap().meta;
    let lost: Vec<String> = (0..ROUNDS)
        .flat_map(|i| [format!("event:{i}"), format!("direct:{i}")])
        .filter(|key| !meta.contains_key(key))
        .collect();
    assert!(lost.is_empty(), "keys written over: {lost:?}");
}

/// An event that sets a field of an object (here a tab's name) doesn't write over the meta another writer sets meanwhile.
#[test]
fn a_rename_event_keeps_the_meta_another_writer_sets_meanwhile() {
    let s = store();
    let tab_id = uuid::Uuid::new_v4().to_string();
    let mut tab = Tab {
        oid: tab_id.clone(),
        ..Default::default()
    };
    s.insert(&mut tab).unwrap();
    let start = Arc::new(std::sync::Barrier::new(2));

    let events = {
        let (s, tab_id, start) = (s.clone(), tab_id.clone(), start.clone());
        std::thread::spawn(move || {
            start.wait();
            for i in 0..ROUNDS {
                apply_tab_renamed(&s, &tab_id, &format!("name {i}")).unwrap();
            }
        })
    };
    let oref = format!("tab:{tab_id}");
    start.wait();
    for i in 0..ROUNDS {
        let mut update = crate::backend::obj::MetaMapType::new();
        update.insert(format!("direct:{i}"), serde_json::Value::Bool(true));
        crate::backend::wcore::object_meta::update_object_meta(&s, &oref, &update).unwrap();
    }
    events.join().unwrap();

    let tab = s.must_get::<Tab>(&tab_id).unwrap();
    let lost = (0..ROUNDS)
        .filter(|i| !tab.meta.contains_key(&format!("direct:{i}")))
        .count();
    assert_eq!(lost, 0, "meta keys written over by a rename");
    assert_eq!(
        tab.name,
        format!("name {}", ROUNDS - 1),
        "the last rename stands"
    );
}
