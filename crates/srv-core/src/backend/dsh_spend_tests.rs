// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;
use serde_json::json;

/// A Thursday, 2026-12-03.
const THURSDAY: i64 = 20_790 * DAY_MS;
const HOUR: i64 = 3_600_000;

fn call_row(at_ms: i64, model: &str, input: u64, output: u64, cache_read: u64) -> String {
    json!({
        "type": "assistant/message",
        "seq": 1,
        "time": at_ms,
        "data": {
            "turn": 1,
            "step": 1,
            "message": { "role": "assistant", "content": [{ "type": "text", "text": "x" }], "source": { "kind": "model", "provider": "deepseek-official", "model": model } },
            "usage": { "inputTokens": input, "outputTokens": output, "cacheReadTokens": cache_read, "cacheWriteTokens": 0, "totalTokens": input + output + cache_read }
        }
    })
    .to_string()
}

fn session_row(cwd: &str) -> String {
    json!({ "type": "session", "version": 4, "id": "s", "createdAt": 1, "cwd": cwd, "isSeeded": false, "delegationDepth": 0 }).to_string()
}

/// The header of a helper session that `parent` started.
fn helper_row(cwd: &str, parent: &str) -> String {
    json!({ "type": "session", "version": 4, "id": "h", "createdAt": 1, "cwd": cwd, "isSeeded": false, "delegationDepth": 1, "origin": "subagent", "parentSession": parent }).to_string()
}

fn write_log(home: &Path, folder: &str, id: &str, rows: &[String]) {
    let dir = home.join("sessions").join(folder).join(id);
    std::fs::create_dir_all(&dir).unwrap();
    let packed = zstd::encode_all(rows.join("\n").as_bytes(), 3).unwrap();
    std::fs::write(dir.join("session.v4.jsonl.zstd"), packed).unwrap();
}

#[test]
fn a_call_is_priced_by_its_tokens_at_the_published_rates_for_its_hour() {
    let call = |at_ms| Call { at_ms, model: "deepseek-v4-flash".into(), tokens: TokenCounts { input: 1_000_000, output: 1_000_000, cache_read: 1_000_000, ..Default::default() } };
    // Off-peak is half of peak: 0.15 miss + 0.60 output + 0.003 hit.
    assert!((call(THURSDAY + 12 * HOUR).cost_usd() - 0.753).abs() < 1e-9);
    assert!((call(THURSDAY + 7 * HOUR).cost_usd() - 1.506).abs() < 1e-9, "peak is twice that");
}

#[test]
fn peak_hours_are_the_weekday_windows_in_utc() {
    for (hour, peak) in [(0, false), (1, true), (3, true), (4, false), (5, false), (6, true), (9, true), (10, false), (23, false)] {
        assert_eq!(is_peak(THURSDAY + hour * HOUR + 1_000), peak, "hour {hour} on a Thursday");
    }
    assert!(!is_peak(THURSDAY + 2 * DAY_MS + 7 * HOUR), "a Saturday morning is off-peak");
}

#[test]
fn the_pro_model_costs_more_and_an_unknown_one_is_priced_as_the_dearer() {
    let tokens = TokenCounts { input: 1_000_000, ..Default::default() };
    let cost = |model: &str| Call { at_ms: THURSDAY + 12 * HOUR, model: model.into(), tokens: tokens.clone() }.cost_usd();
    assert!((cost("deepseek-v4-pro") - 0.66).abs() < 1e-9);
    assert!((cost("deepseek-flash") - 0.15).abs() < 1e-9);
    assert_eq!(cost("something-new"), cost("deepseek-v4-pro"));
}

#[test]
fn a_log_gives_its_folder_and_one_call_per_model_answer() {
    let log = parse_log(&[session_row("C:\\w\\agent"), call_row(THURSDAY + 12 * HOUR, "deepseek-v4-flash", 100, 20, 900), "not json".to_string(), json!({ "type": "tool/call", "time": 1 }).to_string()].join("\n"));
    assert_eq!(log.cwd.as_deref(), Some("C:\\w\\agent"));
    assert_eq!(log.calls.len(), 1);
    assert_eq!(log.calls[0].tokens, TokenCounts { input: 100, output: 20, cache_creation: 0, cache_read: 900 });
    assert_eq!(log.calls[0].model, "deepseek-v4-flash");
}

#[test]
fn only_the_calls_of_the_utc_day_count() {
    let log = parse_log(&[call_row(THURSDAY - HOUR, "deepseek-v4-flash", 1_000_000, 0, 0), call_row(THURSDAY + HOUR, "deepseek-v4-flash", 1_000_000, 0, 0)].join("\n"));
    let day = day_of(&log, THURSDAY + 12 * HOUR);
    assert_eq!(day.requests, 1);
    assert_eq!(day.tokens.input, 1_000_000);
}

