// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use std::collections::HashMap;

use serde_json::json;

use crate::backend::storage::drone_store::DroneStore;
use crate::backend::storage::drone_types::{BlockState, DroneRun};
use crate::backend::storage::store::Store;

const DAY_MS: i64 = 24 * 3_600_000;
/// 2027-01-15, past [`super::EARLIEST_MS`] by a long way.
const NOW: i64 = 1_800_000_000_000;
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
        // The run started just before it ended; one with no end time yet started 40 days ago.
        started_at: if ended_at > 1 { ended_at - 1_000 } else { NOW - 40 * DAY_MS },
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

/// Sets one run's `error`, its step's error, and the cost its step's output names.
fn failed_with_cost(store: &Store, id: &str) {
    let mut row = store.drone_run_get(id).unwrap().unwrap();
    row.error = format!("fetch failed: {SECRET}");
    let step = row.block_states.get_mut("fetch").unwrap();
    step.error = Some(format!("exit 1: {SECRET}"));
    step.output = Some(json!({ "cost_usd": 0.25, "text": SECRET }));
    store.drone_run_update(&row).unwrap();
}

#[test]
fn an_interrupted_run_is_swept_like_any_that_ended() {
    let store = Store::open_in_memory().unwrap();
    run(&store, "cut-off", "interrupted", NOW - 31 * DAY_MS);
    assert_eq!(store.drone_run_bodies_drop(NOW - 30 * DAY_MS).unwrap(), 1);
    assert!(!held(&store, "cut-off").contains("ghp_made_up"));
}

#[test]
fn errors_go_the_way_of_output_and_a_steps_cost_stays() {
    let store = Store::open_in_memory().unwrap();
    run(&store, "r", "failed", NOW - 31 * DAY_MS);
    failed_with_cost(&store, "r");

    assert_eq!(store.drone_run_bodies_drop(NOW - 30 * DAY_MS).unwrap(), 1);

    let row = store.drone_run_get("r").unwrap().unwrap();
    let step = &row.block_states["fetch"];
    for text in [&row.error, step.error.as_ref().unwrap()] {
        assert!(text.contains("sha256 ") && !text.contains("ghp_made_up"), "{text}");
    }
    let output = step.output.as_ref().unwrap();
    assert_eq!(output["cost_usd"], json!(0.25));
    assert!(!output.to_string().contains("ghp_made_up"), "{output}");
    assert_eq!(store.drone_run_bodies_drop(NOW).unwrap(), 0, "what is left is left as it is");
}

#[test]
fn an_output_that_only_looks_swept_beside_a_cost_is_still_replaced() {
    let store = Store::open_in_memory().unwrap();
    run(&store, "r", "done", NOW - 31 * DAY_MS);
    let mut row = store.drone_run_get("r").unwrap().unwrap();
    row.block_states.get_mut("fetch").unwrap().output = Some(json!({ "cost_usd": 1, "removed": SECRET }));
    store.drone_run_update(&row).unwrap();
    store.drone_run_bodies_drop(NOW - 30 * DAY_MS).unwrap();
    assert!(!held(&store, "r").contains("ghp_made_up"));
}

/// A run whose first checkpoint says it replays `source`.
fn replay_of(store: &Store, id: &str, source: &str, real: bool, status: &str) {
    let row = DroneRun {
        id: id.to_string(),
        drone_id: "d1".to_string(),
        status: status.to_string(),
        started_at: NOW - DAY_MS,
        ended_at: 0,
        block_states: HashMap::new(),
        output: String::new(),
        error: String::new(),
    };
    store.drone_run_insert(&row).unwrap();
    let first = json!({ "fork": { "run_id": source, "step": 0, "real": real } }).to_string();
    store.drone_checkpoint_put(id, 0, "full", first.as_bytes(), 1).unwrap();
}

#[test]
fn a_run_that_an_unended_replay_reads_from_is_kept_until_the_replay_ends() {
    let store = Store::open_in_memory().unwrap();
    run(&store, "source", "done", NOW - 31 * DAY_MS);
    run(&store, "redone", "done", NOW - 31 * DAY_MS);
    replay_of(&store, "stubbed", "source", false, "waiting");
    // One that runs its blocks for real reads nothing back from its source.
    replay_of(&store, "real", "redone", true, "waiting");

    assert_eq!(store.drone_run_bodies_drop(NOW - 30 * DAY_MS).unwrap(), 1);
    assert!(held(&store, "source").contains("ghp_made_up"));
    assert!(!held(&store, "redone").contains("ghp_made_up"));

    let mut ended = store.drone_run_get("stubbed").unwrap().unwrap();
    ended.status = "done".to_string();
    ended.ended_at = NOW;
    store.drone_run_update(&ended).unwrap();
    assert_eq!(store.drone_run_bodies_drop(NOW - 30 * DAY_MS).unwrap(), 1);
    assert!(!held(&store, "source").contains("ghp_made_up"));
}

#[test]
fn a_missing_or_early_end_time_is_aged_by_the_start() {
    let store = Store::open_in_memory().unwrap();
    // `run` starts these 40 days ago.
    run(&store, "no-end", "cancelled", 0);
    run(&store, "end-behind", "done", 1);
    assert_eq!(store.drone_run_bodies_drop(NOW - 30 * DAY_MS).unwrap(), 2);
}

#[test]
fn a_run_stamped_by_a_clock_far_behind_keeps_its_bodies() {
    let store = Store::open_in_memory().unwrap();
    // Inserted with its 1970 times: `drone_run_update` does not write a run's start.
    run(&store, "r", "done", 2_000);
    let row = store.drone_run_get("r").unwrap().unwrap();
    assert_eq!((row.started_at, row.ended_at), (1_000, 2_000));
    assert_eq!(store.drone_run_bodies_drop(NOW).unwrap(), 0);
}

#[test]
fn a_clock_far_ahead_removes_nothing_until_it_has_read_so_for_a_day() {
    let store = Store::open_in_memory().unwrap();
    run(&store, "r", "done", NOW - 2 * DAY_MS);
    assert_eq!(store.drone_run_bodies_sweep(NOW).unwrap(), Some(0));

    let wrong = NOW + 400 * DAY_MS;
    assert_eq!(store.drone_run_bodies_sweep(wrong).unwrap(), None);
    assert_eq!(store.drone_run_bodies_sweep(wrong + DAY_MS / 24).unwrap(), None, "a restart an hour later");
    // Put right again: believed at once, and the recent run is still whole.
    assert_eq!(store.drone_run_bodies_sweep(NOW + DAY_MS).unwrap(), Some(0));
    assert!(held(&store, "r").contains("ghp_made_up"));

    // Off for two months: the same reading a day later is believed.
    let later = NOW + 60 * DAY_MS;
    assert_eq!(store.drone_run_bodies_sweep(later).unwrap(), None);
    assert_eq!(store.drone_run_bodies_sweep(later + DAY_MS).unwrap(), Some(1));
}

#[test]
fn the_first_sweep_checks_the_clock_against_the_newest_run() {
    let store = Store::open_in_memory().unwrap();
    run(&store, "r", "done", NOW);
    assert_eq!(store.drone_run_bodies_sweep(NOW + 400 * DAY_MS).unwrap(), None);
    assert!(held(&store, "r").contains("ghp_made_up"));
}
