// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `run_saga` waits for a saga to finish: a slow one is logged, never dropped mid-run.

use std::time::Duration;

use serde_json::json;

use super::run_saga;

#[tokio::test(start_paused = true)]
async fn a_saga_slower_than_the_slow_mark_still_ends_with_its_own_result() {
    let slow = async {
        tokio::time::sleep(Duration::from_secs(95)).await;
        Ok(json!({ "done": true }))
    };
    assert_eq!(run_saga("slow_saga", slow).await, Ok(json!({ "done": true })));
}

#[tokio::test(start_paused = true)]
async fn a_slow_saga_that_fails_reports_its_own_error_not_a_timeout() {
    let slow = async {
        tokio::time::sleep(Duration::from_secs(40)).await;
        Err::<serde_json::Value, String>("the tab was gone".to_string())
    };
    assert_eq!(run_saga("slow_saga", slow).await, Err("the tab was gone".to_string()));
}

#[tokio::test]
async fn a_quick_saga_is_unchanged() {
    assert_eq!(run_saga("quick_saga", async { Ok(json!(1)) }).await, Ok(json!(1)));
}
