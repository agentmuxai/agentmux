// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `Agents watch`: the line slicing, and replay then tail through the handler.

use super::*;
use crate::backend::storage::filestore::{FileMeta, FileOpts};
use crate::sagas::park_agents_tests::{seed_agent_block, seed_workspace};
use crate::server::tests::test_state;

fn texts(l: &Lines) -> Vec<&str> {
    l.lines.iter().map(String::as_str).collect()
}

#[test]
fn a_watch_does_not_read_a_zone_that_stopped_growing_while_the_block_keeps_writing() {
    // A container agent's later turns reached the block's own copy, not the zone: a watch showed the zone's old lines.
    let put = |fs: &crate::backend::storage::filestore::FileStore, zone: &str| {
        fs.make_file(zone, OUTPUT_FILE, FileMeta::default(), FileOpts::default()).unwrap();
        fs.append_lines(zone, OUTPUT_FILE, b"{\"n\":1}\n").unwrap();
    };
    let (own, global) = (crate::backend::storage::filestore::FileStore::open_in_memory().unwrap(), crate::backend::storage::filestore::FileStore::open_in_memory().unwrap());
    put(&global, "agent:def-watch-live:current");
    std::thread::sleep(std::time::Duration::from_millis(30));
    put(&own, "blk-watch-live");
    assert!(!zone_is_live(&global, "agent:def-watch-live:current", &own, "blk-watch-live", 0), "the newer own copy is read");
    assert!(zone_is_live(&global, "agent:def-watch-live:current", &own, "blk-watch-live", 5_000), "within the slack the zone is read");
    // Written the other way round, or with no own copy, the zone stays the source.
    let (own2, global2) = (crate::backend::storage::filestore::FileStore::open_in_memory().unwrap(), crate::backend::storage::filestore::FileStore::open_in_memory().unwrap());
    put(&own2, "blk-watch-live");
    std::thread::sleep(std::time::Duration::from_millis(30));
    put(&global2, "agent:def-watch-live:current");
    assert!(zone_is_live(&global2, "agent:def-watch-live:current", &own2, "blk-watch-live", 0));
    let empty = crate::backend::storage::filestore::FileStore::open_in_memory().unwrap();
    assert!(zone_is_live(&global2, "agent:def-watch-live:current", &empty, "blk-watch-live", 0));
}

#[test]
fn a_tail_returns_whole_lines_and_leaves_a_line_being_written() {
    let data = b"one\ntwo\n\nthr";
    let l = lines_of(data, 100, false, false, 10);
    assert_eq!(texts(&l), ["one", "two"]);
    assert_eq!(l.next, 100 + "one\ntwo\n\n".len() as u64, "next is before the unfinished line");
    assert!(!l.more);
    // Nothing complete yet: the cursor stays.
    let l = lines_of(b"par", 7, false, false, 10);
    assert_eq!((l.lines.len(), l.next), (0, 7));
}

#[test]
fn a_replay_keeps_the_last_lines_and_drops_the_piece_the_window_starts_in() {
    let data = b"ial\nb\nc\nd\n";
    let l = lines_of(data, 50, true, true, 2);
    assert_eq!(texts(&l), ["c", "d"]);
    assert!(l.more, "older lines were left out");
    assert_eq!(l.next, 50 + data.len() as u64);
    // A window with no newline at all is inside one line: nothing to show, nothing consumed.
    assert_eq!(lines_of(b"abcdef", 9, true, true, 5), Lines { lines: vec![], next: 9, more: false });
}

#[test]
fn a_tail_with_more_than_asked_returns_the_first_and_says_where_to_go_on() {
    let data = b"a\nb\nc\nd\n";
    let l = lines_of(data, 0, false, false, 2);
    assert_eq!(texts(&l), ["a", "b"]);
    assert_eq!((l.next, l.more), (4, true));
    let rest = lines_of(&data[l.next as usize..], l.next, false, false, 2);
    assert_eq!((texts(&rest), rest.next, rest.more), (vec!["c", "d"], 8, false));
}