#[test]
fn an_agent_sums_the_logs_of_its_own_folder_and_none_of_another() {
    let home = tempfile::tempdir().unwrap();
    let now = agentmux_common::time::now_ms();
    let call = |n| call_row(now, "deepseek-v4-flash", n, 10, 0);
    write_log(home.path(), "--a--", "one", &[session_row("C:\\w\\mine"), call(100)]);
    write_log(home.path(), "--a--", "two", &[session_row("C:/w/mine/"), call(200)]);
    write_log(home.path(), "--b--", "three", &[session_row("C:\\w\\other"), call(5_000)]);
    let mine = today(home.path(), "C:/w/mine", now);
    assert_eq!((mine.requests, mine.tokens.input, mine.tokens.output), (2, 300, 20), "both of its sessions, written either way");
    assert!(mine.cost_usd > 0.0);
    assert_eq!(today(home.path(), "C:/w/nobody", now).requests, 0);
}

#[test]
fn reading_a_log_again_counts_nothing_twice() {
    let home = tempfile::tempdir().unwrap();
    let now = agentmux_common::time::now_ms();
    write_log(home.path(), "--a--", "one", &[session_row("/w/mine"), call_row(now, "deepseek-v4-flash", 100, 10, 0)]);
    let first = today(home.path(), "/w/mine", now);
    assert_eq!(today(home.path(), "/w/mine", now), first);
    assert_eq!(first.requests, 1);
}

#[test]
fn one_read_starts_no_more_logs_past_its_total_newest_first() {
    let home = tempfile::tempdir().unwrap();
    let now = agentmux_common::time::now_ms();
    let rows = |input| [session_row("/w/mine"), call_row(now, "deepseek-v4-flash", input, 10, 0)];
    // Written oldest first, so the newest is not the one a folder listing is likely to give first.
    for (id, input, age_secs) in [("old", 100, 30), ("middle", 10, 20), ("new", 1, 10)] {
        write_log(home.path(), "--a--", id, &rows(input));
        let file = home.path().join("sessions").join("--a--").join(id).join("session.v4.jsonl.zstd");
        let at = SystemTime::now() - std::time::Duration::from_secs(age_secs);
        std::fs::File::options().write(true).open(file).unwrap().set_modified(at).unwrap();
    }
    // Room for exactly the two newest.
    let room = (rows(1).join("\n").len() + rows(10).join("\n").len()) as u64;
    let first = today_within(home.path(), "/w/mine", now, room, &Sessions::default());
    assert_eq!((first.requests, first.tokens.input), (2, 11), "the two newest; the third is not started");
    let next = today_within(home.path(), "/w/mine", now, room, &Sessions::default());
    assert_eq!((next.requests, next.tokens.input), (3, 111), "the two read are kept, so the total goes to the third");
}

#[test]
fn a_log_not_read_yet_goes_before_one_that_only_grew() {
    let home = tempfile::tempdir().unwrap();
    let now = agentmux_common::time::now_ms();
    let age = |id: &str, secs: u64| {
        let file = home.path().join("sessions").join("--a--").join(id).join("session.v4.jsonl.zstd");
        let at = SystemTime::now() - std::time::Duration::from_secs(secs);
        std::fs::File::options().write(true).open(file).unwrap().set_modified(at).unwrap();
    };
    let row = |input| call_row(now, "deepseek-v4-flash", input, 10, 0);
    write_log(home.path(), "--a--", "old", &[session_row("/w/mine"), row(100)]);
    age("old", 30);
    write_log(home.path(), "--a--", "new", &[session_row("/w/mine"), row(1)]);
    age("new", 20);
    // Room for one log a read: the newest first.
    assert_eq!(today_within(home.path(), "/w/mine", now, 1, &Sessions::default()).tokens.input, 1);
    write_log(home.path(), "--a--", "new", &[session_row("/w/mine"), row(1), row(10)]);
    age("new", 10);
    assert_eq!(today_within(home.path(), "/w/mine", now, 1, &Sessions::default()).tokens.input, 101, "the one never read, and what was read of the other");
    assert_eq!(today_within(home.path(), "/w/mine", now, 1, &Sessions::default()).tokens.input, 111);
}

#[test]
fn a_log_once_started_is_read_to_its_end() {
    let home = tempfile::tempdir().unwrap();
    let now = agentmux_common::time::now_ms();
    write_log(home.path(), "--a--", "one", &[session_row("/w/mine"), call_row(now, "deepseek-v4-flash", 5, 1, 0), call_row(now, "deepseek-v4-flash", 7, 1, 0)]);
    let day = today_within(home.path(), "/w/mine", now, 1, &Sessions::default());
    assert_eq!((day.requests, day.tokens.input), (2, 12), "the newest calls are not what the total costs");
}

