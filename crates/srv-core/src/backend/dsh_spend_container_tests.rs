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

#[test]
fn a_listed_name_that_could_replace_the_key_is_dropped() {
    let under = kept_under("agentmux-dsh-logs-names");
    for name in [
        "C:\\Users\\x\\session.jsonl.zstd",
        "C:x/session.jsonl.zstd",
        "a\\b/session.jsonl.zstd",
        "a/./session.jsonl.zstd",
        "../session.jsonl.zstd",
        "/etc/session.jsonl.zstd",
        "a//b",
    ] {
        assert_eq!(entry(&format!("10 5.0 {name}")), None, "{name}");
    }
    let (len, _, path) =
        entry("10 5.0 -workspace/s 1/session.v4.jsonl.zstd").expect("a plain name");
    assert_eq!(len, 10);
    assert!(under.join(path).starts_with(&under));
    assert_eq!(
        entry("10 1e300 a/session.jsonl.zstd"),
        None,
        "a time past what the clock holds"
    );
}

#[tokio::test]
async fn a_log_that_decompresses_past_the_bound_keeps_what_was_read_before() {
    let container = "agentmux-dsh-logs-large";
    let (lists, cats) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
    let asked = cats.clone();
    let good = zstd::encode_all(log(2).as_bytes(), 3).unwrap();
    // A few kilobytes that decompress past the bound.
    let large = zstd::encode_all(vec![b'\n'; 40 << 20].as_slice(), 3).unwrap();
    assert!(large.len() < 64 << 10, "{}", large.len());
    stand_in_for_test(container, move |argv, _| match argv[0].as_str() {
        "sh" => {
            let size = if lists.fetch_add(1, Ordering::SeqCst) == 0 {
                100
            } else {
                200
            };
            said(format!("{size} 1796300000.5 w/s/session.v4.jsonl.zstd\n").into_bytes())
        }
        _ => said(if asked.fetch_add(1, Ordering::SeqCst) == 0 {
            good.clone()
        } else {
            large.clone()
        }),
    });
    for _ in 0..3 {
        sync(container, NOON).await.unwrap();
    }
    assert_eq!(today(container, NOON).requests, 2);
    assert_eq!(
        cats.load(Ordering::SeqCst),
        2,
        "the large one is not read again until it changes"
    );
}

#[test]
fn a_long_log_is_counted_to_its_end() {
    let container = "agentmux-dsh-logs-long";
    // Twice what used to be decompressed at once, with today's call at its end.
    let jsonl = format!("{}{}", "\n".repeat(8 << 20), log(1));
    keep_for_test(container, "w/s/session.v4.jsonl.zstd", &jsonl, NOON);
    assert_eq!(today(container, NOON).requests, 1);
}

#[test]
fn a_line_past_the_bound_is_skipped_and_the_lines_after_it_count() {
    let container = "agentmux-dsh-logs-long-line";
    let jsonl = format!("{}\n{}", "x".repeat((16 << 20) + 2), log(1));
    keep_for_test(container, "w/s/session.v4.jsonl.zstd", &jsonl, NOON);
    assert_eq!(today(container, NOON).requests, 1);
}

#[tokio::test]
async fn a_log_that_does_not_decode_is_not_copied_out_again_until_it_changes() {
    let container = "agentmux-dsh-logs-junk";
    let (lists, cats) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
    let asked = cats.clone();
    stand_in_for_test(container, move |argv, _| match argv[0].as_str() {
        "sh" => {
            let size = if lists.fetch_add(1, Ordering::SeqCst) < 2 { 100 } else { 200 };
            said(format!("{size} 1796300000.5 w/s/session.v4.jsonl.zstd\n").into_bytes())
        }
        _ => {
            asked.fetch_add(1, Ordering::SeqCst);
            said(b"not a zstd stream".to_vec())
        }
    });
    sync(container, NOON).await.unwrap();
    sync(container, NOON).await.unwrap();
    assert_eq!(cats.load(Ordering::SeqCst), 1, "unchanged junk is read once");
    sync(container, NOON).await.unwrap();
    assert_eq!(cats.load(Ordering::SeqCst), 2, "a changed log is read again");
    assert_eq!(today(container, NOON).requests, 0);
}
