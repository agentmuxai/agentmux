// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use std::collections::HashMap;

use serde_json::json;

use crate::backend::storage::drone_store::DroneStore;
use crate::backend::storage::drone_types::{BlockState, DroneRun};
use crate::backend::storage::store::Store;

const DAY_MS: i64 = 24 * 3_600_000;
const NOW: i64 = 100 * DAY_MS;
const SECRET: &str = "token ghp_made_up in a build log";

fn run(store: &Store, id: &str, status: &str, ended_at: i64) {
    let block = BlockState {
        status: "done".to_string(),
        output: Some(json!({ "log": SECRET })),
        error: None,
        started_at: Some(1),
        completed_at: Some(2),
    };
    let row = DroneRun {
        id: id.to_string(),
        drone_id: "d1".to_string(),
        status: status.to_string(),
        started_at: 1,
        ended_at,
        block_states: HashMap::from([("fetch".to_string(), block)]),
        output: SECRET.to_string(),
        error: String::new(),
    };
    store.drone_run_insert(&row).unwrap();
    store
        .drone_checkpoint_put(id, 0, "full", SECRET.as_bytes(), 1)
        .unwrap();
    store
        .drone_checkpoint_put(id, 1, "diff", SECRET.as_bytes(), 2)
        .unwrap();
}

/// Everything the store holds for the run, as text.
fn held(store: &Store, id: &str) -> String {
    let row = store.drone_run_get(id).unwrap().unwrap();
    let checkpoints: Vec<String> = store
        .drone_checkpoints_for(id)
        .unwrap()
        .iter()
        .map(|c| String::from_utf8_lossy(&c.body).into_owned())
        .collect();
    format!(
        "{}\n{}\n{}",
        row.output,
        serde_json::to_string(&row.block_states).unwrap(),
        checkpoints.join("\n")
    )
}

#[test]
fn a_run_that_ended_31_days_ago_loses_what_it_read_and_keeps_its_hash_and_size() {
    let store = Store::open_in_memory().unwrap();
    for (id, status) in [
        ("done", "done"),
        ("failed", "failed"),
        ("cancelled", "cancelled"),
    ] {
        run(&store, id, status, NOW - 31 * DAY_MS);
    }
    run(&store, "recent", "done", NOW - 29 * DAY_MS);

    assert_eq!(store.drone_run_bodies_drop(NOW - 30 * DAY_MS).unwrap(), 3);

    for id in ["done", "failed", "cancelled"] {
        let left = held(&store, id);
        assert!(!left.contains("ghp_made_up"), "{id}: {left}");
        let row = store.drone_run_get(id).unwrap().unwrap();
        // The hash and size of the text that was there, and the step's outcome, stay.
        assert!(
            row.output.contains(&format!("{} bytes", SECRET.len()))
                && row.output.contains("sha256 "),
            "{}",
            row.output
        );
        assert_eq!(row.block_states["fetch"].status, "done");
        let rows = store.drone_checkpoints_for(id).unwrap();
        assert_eq!(
            rows.iter()
                .map(|c| (c.step, c.kind.as_str()))
                .collect::<Vec<_>>(),
            vec![(0, "dropped"), (1, "dropped")]
        );
    }
    assert!(
        held(&store, "recent").contains("ghp_made_up"),
        "29 days old keeps its bodies"
    );

    let once = held(&store, "done");
    assert_eq!(
        store.drone_run_bodies_drop(NOW - 30 * DAY_MS).unwrap(),
        0,
        "a second sweep finds nothing"
    );
    assert_eq!(
        held(&store, "done"),
        once,
        "and leaves the hashes as they were"
    );
}

#[test]
fn a_run_that_has_not_ended_is_never_touched_however_old() {
    let store = Store::open_in_memory().unwrap();
    for status in ["running", "waiting", "needs_attention"] {
        // A row can carry an end time and still be one that goes on.
        run(&store, status, status, 1);
        run(&store, &format!("{status}-open"), status, 0);
    }
    assert_eq!(store.drone_run_bodies_drop(NOW).unwrap(), 0);
    for status in [
        "running",
        "waiting",
        "needs_attention",
        "running-open",
        "waiting-open",
        "needs_attention-open",
    ] {
        assert!(held(&store, status).contains("ghp_made_up"), "{status}");
    }
}
