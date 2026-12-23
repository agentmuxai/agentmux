// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::backend::container::mounts::read_exec::{stand_in_for_test, ReadOutput};
use serde_json::json;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

/// Noon on a Thursday, 2026-12-03.
const NOON: i64 = 20_790 * DAY_MS + 12 * 3_600_000;

fn log(calls: usize) -> String {
    let call = json!({ "type": "assistant/message", "time": NOON, "data": { "message": { "source": { "model": "deepseek-v4-flash" } }, "usage": { "inputTokens": 1_000_000 } } });
    let mut rows = vec![json!({ "type": "session", "cwd": "/workspace" }).to_string()];
    rows.extend(std::iter::repeat_n(call.to_string(), calls));
    rows.join("\n")
}

fn said(stdout: Vec<u8>) -> Result<ReadOutput, String> {
    Ok(ReadOutput {
        exit: Some(0),
        stdout,
        stderr: Vec::new(),
    })
}

#[tokio::test]
async fn a_containers_logs_are_counted_and_an_unchanged_one_is_not_read_again() {
    let container = "agentmux-dsh-logs-test";
    let cats = Arc::new(AtomicUsize::new(0));
    let asked = cats.clone();
    let packed = zstd::encode_all(log(2).as_bytes(), 3).unwrap();
    stand_in_for_test(container, move |argv, _| match argv[0].as_str() {
        "sh" => said(
            b"100 1796300000.5 -workspace/s1/session.v4.jsonl.zstd\n100 1796300000.5 ../outside\n"
                .to_vec(),
        ),
        "cat" => {
            asked.fetch_add(1, Ordering::SeqCst);
            assert_eq!(
                argv[2],
                "/home/agent/.claude/dsh/sessions/-workspace/s1/session.v4.jsonl.zstd"
            );
            said(packed.clone())
        }
        other => panic!("unexpected {other}"),
    });
    assert_eq!(
        today(container, NOON).requests,
        0,
        "nothing is counted before a read"
    );
    sync(container, NOON).await.unwrap();
    sync(container, NOON).await.unwrap();
    assert_eq!(
        cats.load(Ordering::SeqCst),
        1,
        "the same size and time is the same log"
    );
    let day = today(container, NOON);
    assert_eq!(day.requests, 2);
    assert!(day.cost_usd > 0.0);
    assert_eq!(found_today(container, NOON).len(), 2);
    assert!(
        found_today(container, NOON).is_empty(),
        "a call is handed out once"
    );
    assert_eq!(
        today(container, NOON + DAY_MS).requests,
        0,
        "yesterday's read is not today's"
    );
    assert_eq!(
        today("agentmux-dsh-logs-test-2", NOON).requests,
        0,
        "another agent's container has its own"
    );
}

#[tokio::test]
async fn a_container_that_gives_no_list_is_an_error() {
    stand_in_for_test("agentmux-dsh-logs-stopped", |_, _| {
        Err(read_exec::NOT_RUNNING.to_string())
    });
    assert_eq!(
        sync("agentmux-dsh-logs-stopped", NOON).await,
        Err(read_exec::NOT_RUNNING.to_string())
    );
}
