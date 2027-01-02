// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The metrics view's answer and the folder reading and day arithmetic under it.

use super::*;
use crate::backend::storage::agents::test_agent_def;
use crate::server::tests::test_state;

const NOW: i64 = 1_800_000_000_000;

fn snap(agent: &str, day: i64, notes: i64, taken_at_ms: i64) -> Snapshot {
    Snapshot { agent_id: agent.into(), day, notes, taken_at_ms, ..Default::default() }
}

#[test]
fn the_notes_of_a_folder_are_its_md_files_with_their_text_and_time() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("a.md"), "first note").unwrap();
    std::fs::write(dir.path().join("MEMORY.md"), "- [a](a.md)").unwrap();
    std::fs::write(dir.path().join("b.txt"), "not a note").unwrap();
    std::fs::create_dir(dir.path().join("sub.md")).unwrap();
    let mut notes = read_notes(dir.path());
    notes.sort_by(|x, y| x.name.cmp(&y.name));
    assert_eq!(notes.iter().map(|n| n.name.as_str()).collect::<Vec<_>>(), ["MEMORY.md", "a.md"]);
    assert_eq!(notes[1].text, "first note");
    assert!(notes[1].changed_ms > 0);
    assert!(read_notes(&dir.path().join("missing")).is_empty());
}

#[test]
fn the_local_day_starts_at_or_before_the_time_and_within_a_day_of_it() {
    let start = local_day_start_ms(NOW);
    assert!(start <= NOW && NOW - start < MS_PER_DAY + 3_600_000, "start {start}");
    assert_eq!(local_time(start).day, local_time(NOW).day, "the start is in the same local day");
    assert_eq!(local_time(start - 1).day, local_time(NOW).day - 1, "and the moment before it is in the day before");
}

#[tokio::test]
async fn the_snapshots_are_taken_again_only_when_the_last_is_six_hours_old() {
    let state = test_state();
    assert!(due(&state, NOW), "none taken yet");
    state.id_store.snapshot_put(&snap("a", 1, 1, NOW)).unwrap();
    assert!(!due(&state, NOW + RETAKE_MS - 1));
    assert!(due(&state, NOW + RETAKE_MS));
}

#[tokio::test]
async fn the_answer_holds_the_snapshots_of_the_window_with_the_names_of_the_agents() {
    let state = test_state();
    let id = uuid::Uuid::new_v4().to_string();
    let mut def = test_agent_def(&id, "Elm", "claude", "host", 1, "");
    state.mstore.agent_def_insert(&mut def).unwrap();
    let today = local_time(NOW).day;
    for (agent, day) in [(id.as_str(), today), (id.as_str(), today - 6), (id.as_str(), today - 7), ("gone", today)] {
        state.id_store.snapshot_put(&snap(agent, day, 3, NOW)).unwrap();
    }
    let a = metrics(&state, Some(7), false, NOW).unwrap();
    assert_eq!(a["today"], today);
    assert_eq!(a["days"], 7);
    assert_eq!(a["snapshots"].as_array().unwrap().len(), 3, "today, six days back and the other agent's: seven days with today");
    let names: Vec<(&str, &str)> = a["agents"].as_array().unwrap().iter().map(|v| (v["id"].as_str().unwrap(), v["name"].as_str().unwrap())).collect();
    assert!(names.contains(&(id.as_str(), "Elm")));
    assert!(names.contains(&("gone", "gone")), "an agent that is no longer known shows its id");
    assert_eq!(metrics(&state, Some(30), false, NOW).unwrap()["snapshots"].as_array().unwrap().len(), 4);
}

#[tokio::test]
async fn a_window_the_view_does_not_offer_is_thirty_days() {
    let state = test_state();
    state.id_store.snapshot_put(&snap("a", local_time(NOW).day, 1, NOW)).unwrap();
    assert_eq!(metrics(&state, Some(5), false, NOW).unwrap()["days"], 30);
    assert_eq!(metrics(&state, None, false, NOW).unwrap()["days"], 30);
    assert_eq!(metrics(&state, Some(90), false, NOW).unwrap()["days"], 90);
}

#[tokio::test]
async fn the_snapshots_older_than_ninety_days_go_when_the_new_ones_are_taken() {
    let state = test_state();
    let today = local_time(NOW).day;
    state.id_store.snapshot_put(&snap("a", today - KEEP_DAYS, 1, 1)).unwrap();
    state.id_store.snapshot_put(&snap("a", today - KEEP_DAYS + 1, 1, 1)).unwrap();
    take_snapshots(&state, NOW).unwrap();
    let days: Vec<i64> = state.id_store.snapshots_since(0).unwrap().iter().filter(|s| s.agent_id == "a").map(|s| s.day).collect();
    assert_eq!(days, [today - KEEP_DAYS + 1]);
}

#[tokio::test]
async fn each_day_is_scored_and_the_fleet_is_scored_over_all_its_text() {
    let state = test_state();
    let today = local_time(NOW).day;
    let small = Snapshot { score_chars: 1_000, ..snap("a", today, 1, NOW) };
    let large = Snapshot { score_chars: 9_000, lost_too_long: 6_000, held_twice: 500, ..snap("b", today, 1, NOW) };
    let before_scores = snap("a", today - 1, 1, NOW);
    for s in [&small, &large, &before_scores] {
        state.id_store.snapshot_put(s).unwrap();
    }
    let a = metrics(&state, Some(7), false, NOW).unwrap();
    let scores: Vec<&Value> = a["snapshots"].as_array().unwrap().iter().map(|s| &s["score"]).collect();
    assert!(scores[0].is_null(), "a day taken before the score has none");
    assert_eq!((scores[1]["score"].as_u64(), scores[2]["score"].as_u64()), (Some(100), Some(33)));
    let fleet = a["fleet"].as_array().unwrap();
    assert_eq!(fleet[1]["score"]["score"], 40, "all the text together, not the mean of 100 and 33");
    assert_eq!(fleet[1]["held_twice"], 500);
}
