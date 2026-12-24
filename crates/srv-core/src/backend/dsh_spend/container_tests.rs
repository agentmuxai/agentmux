// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::backend::container::mounts::read_exec::{stand_in_for_test, ReadOutput};

/// A log in a stand-in container: its path, when it was written, the size the list gives and its bytes.
type Log = (String, u64, u64, Vec<u8>);

/// A container holding `logs`, noting what is copied out of it. Each test names its containers and agent for itself,
/// since what has been read is kept for the whole process.
fn boxed(name: &str, logs: Vec<Log>) -> (Arc<Mutex<Vec<Log>>>, Arc<Mutex<Vec<String>>>) {
    let logs = Arc::new(Mutex::new(logs));
    let copied = Arc::new(Mutex::new(Vec::new()));
    let (held, taken) = (logs.clone(), copied.clone());
    stand_in_for_test(name, move |argv, _| {
        let logs = held.lock().unwrap();
        let stdout = if argv[0] == "cat" {
            let path = argv[2].clone();
            taken.lock().unwrap().push(path.clone());
            logs.iter().find(|l| path.ends_with(&l.0)).map(|l| l.3.clone()).unwrap_or_default()
        } else {
            logs.iter().map(|(path, at, len, _)| format!("{len} {at}.0 {path}\n")).collect::<String>().into_bytes()
        };
        Ok(ReadOutput { exit: Some(0), stdout, stderr: Vec::new() })
    });
    (logs, copied)
}

/// A log of one call of `input` tokens, in a session that ran in `cwd`.
fn log(path: &str, cwd: &str, now: i64, at: u64, input: u64) -> Log {
    let jsonl = format!(
        "{{\"type\":\"session\",\"cwd\":\"{cwd}\"}}\n{{\"type\":\"assistant/message\",\"time\":{now},\"data\":{{\"usage\":{{\"inputTokens\":{input},\"outputTokens\":1}},\"message\":{{\"source\":{{\"model\":\"deepseek-v4-flash\"}}}}}}}}\n"
    );
    let packed = zstd::encode_all(jsonl.as_bytes(), 3).unwrap();
    (path.to_string(), at, packed.len() as u64, packed)
}

#[tokio::test]
async fn only_the_logs_that_changed_are_copied_out_and_a_session_in_any_folder_counts() {
    let now = agentmux_common::time::now_ms();
    let (logs, copied) = boxed(
        "am-changed",
        vec![log("a/s1/session.v4.jsonl.zstd", "/workspace", now, 100, 1), log("b/s2/session.v4.jsonl.zstd", "/tmp/elsewhere", now, 100, 10)],
    );
    assert_eq!(sync("agent-changed", "am-changed", now).await, Ok(true));
    assert_eq!((today("agent-changed", now).requests, today("agent-changed", now).tokens.input), (2, 11));
    assert_eq!(sync("agent-changed", "am-changed", now).await, Ok(true));
    assert_eq!(copied.lock().unwrap().len(), 2, "nothing changed, so nothing is copied again");
    logs.lock().unwrap()[0] = log("a/s1/session.v4.jsonl.zstd", "/workspace", now, 101, 100);
    assert_eq!(sync("agent-changed", "am-changed", now).await, Ok(true));
    assert_eq!(copied.lock().unwrap().len(), 3, "only the one that changed");
    assert_eq!(today("agent-changed", now).tokens.input, 110);
}

#[tokio::test]
async fn a_log_too_large_to_copy_out_leaves_the_day_not_whole() {
    let now = agentmux_common::time::now_ms();
    let mut huge = log("a/big/session.v4.jsonl.zstd", "/workspace", now, 100, 1000);
    huge.2 = MOST_PACKED as u64 + 1;
    let (_logs, copied) = boxed("am-huge", vec![huge, log("a/small/session.v4.jsonl.zstd", "/workspace", now, 100, 7)]);
    for _ in 0..2 {
        assert_eq!(sync("agent-huge", "am-huge", now).await, Ok(false));
    }
    assert_eq!(today("agent-huge", now).tokens.input, 7, "the rest of the day is counted");
    assert_eq!(copied.lock().unwrap().len(), 1, "the large one is not copied out");
}

#[tokio::test]
async fn two_containers_of_one_agent_count_a_session_once_and_each_other_one() {
    let now = agentmux_common::time::now_ms();
    let shared = log("a/s1/session.v4.jsonl.zstd", "/workspace", now, 100, 5);
    boxed("am-twin-1", vec![shared.clone()]);
    boxed("am-twin-2", vec![shared, log("a/s2/session.v4.jsonl.zstd", "/workspace", now, 100, 50)]);
    for container in ["am-twin-1", "am-twin-2"] {
        assert_eq!(sync("agent-twin", container, now).await, Ok(true));
    }
    assert_eq!((today("agent-twin", now).requests, today("agent-twin", now).tokens.input), (2, 55));
    assert_eq!(found_today("agent-twin", now).len(), 2);
    assert!(found_today("agent-twin", now).is_empty(), "a call is handed out once");
}

#[tokio::test]
async fn a_container_that_gives_no_list_keeps_what_was_read() {
    let now = agentmux_common::time::now_ms();
    boxed("am-gone", vec![log("a/s1/session.v4.jsonl.zstd", "/workspace", now, 100, 3)]);
    assert_eq!(sync("agent-gone", "am-gone", now).await, Ok(true));
    stand_in_for_test("am-gone", |_, _| Err("The container is not running.".to_string()));
    assert!(sync("agent-gone", "am-gone", now).await.is_err());
    assert_eq!(today("agent-gone", now).tokens.input, 3);
}
