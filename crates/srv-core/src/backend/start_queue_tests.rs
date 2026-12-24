// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use std::sync::{Arc, Mutex};

use super::*;
use crate::identity::token_warmup::without_waiting;

/// Lets every task that can run do so, on the test's single thread.
async fn settle() {
    for _ in 0..20 {
        tokio::task::yield_now().await;
    }
}

/// A start in a task of its own that notes its name when its turn comes.
fn queued(block: &'static str, name: &'static str, went: &Arc<Mutex<Vec<String>>>) -> tokio::task::JoinHandle<Result<(), String>> {
    let went = went.clone();
    tokio::spawn(async move {
        let turn = enter(block).await?;
        went.lock().unwrap().push(name.to_string());
        turn.started();
        Ok(())
    })
}

#[tokio::test]
async fn starts_go_one_at_a_time_in_the_order_they_came() {
    let block = "start-queue-order";
    let went = Arc::new(Mutex::new(Vec::new()));
    let first = enter(block).await.unwrap();
    let second = queued(block, "second", &went);
    settle().await;
    let third = queued(block, "third", &went);
    settle().await;
    assert!(went.lock().unwrap().is_empty(), "nothing goes while the first has its turn");
    drop(first);
    second.await.unwrap().unwrap();
    third.await.unwrap().unwrap();
    assert_eq!(*went.lock().unwrap(), ["second", "third"]);
    assert!(!holds_new(block));
}

#[tokio::test]
async fn a_start_that_may_not_wait_is_refused_while_another_has_a_place() {
    let block = "start-queue-no-wait";
    let first = enter(block).await.unwrap();
    let refused = without_waiting(enter(block)).await.err().expect("busy");
    assert!(is_refusal(&refused), "{refused}");
    assert!(crate::backend::reactive::is_transient_delivery_error(&refused), "{refused}");
    assert!(holds_new(block));
    assert!(!holds_new("start-queue-no-wait-other"), "one pane's start is nothing to another");
    drop(first);
    assert!(without_waiting(enter(block)).await.is_ok());
}

#[tokio::test]
async fn a_failed_start_fails_what_waits_behind_it_and_holds_deliveries_until_a_retry_is_due() {
    let block = "start-queue-failed";
    let went = Arc::new(Mutex::new(Vec::new()));
    let first = enter(block).await.unwrap();
    let behind = queued(block, "behind", &went);
    settle().await;
    first.failed("no container runtime");
    drop(first);
    let refused = behind.await.unwrap().unwrap_err();
    assert!(refused.contains("no container runtime"), "{refused}");
    assert!(is_refusal(&refused), "{refused}");
    assert!(went.lock().unwrap().is_empty(), "it did not try a start of its own");
    assert!(backing_off(block) && holds_new(block));
    assert!(without_waiting(enter(block)).await.is_err(), "a delivery waits for the retry");
    let again = enter(block).await.expect("a start that may wait is a new attempt");
    again.started();
    drop(again);
    assert!(!backing_off(block) && !holds_new(block));
}

#[tokio::test]
async fn a_stop_ends_the_starts_that_wait_and_the_one_under_way() {
    let block = "start-queue-stop";
    let went = Arc::new(Mutex::new(Vec::new()));
    let under_way = enter(block).await.unwrap();
    let waiting = queued(block, "waiting", &went);
    settle().await;
    assert!(under_way.check_stopped().is_ok());
    stop(block);
    let refused = under_way.check_stopped().unwrap_err();
    assert!(is_refusal(&refused), "{refused}");
    drop(under_way);
    assert!(is_refusal(&waiting.await.unwrap().unwrap_err()));
    assert!(went.lock().unwrap().is_empty());
    assert!(left_stopped(block));
    resume(block);
    assert!(!left_stopped(block));
    stop(block);
    let person = enter(block).await.expect("a start after the stop is wanted");
    person.started();
    assert!(!left_stopped(block));
}

#[tokio::test]
async fn a_wait_that_is_given_up_leaves_no_place_behind() {
    let block = "start-queue-cancel";
    let first = enter(block).await.unwrap();
    let went = Arc::new(Mutex::new(Vec::new()));
    let waiting = queued(block, "given-up", &went);
    settle().await;
    waiting.abort();
    let _ = waiting.await;
    drop(first);
    assert!(!holds_new(block));
}

#[test]
fn each_failure_doubles_the_wait_up_to_five_minutes() {
    let block = "start-queue-backoff";
    let (turn, _gate) = place(block);
    let mut waits = Vec::new();
    for _ in 0..6 {
        turn.failed("still down");
        waits.push(panes().get(block).map(|p| p.retry_after.as_secs()).unwrap());
    }
    assert_eq!(waits, [30, 60, 120, 240, 300, 300]);
}