#[test]
fn a_line_too_long_is_passed_over_and_a_log_is_read_no_further_than_its_bound() {
    let home = tempfile::tempdir().unwrap();
    let now = agentmux_common::time::now_ms();
    write_log(home.path(), "--a--", "long", &[session_row("/w/mine"), "x".repeat(MAX_LINE + 1), call_row(now, "deepseek-v4-flash", 7, 1, 0)]);
    assert_eq!(today(home.path(), "/w/mine", now).tokens.input, 7, "the call after the long line counts");
    let mut rows = vec![session_row("/w/other"), call_row(now, "deepseek-v4-flash", 3, 1, 0)];
    rows.extend((0..40).map(|_| "y".repeat(1 << 20)));
    rows.push(call_row(now, "deepseek-v4-flash", 100, 1, 0));
    write_log(home.path(), "--b--", "vast", &rows);
    assert_eq!(today(home.path(), "/w/other", now).tokens.input, 3, "what was read up to the bound counts");
}

#[test]
fn a_folder_with_no_sessions_or_an_unreadable_log_is_a_day_of_nothing() {
    let home = tempfile::tempdir().unwrap();
    assert_eq!(today(home.path(), "/w/mine", 1_000).requests, 0, "no sessions folder at all");
    let dir = home.path().join("sessions").join("--a--").join("bad");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("session.v4.jsonl.zstd"), b"not zstd").unwrap();
    let now = agentmux_common::time::now_ms();
    assert_eq!(today(home.path(), "/w/mine", now).requests, 0);
}

#[test]
fn a_folder_matches_with_either_slash_and_case_only_where_the_filesystem_ignores_it() {
    assert!(same_folder("C:\\w\\mine", "C:/w/mine/"));
    assert!(!same_folder("", ""));
    assert_eq!(same_folder("/work/Foo", "/work/foo"), cfg!(any(windows, target_os = "macos")));
}

#[test]
fn a_log_that_cannot_be_read_today_does_not_give_back_yesterdays_day() {
    let home = tempfile::tempdir().unwrap();
    let now = agentmux_common::time::now_ms();
    write_log(home.path(), "--a--", "one", &[session_row("/w/mine"), call_row(now, "deepseek-v4-flash", 100, 10, 0)]);
    let path = home.path().join("sessions/--a--/one/session.v4.jsonl.zstd");
    let meta = std::fs::metadata(&path).unwrap();
    let yesterday = now - DAY_MS;
    seen().lock().unwrap().insert(path.clone(), (meta.modified().unwrap() - std::time::Duration::from_secs(1), 0, yesterday.div_euclid(DAY_MS), Some("/w/mine".into()), Spend { requests: 9, ..Default::default() }, Arc::new(Vec::new())));
    std::fs::write(&path, b"being written").unwrap();
    let modified = std::fs::metadata(&path).unwrap().modified().unwrap();
    let mut left = MAX_READ;
    assert!(read_one(&path, modified, 13, now, &mut left).is_none(), "the cached day is yesterday's");
}

#[test]
fn each_call_of_a_log_is_found_once_with_its_counts_and_a_stable_id() {
    let home = tempfile::tempdir().unwrap();
    let now = agentmux_common::time::now_ms();
    write_log(home.path(), "--a--", "sess", &[session_row("/w/mine"), call_row(now, "deepseek-v4-flash", 100, 10, 900), call_row(now, "deepseek-v4-pro", 7, 3, 0)]);
    let first = found_today(home.path(), "/w/mine", now);
    assert_eq!(first.iter().map(|f| f.id.as_str()).collect::<Vec<_>>(), ["dsh|sess|0", "dsh|sess|1"]);
    assert_eq!(first[0].call.buckets, Buckets { uncached_input: 100, cache_read: 900, cache_write_5m: 0, cache_write_1h: 0, output: 10, reasoning: 0 });
    assert_eq!((first[0].call.source, first[0].call.kind, first[0].call.model.as_deref()), (Source::Dsh, CallKind::Main, Some("deepseek-v4-flash")));
    assert_eq!(first[1].call.model.as_deref(), Some("deepseek-v4-pro"));
    assert_eq!(first[0].at_ms, now);
    assert!(found_today(home.path(), "/w/mine", now).is_empty(), "a minute later, with nothing new, nothing is handed out again");
}

