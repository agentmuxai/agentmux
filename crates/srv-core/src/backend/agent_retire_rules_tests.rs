// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;

const NOW: i64 = 1_800_000_000_000;
const DAY: i64 = 24 * 60 * 60 * 1000;

/// An agent that would be a candidate: idle for `days`, no seat.
fn idle(days: i64) -> Facts {
    Facts { user_owned: true, idle_since_ms: Some(NOW - days * DAY), ..Facts::default() }
}

#[test]
fn an_agent_with_no_seat_is_a_candidate_from_14_days() {
    let t = Thresholds::default();
    assert!(candidate(&idle(13), &t, NOW).is_err());
    assert_eq!(candidate(&idle(14), &t, NOW), Ok(Why::NoSeatIdle { days: 14 }));
    assert_eq!(candidate(&idle(40), &t, NOW), Ok(Why::NoSeatIdle { days: 40 }));
}

#[test]
fn an_agent_with_a_seat_is_a_candidate_from_30_days() {
    let t = Thresholds::default();
    let seated = |days| Facts { has_seat: true, ..idle(days) };
    assert!(candidate(&seated(29), &t, NOW).is_err());
    assert_eq!(candidate(&seated(30), &t, NOW), Ok(Why::SeatIdle { days: 30 }));
}

#[test]
fn a_finished_worker_is_a_candidate_from_7_days_stopped() {
    let t = Thresholds::default();
    let worker = |stopped_days| Facts {
        user_owned: true,
        spawned_worker: true,
        worker_task_finished: true,
        stopped_since_ms: Some(NOW - stopped_days * DAY),
        // It was used a day ago, so the idle rules alone would not fire.
        idle_since_ms: Some(NOW - DAY),
        ..Facts::default()
    };
    assert!(candidate(&worker(6), &t, NOW).is_err());
    assert_eq!(candidate(&worker(7), &t, NOW), Ok(Why::FinishedWorker { days: 7 }));
    // A worker whose task is not finished waits for the ordinary rules.
    let unfinished = Facts { worker_task_finished: false, ..worker(7) };
    assert!(candidate(&unfinished, &t, NOW).is_err());
}

#[test]
fn what_is_running_or_needed_is_never_a_candidate() {
    let t = Thresholds::default();
    let long = idle(400);
    assert!(candidate(&long, &t, NOW).is_ok());
    for (name, f) in [
        ("running", Facts { running: true, ..long.clone() }),
        ("holds a task", Facts { holds_task: true, ..long.clone() }),
        ("a lead", Facts { is_lead: true, ..long.clone() }),
        ("super", Facts { is_super: true, ..long.clone() }),
        ("not user owned", Facts { user_owned: false, ..long.clone() }),
        ("delete refused", Facts { delete_refused: true, ..long.clone() }),
    ] {
        assert!(candidate(&f, &t, NOW).is_err(), "{name} must not be a candidate");
    }
}

#[test]
fn an_unknown_or_future_idle_time_is_never_a_candidate() {
    let t = Thresholds::default();
    assert!(candidate(&Facts { user_owned: true, ..Facts::default() }, &t, NOW).is_err());
    // A clock that moved back: the agent was "used" after now.
    assert!(candidate(&Facts { user_owned: true, idle_since_ms: Some(NOW + 100 * DAY), ..Facts::default() }, &t, NOW).is_err());
}

#[test]
fn the_thresholds_are_the_caller_s() {
    let t = Thresholds { no_seat_idle_days: 3, ..Thresholds::default() };
    assert_eq!(candidate(&idle(3), &t, NOW), Ok(Why::NoSeatIdle { days: 3 }));
}

#[test]
fn the_reason_reads_as_a_sentence() {
    assert_eq!(Why::NoSeatIdle { days: 20 }.sentence(), "idle for 20 days, with no seat");
    assert!(Why::FinishedWorker { days: 8 }.sentence().contains("task ended"));
}