#[test]
fn a_long_line_is_shortened_and_says_by_how_much() {
    let long = "x".repeat(MAX_LINE_CHARS + 5);
    let l = lines_of(format!("{long}\n").as_bytes(), 0, false, false, 5);
    assert!(l.lines[0].ends_with("…[5 more characters]"), "{}", &l.lines[0][MAX_LINE_CHARS..]);
    assert_eq!(l.lines[0].chars().filter(|c| *c == 'x').count(), MAX_LINE_CHARS);
}

async fn call(state: &AppState, caller: Option<&str>, body: Value) -> (StatusCode, Value) {
    let caller = caller.map(|uid| Extension(Caller::Agent { uid: uid.to_string() }));
    let req: WatchRequest = serde_json::from_value(body).unwrap();
    let resp = handle_agent_watch(State(state.clone()), caller, Json(req)).await;
    let status = resp.status();
    let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
    (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
}

fn append(state: &AppState, block: &str, text: &str) {
    if state.filestore.stat(block, OUTPUT_FILE).unwrap().is_none() {
        state.filestore.make_file(block, OUTPUT_FILE, FileMeta::default(), FileOpts::default()).unwrap();
    }
    state.filestore.append_data(block, OUTPUT_FILE, text.as_bytes()).unwrap();
}

fn lines(body: &Value) -> Vec<&str> {
    body["lines"].as_array().unwrap().iter().filter_map(|l| l.as_str()).collect()
}

#[tokio::test]
async fn a_watch_with_no_agent_token_is_refused() {
    let state = test_state();
    let (status, body) = call(&state, None, json!({ "agent": "anyone" })).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert!(body["error"].as_str().unwrap().contains("Agents watch acts as the calling agent"), "{body}");
}

#[tokio::test]
async fn replay_then_tail_returns_each_line_once_and_a_cursor_past_the_end_replays() {
    let state = test_state();
    let (_ws, tabs) = seed_workspace(&state, 1).await;
    seed_agent_block(&state, &tabs[0], "wt-caller").await;
    let block = seed_agent_block(&state, &tabs[0], "wt-target").await;

    // Written lines the watcher has not seen: the replay shows the last two.
    append(&state, &block, "l1\nl2\nl3\n");
    let (status, first) = call(&state, Some("wt-caller"), json!({ "agent": "wt-target", "max_lines": 2 })).await;
    assert_eq!(status, StatusCode::OK, "{first}");
    assert_eq!(lines(&first), ["l2", "l3"]);
    assert_eq!(first["more"], true);
    let next = first["next"].as_u64().unwrap();
    assert_eq!(next, "l1\nl2\nl3\n".len() as u64);

    // Nothing new: an empty answer with the same cursor.
    let (_, none) = call(&state, Some("wt-caller"), json!({ "agent": "wt-target", "after": next })).await;
    assert_eq!((lines(&none).len(), none["next"].clone()), (0, json!(next)));

    // A line half written is not shown; once finished it is, once.
    append(&state, &block, "l4\nl5-part");
    let (_, tail) = call(&state, Some("wt-caller"), json!({ "agent": "wt-target", "after": next })).await;
    assert_eq!(lines(&tail), ["l4"]);
    let next = tail["next"].as_u64().unwrap();
    append(&state, &block, "ial\n");
    let (_, tail) = call(&state, Some("wt-caller"), json!({ "agent": "wt-target", "after": next })).await;
    assert_eq!(lines(&tail), ["l5-partial"]);

    // The transcript restarted shorter than the cursor: a replay, and it says so.
    let (_, reset) = call(&state, Some("wt-caller"), json!({ "agent": "wt-target", "after": 9_999_999, "max_lines": 1 })).await;
    assert_eq!((reset["reset"].clone(), lines(&reset)), (json!(true), vec!["l5-partial"]));
}

/// `Agents transcript` takes an agent's name as written ("Korp" for the slug "korp"); `Agents watch` refused it as
/// an unknown agent and wanted the uid. Both read a name the same way now.
#[tokio::test]
async fn a_watch_takes_an_agents_name_in_any_letter_case() {
    let state = test_state();
    let (_ws, tabs) = seed_workspace(&state, 1).await;
    seed_agent_block(&state, &tabs[0], "wn-caller").await;
    let block = seed_agent_block(&state, &tabs[0], "wn-target").await;
    append(&state, &block, "only\n");
    let (status, body) = call(&state, Some("wn-caller"), json!({ "agent": "WN-Target" })).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(lines(&body), ["only"]);
    let (status, body) = call(&state, Some("wn-caller"), json!({ "agent": "nobody-here" })).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert!(body["error"].as_str().unwrap().contains("Agents list"), "the error says where to look: {body}");
}

#[tokio::test]
async fn a_wait_returns_when_a_line_arrives() {
    let state = test_state();
    let (_ws, tabs) = seed_workspace(&state, 1).await;
    seed_agent_block(&state, &tabs[0], "ww-caller").await;
    let block = seed_agent_block(&state, &tabs[0], "ww-target").await;
    append(&state, &block, "first\n");
    let (_, first) = call(&state, Some("ww-caller"), json!({ "agent": "ww-target" })).await;
    let next = first["next"].as_u64().unwrap();

    let writer = {
        let (state, block) = (state.clone(), block.clone());
        tokio::spawn(async move {
            tokio::time::sleep(std::time::Duration::from_millis(700)).await;
            append(&state, &block, "second\n");
        })
    };
    let started = std::time::Instant::now();
    let (_, waited) = call(&state, Some("ww-caller"), json!({ "agent": "ww-target", "after": next, "wait_seconds": 10 })).await;
    writer.await.unwrap();
    assert_eq!(lines(&waited), ["second"]);
    assert!(started.elapsed() < std::time::Duration::from_secs(8), "it did not wait out the whole time");
}

#[tokio::test]
async fn an_agent_that_never_ran_has_nothing_to_watch_and_says_how_to_run_it() {
    let state = test_state();
    let (_ws, tabs) = seed_workspace(&state, 1).await;
    seed_agent_block(&state, &tabs[0], "wn-caller").await;
    let mut def: crate::backend::storage::AgentDefinition = serde_json::from_value(json!({
        "id": "wn-fresh", "slug": "wn-fresh", "name": "Fresh", "icon": "robot", "provider": "claude",
        "description": "", "created_at": 1,
    }))
    .unwrap();
    state.mstore.agent_def_insert(&mut def).unwrap();
    let (status, body) = call(&state, Some("wn-caller"), json!({ "agent": "wn-fresh" })).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(body["note"].as_str().unwrap().contains("Agents start"), "{body}");
    assert_eq!(lines(&body).len(), 0);
}

/// A line longer than one read: the tail widens its read to reach the line's end, a replay widens its
/// window to start on a line, and a line past the scan limit is skipped with a marker; the cursor never
/// stops in front of a line or lands inside one.
#[tokio::test]
async fn a_line_longer_than_a_read_neither_stalls_a_tail_nor_splits_a_replay() {
    let state = test_state();
    let (_ws, tabs) = seed_workspace(&state, 1).await;
    seed_agent_block(&state, &tabs[0], "wl-caller").await;

    // A tail: a 600 KiB line, then a short one.
    let tail = seed_agent_block(&state, &tabs[0], "wl-tail").await;
    append(&state, &tail, &format!("{}
after
", "x".repeat(600 * 1024)));
    let (_, body) = call(&state, Some("wl-caller"), json!({ "agent": "wl-tail", "after": 0 })).await;
    let got = lines(&body);
    assert_eq!(got.len(), 2, "{} lines", got.len());
    assert!(got[0].starts_with("xxx") && got[0].ends_with("more characters]"));
    assert_eq!(got[1], "after");
    assert_eq!(body["next"].as_u64().unwrap(), (600 * 1024 + 1 + "after
".len()) as u64);

    // A replay whose last line is longer than the window: it starts on a line and next is the end.
    let replay = seed_agent_block(&state, &tabs[0], "wl-replay").await;
    append(&state, &replay, &format!("small
{}
", "y".repeat(300 * 1024)));
    let (_, body) = call(&state, Some("wl-caller"), json!({ "agent": "wl-replay" })).await;
    let got = lines(&body);
    assert_eq!(got[0], "small");
    assert!(got[1].starts_with("yyy"));
    let next = body["next"].as_u64().unwrap();
    append(&state, &replay, "more
");
    let (_, body) = call(&state, Some("wl-caller"), json!({ "agent": "wl-replay", "after": next })).await;
    assert_eq!(lines(&body), ["more"], "the follow-up does not return a fragment of the long line");

    // A line past the scan limit is skipped with a marker, and the next call is on the line after it.
    let huge = seed_agent_block(&state, &tabs[0], "wl-huge").await;
    append(&state, &huge, &format!("{}
after
", "z".repeat(2 * 1024 * 1024)));
    let (_, body) = call(&state, Some("wl-caller"), json!({ "agent": "wl-huge", "after": 0 })).await;
    assert!(lines(&body)[0].contains("too long to show and was skipped"), "{body}");
    let next = body["next"].as_u64().unwrap();
    let (_, body) = call(&state, Some("wl-caller"), json!({ "agent": "wl-huge", "after": next })).await;
    assert_eq!(lines(&body), ["after"]);
}

/// `more` counts the bytes past the window too: a watcher that drains while it is true reaches the end.
#[tokio::test]
async fn more_is_true_while_unread_bytes_remain_past_the_window() {
    let state = test_state();
    let (_ws, tabs) = seed_workspace(&state, 1).await;
    seed_agent_block(&state, &tabs[0], "wm-caller").await;
    let block = seed_agent_block(&state, &tabs[0], "wm-target").await;
    append(&state, &block, &format!("short
{}
last
", "x".repeat(600 * 1024)));
    let (_, first) = call(&state, Some("wm-caller"), json!({ "agent": "wm-target", "after": 0 })).await;
    assert_eq!(lines(&first), ["short"]);
    assert_eq!(first["more"], true, "two lines remain");
    let (_, second) = call(&state, Some("wm-caller"), json!({ "agent": "wm-target", "after": first["next"] })).await;
    assert_eq!(lines(&second).len(), 2);
    assert_eq!(second["more"], false);
}

/// A replay whose last line is longer than it looks back, and not finished: the cursor stands before that
/// line, so what follows is the line skipped whole and then the next one, never a piece of it.
#[tokio::test]
async fn a_replay_of_an_unfinished_huge_line_leaves_the_cursor_before_it() {
    let state = test_state();
    let (_ws, tabs) = seed_workspace(&state, 1).await;
    seed_agent_block(&state, &tabs[0], "wu-caller").await;
    let block = seed_agent_block(&state, &tabs[0], "wu-target").await;
    append(&state, &block, &format!("a
{}", "z".repeat(2 * 1024 * 1024)));
    let (_, replay) = call(&state, Some("wu-caller"), json!({ "agent": "wu-target" })).await;
    assert!(lines(&replay)[0].contains("older output was skipped"), "{replay}");
    assert_eq!(replay["next"], 2, "after the last line break, before the unfinished line");

    // Still being written: nothing to show yet, the cursor stays.
    let (_, wait) = call(&state, Some("wu-caller"), json!({ "agent": "wu-target", "after": 2 })).await;
    assert_eq!((lines(&wait).len(), wait["next"].clone()), (0, json!(2)));

    // The line ends and another follows: the huge one is skipped whole.
    append(&state, &block, "
end
");
    let (_, skipped) = call(&state, Some("wu-caller"), json!({ "agent": "wu-target", "after": 2 })).await;
    assert!(lines(&skipped)[0].contains("too long to show and was skipped"), "{skipped}");
    let (_, last) = call(&state, Some("wu-caller"), json!({ "agent": "wu-target", "after": skipped["next"] })).await;
    assert_eq!(lines(&last), ["end"]);
}

/// A defined agent's lines may be stored only in its global zone (single copy): that is what a pane
/// reads, so it is what a watch reads, and the block's own empty file is not mistaken for no transcript.
#[tokio::test]
async fn a_transcript_kept_only_in_the_agents_global_zone_is_watched() {
    let mut state = test_state();
    let global = std::sync::Arc::new(crate::backend::storage::filestore::FileStore::open_in_memory().unwrap());
    state.global_transcript_store = Some(global.clone());
    let (_ws, tabs) = seed_workspace(&state, 1).await;
    seed_agent_block(&state, &tabs[0], "wg-caller").await;
    seed_agent_block(&state, &tabs[0], "wg-target").await;
    let zone = "agent:wg-target:current";
    global.make_file(zone, OUTPUT_FILE, FileMeta::default(), FileOpts::default()).unwrap();
    global.append_data(zone, OUTPUT_FILE, b"g1\ng2\n").unwrap();

    let (_, first) = call(&state, Some("wg-caller"), json!({ "agent": "wg-target" })).await;
    assert_eq!(lines(&first), ["g1", "g2"], "{first}");
    global.append_data(zone, OUTPUT_FILE, b"g3\n").unwrap();
    let (_, tail) = call(&state, Some("wg-caller"), json!({ "agent": "wg-target", "after": first["next"] })).await;
    assert_eq!(lines(&tail), ["g3"]);
}

#[test]
fn a_watch_shows_no_value_srv_holds_secret_in_a_line_stored_before_it_was_known() {
    use crate::backend::transcript::withhold;
    let value = "canary-watch-7741-QrSt";
    let data = format!("{{\"n\":1,\"out\":\"env {value}\"}}\n{{\"n\":2}}\n");
    let before = lines_of(data.as_bytes(), 0, false, false, 10);
    assert!(before.lines[0].contains(value), "not registered yet: stored text is shown as stored");
    withhold::register(value);
    let after = lines_of(data.as_bytes(), 0, false, false, 10);
    assert_eq!(after.lines.len(), 2, "a line is replaced, never dropped, so the cursor still counts it");
    assert!(!after.lines[0].contains(value) && after.lines[0].contains(withhold::MARK), "{}", after.lines[0]);
    assert_eq!(after.next, before.next);
}

/// One finished turn as an old build wrote it: ten lines, six of them streaming fragments.
fn old_turn(n: usize) -> String {
    let ev = |event: Value| json!({ "type": "stream_event", "session_id": "s", "parent_tool_use_id": null, "event": event }).to_string();
    let id = format!("m{n}");
    let text = format!("answer {n}");
    let mut v = vec![
        json!({ "type": "system", "subtype": "init", "session_id": "s" }).to_string(),
        json!({ "type": "user", "session_id": "s", "message": { "role": "user", "content": format!("question {n}") } }).to_string(),
        ev(json!({ "type": "message_start", "message": { "id": id, "role": "assistant", "content": [] } })),
        ev(json!({ "type": "content_block_start", "index": 0, "content_block": { "type": "text", "text": "" } })),
        ev(json!({ "type": "content_block_delta", "index": 0, "delta": { "type": "text_delta", "text": "answer " } })),
        ev(json!({ "type": "content_block_delta", "index": 0, "delta": { "type": "text_delta", "text": n.to_string() } })),
        ev(json!({ "type": "content_block_stop", "index": 0 })),
        ev(json!({ "type": "message_stop" })),
    ];
    v.push(json!({ "type": "assistant", "session_id": "s", "message": { "id": id, "role": "assistant", "content": [{ "type": "text", "text": text }] } }).to_string());
    v.push(json!({ "type": "result", "session_id": "s", "subtype": "success" }).to_string());
    v.iter().map(|l| format!("{l}\n")).collect()
}

#[tokio::test]
async fn a_cursor_given_before_the_transcript_was_swapped_for_its_compact_form_still_fits() {
    use crate::backend::transcript::migrate::{migrate_zone, Options, Outcome};
    let state = test_state();
    let (_ws, tabs) = seed_workspace(&state, 1).await;
    seed_agent_block(&state, &tabs[0], "ws-caller").await;
    let block = seed_agent_block(&state, &tabs[0], "ws-target").await;
    append(&state, &block, &(old_turn(0) + &old_turn(1)));
    let (_, first) = call(&state, Some("ws-caller"), json!({ "agent": "ws-target" })).await;
    assert_eq!(lines(&first).len(), 20);
    let (next, gen) = (first["next"].as_u64().unwrap(), first["gen"].as_str().expect("an answer says which file it read").to_string());
    // The agent goes on; then the file is swapped for its compact form.
    append(&state, &block, &old_turn(2));
    let opts = Options { pause: std::time::Duration::ZERO, ..Options::default() };
    let report = migrate_zone(&state.filestore, &block, &opts, &std::sync::atomic::AtomicBool::new(false));
    assert!(matches!(report.outcome, Outcome::Swapped { .. }), "{:?}", report.outcome);

    let (_, moved) = call(&state, Some("ws-caller"), json!({ "agent": "ws-target", "after": next, "gen": gen })).await;
    assert_eq!(moved["reset"], false, "{moved}");
    assert_eq!(lines(&moved).len(), 4, "the third turn, compact: init, question, answer, result");
    assert!(lines(&moved)[1].contains("question 2") && !lines(&moved).iter().any(|l| l.contains("stream_event")), "{moved}");
    assert_ne!(moved["gen"].as_str().unwrap(), gen);
    // The new cursor goes on from there.
    let (_, none) = call(&state, Some("ws-caller"), json!({ "agent": "ws-target", "after": moved["next"], "gen": moved["gen"] })).await;
    assert_eq!(lines(&none).len(), 0);
    // A cursor of a file the record does not know (a generation that was never swapped) is a replay.
    let (_, unknown) = call(&state, Some("ws-caller"), json!({ "agent": "ws-target", "after": next, "gen": "no-such-generation" })).await;
    assert_eq!(unknown["reset"], true);
}

#[tokio::test]
async fn a_read_notices_that_the_file_was_swapped_while_it_was_read() {
    use crate::backend::transcript::migrate::{migrate_zone, Options, Outcome};
    let state = test_state();
    let (_ws, tabs) = seed_workspace(&state, 1).await;
    let block = seed_agent_block(&state, &tabs[0], "ws-target").await;
    append(&state, &block, &(old_turn(0) + &old_turn(1)));
    let src = Source::open(&state, &block).unwrap().expect("the transcript exists");
    let gen = src.gen.clone().expect("a transcript is counted");
    assert_eq!(src.gen_now().as_deref(), Some(gen.as_str()), "nothing changed yet");
    // The swap lands after the source was opened: the generation it was opened with is no longer the file's.
    let opts = Options { pause: std::time::Duration::ZERO, ..Options::default() };
    let report = migrate_zone(&state.filestore, &block, &opts, &std::sync::atomic::AtomicBool::new(false));
    assert!(matches!(report.outcome, Outcome::Swapped { .. }), "{:?}", report.outcome);
    assert!(src.gen_now().is_some_and(|g| g != gen), "a read that began before the swap must start over");
    // A fresh read is of the new file, and says so.
    let read = read_lines(&state, &block, None, None, 100).unwrap();
    assert_eq!(read.gen, src.gen_now());
}