#[test]
fn only_the_calls_a_log_has_gained_are_found_the_next_time() {
    let home = tempfile::tempdir().unwrap();
    let now = agentmux_common::time::now_ms();
    write_log(home.path(), "--a--", "sess", &[session_row("/w/mine"), call_row(now, "deepseek-v4-flash", 1, 1, 0)]);
    assert_eq!(found_today(home.path(), "/w/mine", now).len(), 1);
    write_log(home.path(), "--a--", "sess", &[session_row("/w/mine"), call_row(now, "deepseek-v4-flash", 1, 1, 0), call_row(now, "deepseek-v4-flash", 2, 2, 0)]);
    // The log changed on disk; make sure its modified time moved on so the cached read is not reused.
    let path = home.path().join("sessions/--a--/sess/session.v4.jsonl.zstd");
    let later = std::time::SystemTime::now() + std::time::Duration::from_secs(5);
    std::fs::File::options().write(true).open(&path).unwrap().set_modified(later).unwrap();
    let next = found_today(home.path(), "/w/mine", now);
    assert_eq!(next.iter().map(|f| f.id.as_str()).collect::<Vec<_>>(), ["dsh|sess|1"]);
    assert_eq!(next[0].call.buckets.uncached_input, 2);
}

#[test]
fn another_agents_folder_and_an_earlier_day_are_not_found() {
    let home = tempfile::tempdir().unwrap();
    let now = agentmux_common::time::now_ms();
    write_log(home.path(), "--a--", "one", &[session_row("/w/mine"), call_row(now - 2 * DAY_MS, "deepseek-v4-flash", 1, 1, 0), call_row(now, "deepseek-v4-flash", 5, 5, 0)]);
    write_log(home.path(), "--b--", "two", &[session_row("/w/other"), call_row(now, "deepseek-v4-flash", 9, 9, 0)]);
    let found = found_today(home.path(), "/w/mine", now);
    assert_eq!(found.iter().map(|f| f.id.as_str()).collect::<Vec<_>>(), ["dsh|one|1"], "today's call only, and under its place in the log");
}

#[test]
fn two_agents_in_one_folder_are_each_charged_for_their_own_sessions() {
    let home = tempfile::tempdir().unwrap();
    let now = 1_790_000_000_000;
    for (id, input) in [("a-own", 5), ("b-own", 40), ("nobodys", 300)] {
        write_log(home.path(), "--a--", id, &[session_row("/w/shared"), call_row(now, "deepseek-v4-flash", input, 0, 0)]);
    }
    let ids = |list: &[&str]| list.iter().map(|s| s.to_string()).collect::<std::collections::HashSet<_>>();
    let shared = Sessions { own: ids(&["a-own"]), others: ids(&["b-own"]), shared_folder: true };
    assert_eq!(today_of(home.path(), "/w/shared", now, &shared).tokens.input, 5, "its own, and no one else's");
    let found = found_today_of(home.path(), "/w/shared", now, &shared);
    assert_eq!(found.iter().map(|f| f.id.as_str()).collect::<Vec<_>>(), ["dsh|a-own|0"]);
    // Alone in the folder: a session nobody is recorded for is its own, another agent's still is not.
    let alone = Sessions { shared_folder: false, ..shared };
    assert_eq!(today_of(home.path(), "/w/shared", now, &alone).tokens.input, 305);
}

#[test]
fn a_helper_session_counts_for_whoever_its_chain_of_parents_leads_to() {
    let home = tempfile::tempdir().unwrap();
    let now = 1_790_000_000_000;
    let cwd = "/w/shared";
    let logs = [
        ("a-own", session_row(cwd), 1),
        ("a-help", helper_row(cwd, "a-own"), 2),
        ("a-deep", helper_row(cwd, "a-help"), 4),
        ("b-own", session_row(cwd), 8),
        ("b-help", helper_row(cwd, "b-own"), 16),
        ("lost-help", helper_row(cwd, "gone"), 32),
        ("loop-a", helper_row(cwd, "loop-b"), 64),
        ("loop-b", helper_row(cwd, "loop-a"), 128),
    ];
    for (id, header, input) in logs {
        write_log(home.path(), "--a--", id, &[header, call_row(now, "deepseek-v4-flash", input, 0, 0)]);
    }
    let ids = |list: &[&str]| list.iter().map(|s| s.to_string()).collect::<std::collections::HashSet<_>>();
    let of = |own: &str, other: &str, shared_folder| {
        today_of(home.path(), cwd, now, &Sessions { own: ids(&[own]), others: ids(&[other]), shared_folder }).tokens.input
    };
    assert_eq!(of("a-own", "b-own", true), 1 + 2 + 4, "its own and the helpers under it, two deep too");
    assert_eq!(of("b-own", "a-own", true), 8 + 16, "and none of them are the other's");
    // Alone in the folder: what no recorded session started is its own, another agent's helpers still are not.
    assert_eq!(of("a-own", "b-own", false), 1 + 2 + 4 + 32 + 64 + 128);
}
