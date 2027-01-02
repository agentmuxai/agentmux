// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;
use serde_json::json;
use std::time::Instant;

const ZONE: &str = "agent:def-m:current";

fn line(v: Value) -> String {
    v.to_string()
}

fn ev(event: Value) -> String {
    line(json!({ "type": "stream_event", "session_id": "s", "parent_tool_use_id": null, "event": event }))
}

fn init() -> String {
    line(json!({ "type": "system", "subtype": "init", "session_id": "s" }))
}

fn user(text: &str) -> String {
    line(json!({ "type": "user", "session_id": "s", "message": { "role": "user", "content": text } }))
}

fn result() -> String {
    line(json!({ "type": "result", "session_id": "s", "subtype": "success" }))
}

fn assistant(id: &str, text: &str) -> String {
    line(json!({ "type": "assistant", "session_id": "s", "message": { "id": id, "role": "assistant", "content": [{ "type": "text", "text": text }] } }))
}

/// The fragments of one streamed text reply (not its complete line).
fn fragments(id: &str, text: &str) -> Vec<String> {
    let half = text.len() / 2;
    vec![
        ev(json!({ "type": "message_start", "message": { "id": id, "role": "assistant", "content": [] } })),
        ev(json!({ "type": "content_block_start", "index": 0, "content_block": { "type": "text", "text": "" } })),
        ev(json!({ "type": "content_block_delta", "index": 0, "delta": { "type": "text_delta", "text": &text[..half] } })),
        ev(json!({ "type": "content_block_delta", "index": 0, "delta": { "type": "text_delta", "text": &text[half..] } })),
        ev(json!({ "type": "content_block_stop", "index": 0 })),
        ev(json!({ "type": "message_stop" })),
    ]
}

/// A finished turn as an old build wrote it: the question, the fragments, the complete reply, the end.
fn old_turn(n: usize) -> Vec<String> {
    let id = format!("m{n}");
    let text = format!("answer number {n} with some words in it");
    let mut v = vec![init(), user(&format!("question {n}"))];
    v.extend(fragments(&id, &text));
    v.push(assistant(&id, &text));
    v.push(result());
    v
}

fn store(lines: &[String]) -> Arc<FileStore> {
    let fs = Arc::new(FileStore::open_in_memory().unwrap());
    fs.make_file(ZONE, "output", FileMeta::new(), FileOpts::default()).unwrap();
    fs.append_lines(ZONE, "output", join(lines).as_bytes()).unwrap();
    fs
}

fn join(lines: &[String]) -> String {
    lines.iter().map(|l| format!("{l}\n")).collect()
}

fn text(fs: &FileStore, name: &str) -> String {
    let size = fs.line_state(ZONE, name).unwrap().map_or(0, |s| s.size);
    String::from_utf8(fs.read_bytes_db(ZONE, name, 0, size).unwrap()).unwrap()
}

fn gen(fs: &FileStore) -> String {
    fs.line_state(ZONE, "output").unwrap().unwrap().counted.unwrap().gen
}

fn exists(fs: &FileStore, name: &str) -> bool {
    fs.line_state(ZONE, name).unwrap().is_some()
}

fn quick() -> Options {
    Options { pause: Duration::ZERO, ..Options::default() }
}

fn never() -> AtomicBool {
    AtomicBool::new(false)
}

fn old_transcript(turns: usize) -> Vec<String> {
    (0..turns).flat_map(old_turn).collect()
}

fn done(fs: &FileStore) -> Value {
    last_done(fs, ZONE).expect("a done record")
}

#[test]
fn a_transcript_with_fragments_becomes_its_compact_form() {
    let old = old_transcript(3);
    let fs = store(&old);
    let before = gen(&fs);
    let report = migrate_zone(&fs, ZONE, &quick(), &never());
    assert!(matches!(report.outcome, Outcome::Swapped { .. }), "{:?}", report.outcome);
    let (want, plan) = compact::compact_lines(&old, WindowEnd::Open);
    assert_eq!(text(&fs, "output"), join(&want));
    assert!(compact::no_fragments(&text(&fs, "output").lines().collect::<Vec<_>>()).is_ok());
    assert_ne!(gen(&fs), before, "readers of the old generation reopen");
    assert_eq!(fs.line_state(ZONE, "output").unwrap().unwrap().counted.unwrap().lines, want.len() as u64);
    assert_eq!(report.stats.dropped_fragments, plan.stats.dropped_fragments);
    assert_eq!((report.lines_before, report.lines_after), (old.len() as u64, want.len() as u64));
    assert!(!exists(&fs, NEXT) && !exists(&fs, NEXT_TSIDX));
    let d = done(&fs);
    assert_eq!(d["lines_before"], old.len());
    assert_eq!(d["lines_after"], want.len());
    assert_eq!(d["dropped_fragments"], 18);
    assert_eq!(d["gen_before"], before.as_str());
    assert_eq!(d["gen_after"], gen(&fs).as_str());
    assert_eq!(d["ok"], true);
}

#[test]
fn the_record_holds_counts_and_the_line_map_and_no_conversation_text() {
    let fs = store(&old_transcript(2));
    migrate_zone(&fs, ZONE, &quick(), &never());
    let consol = text(&fs, CONSOL);
    assert!(!consol.contains("answer number") && !consol.contains("question"));
    let map: Value = serde_json::from_str(consol.lines().next().unwrap()).unwrap();
    // Each turn is init, user, six fragments, the complete line, result: the fragments are lines 2 to 7 and 12 to 17.
    assert_eq!(map["runs"], json!([[2, 6, 0], [12, 6, 0]]));
    // New number = old number minus the dropped lines before it.
    let new_of = |old: u64| old - map["runs"].as_array().unwrap().iter().filter(|r| r[0].as_u64().unwrap() + r[1].as_u64().unwrap() <= old).map(|r| r[1].as_u64().unwrap()).sum::<u64>();
    let new_text = text(&fs, "output");
    let new_lines: Vec<&str> = new_text.lines().collect();
    assert!(new_lines[new_of(8) as usize].contains("\"assistant\""));
    assert!(new_lines[new_of(9) as usize].contains("\"result\""));
}

#[test]
fn receive_times_move_to_the_new_offsets_of_the_lines_they_stamped() {
    let old = old_transcript(2);
    let fs = store(&old);
    // A record at every line: the line number is the time.
    let mut at = 0;
    let mut stamps = String::new();
    for (i, l) in old.iter().enumerate() {
        stamps.push_str(&format!("{{\"off\":{at},\"ms\":{}}}\n", 1000 + i));
        at += l.len() + 1;
    }
    fs.make_file(ZONE, "output.tsidx", FileMeta::new(), FileOpts::default()).unwrap();
    fs.append_lines(ZONE, "output.tsidx", stamps.as_bytes()).unwrap();
    migrate_zone(&fs, ZONE, &quick(), &never());
    let new_text = text(&fs, "output");
    let new_stamps: Vec<(usize, i64)> = text(&fs, "output.tsidx")
        .lines()
        .map(|l| serde_json::from_str::<Value>(l).unwrap())
        .map(|v| (v["off"].as_u64().unwrap() as usize, v["ms"].as_i64().unwrap()))
        .collect();
    assert!(new_stamps.windows(2).all(|w| w[0].0 < w[1].0 && w[0].1 <= w[1].1), "{new_stamps:?}");
    for (off, _) in &new_stamps {
        assert!(*off == 0 || new_text.as_bytes()[off - 1] == b'\n', "a record points into the middle of a line");
    }
    // The complete reply of turn 0 (old line 8) was stamped 1008 and the fragments before it 1002..1007:
    // all of them collapse onto it, and the record kept is the nearest, its own.
    let reply = new_text.find("answer number 0").unwrap();
    let start = new_text[..reply].rfind('\n').map_or(0, |p| p + 1);
    assert!(new_stamps.contains(&(start, 1008)), "{new_stamps:?}");
}

#[test]
fn a_dry_run_reads_and_checks_everything_and_writes_nothing() {
    let old = old_transcript(3);
    let fs = store(&old);
    let (before, size) = (gen(&fs), text(&fs, "output"));
    let report = migrate_zone(&fs, ZONE, &Options { dry_run: true, ..quick() }, &never());
    assert_eq!(report.outcome, Outcome::DryRun);
    assert_eq!(report.stats.dropped_fragments, 18);
    assert_eq!(report.lines_before, old.len() as u64);
    assert_eq!((gen(&fs), text(&fs, "output")), (before, size));
    assert!(!exists(&fs, NEXT) && !exists(&fs, CONSOL));
}

#[test]
fn a_reply_in_progress_at_the_end_is_copied_as_it_is() {
    let mut old = old_transcript(2);
    let live = vec![init(), user("still going")];
    old.extend(live.clone());
    old.extend(fragments("live", "half an answer"));
    let fs = store(&old);
    let report = migrate_zone(&fs, ZONE, &quick(), &never());
    assert!(matches!(report.outcome, Outcome::Swapped { .. }), "{:?}", report.outcome);
    let new_text = text(&fs, "output");
    let tail: Vec<String> = live.into_iter().chain(fragments("live", "half an answer")).collect();
    assert!(new_text.ends_with(&join(&tail)), "the live window is kept as it was");
    assert_eq!(new_text.matches("stream_event").count(), 6, "only the live reply's fragments remain");
    // The pass covered up to the live reply's first line (`user`); `init` before it is a turn boundary.
    assert_eq!(done(&fs)["bytes_after"].as_i64().unwrap() as usize, new_text.len() - join(&tail[1..]).len());
    assert_eq!(done(&fs)["pending_fragments"], 0);
}

#[test]
fn a_reply_cut_off_before_its_complete_line_becomes_an_interrupted_line() {
    let mut old = vec![init(), user("hi")];
    old.extend(fragments("cut", "the reply that was cut"));
    old.push(result());
    let fs = store(&old);
    migrate_zone(&fs, ZONE, &quick(), &never());
    let new_text = text(&fs, "output");
    assert!(!new_text.contains("stream_event"));
    assert!(new_text.contains("interrupted") && new_text.contains("the reply that was cut"), "{new_text}");
    assert_eq!(fs.line_state(ZONE, "output").unwrap().unwrap().counted.unwrap().lines, 4);
    let map: Value = serde_json::from_str(text(&fs, CONSOL).lines().next().unwrap()).unwrap();
    assert_eq!(map["runs"], json!([[2, 6, 1]]), "six fragments stand where one interrupted line is");
}

#[test]
fn a_file_that_ends_in_a_torn_line_is_migrated_once_it_has_been_idle() {
    let old = old_transcript(3);
    let fs = store(&old);
    fs.append_data(ZONE, "output", b"{\"type\"").unwrap();
    // Just written: the end may still be being written, so the pass waits (and gives up, to try again later).
    let report = migrate_zone(&fs, ZONE, &quick(), &never());
    assert!(matches!(report.outcome, Outcome::Failed(_)), "{:?}", report.outcome);
    assert!(text(&fs, "output").ends_with("{\"type\""), "nothing changed");
    // Idle for the limit: the torn fragment is left out and the rest is the compact form.
    std::thread::sleep(Duration::from_millis(30));
    let opts = Options { settle_ms: 1, ..quick() };
    let report = migrate_zone(&fs, ZONE, &opts, &never());
    assert!(matches!(report.outcome, Outcome::Swapped { .. }), "{:?}", report.outcome);
    let (want, _) = compact::compact_lines(&old, WindowEnd::Open);
    assert_eq!(text(&fs, "output"), join(&want));
    assert_eq!(done(&fs)["ok"], true);
}

#[test]
fn windows_of_any_size_give_the_same_file() {
    let old = old_transcript(5);
    let whole = store(&old);
    migrate_zone(&whole, ZONE, &quick(), &never());
    for window_bytes in [1, 700, 3000] {
        let fs = store(&old);
        let opts = Options { window_bytes, max_tail: 1, ..quick() };
        let report = migrate_zone(&fs, ZONE, &opts, &never());
        assert!(matches!(report.outcome, Outcome::Swapped { .. }), "{window_bytes}: {:?}", report.outcome);
        assert_eq!(text(&fs, "output"), text(&whole, "output"), "window {window_bytes}");
        assert!(report.windows >= 2, "{window_bytes}: {}", report.windows);
    }
}

#[test]
fn a_second_pass_finds_nothing_to_do_until_a_fragment_is_appended() {
    let fs = store(&old_transcript(2));
    assert!(matches!(migrate_zone(&fs, ZONE, &quick(), &never()).outcome, Outcome::Swapped { .. }));
    let compact_text = text(&fs, "output");
    assert_eq!(migrate_zone(&fs, ZONE, &quick(), &never()).outcome, Outcome::AlreadyCompact);
    // A new build appends complete lines only: still compact.
    fs.append_lines(ZONE, "output", join(&[init(), user("later"), assistant("z", "fine"), result()]).as_bytes()).unwrap();
    assert_eq!(migrate_zone(&fs, ZONE, &quick(), &never()).outcome, Outcome::AlreadyCompact);
    // An old build appends a reply with fragments: the next pass removes them.
    let mut reply = vec![init(), user("from an old build")];
    reply.extend(fragments("o", "streamed"));
    reply.push(assistant("o", "streamed"));
    reply.push(result());
    fs.append_lines(ZONE, "output", join(&reply).as_bytes()).unwrap();
    let report = migrate_zone(&fs, ZONE, &quick(), &never());
    assert!(matches!(report.outcome, Outcome::Swapped { .. }), "{:?}", report.outcome);
    assert!(!text(&fs, "output").contains("stream_event"));
    assert!(text(&fs, "output").starts_with(&compact_text));
    assert_eq!(migrate_zone(&fs, ZONE, &quick(), &never()).outcome, Outcome::AlreadyCompact);
}

#[test]
fn a_stop_leaves_the_old_file_and_no_half_built_one() {
    let old = old_transcript(2);
    let fs = store(&old);
    let before = text(&fs, "output");
    let stop = AtomicBool::new(true);
    assert_eq!(migrate_zone(&fs, ZONE, &quick(), &stop).outcome, Outcome::Stopped);
    assert_eq!(text(&fs, "output"), before);
    assert!(!exists(&fs, NEXT) && !exists(&fs, NEXT_TSIDX) && !exists(&fs, CONSOL));
}

#[test]
fn a_leftover_half_built_file_from_a_crash_is_discarded() {
    let fs = store(&old_transcript(2));
    fs.make_file(ZONE, NEXT, FileMeta::new(), FileOpts::default()).unwrap();
    fs.append_lines(ZONE, NEXT, b"{\"type\":\"user\",\"half\":true}\n").unwrap();
    // Written to a moment ago: another pass is building it, and this one leaves it alone.
    assert_eq!(migrate_zone(&fs, ZONE, &quick(), &never()).outcome, Outcome::Busy);
    assert!(text(&fs, NEXT).contains("half"));
    // Untouched for longer than a pass takes between two windows: a crash's leftover.
    let report = migrate_zone(&fs, ZONE, &Options { busy_ms: 0, ..quick() }, &never());
    assert!(matches!(report.outcome, Outcome::Swapped { .. }), "{:?}", report.outcome);
    assert!(!text(&fs, "output").contains("half"));
    assert!(!exists(&fs, NEXT));
}

#[test]
fn a_pass_records_its_swap_hold_and_stays_under_the_hold_budget() {
    let fs = store(&old_transcript(3));
    let opts = quick();
    let reports = migrate_all(&fs, "agent:", &opts, &never());
    assert!(reports.iter().all(|r| matches!(r.outcome, Outcome::Swapped { .. })), "{reports:?}");
    let s = super::super::migrate_run::summarize(&reports, false, opts.hold_budget_ms);
    assert_eq!(s.swapped, 1);
    assert!(s.swap_bytes > 0, "the swap reports the bytes it moved");
    assert_eq!(
        s.swap_holds_over_budget, 0,
        "one pass over a small zone held the writer {:?} ms (budget {} ms): {:?}",
        s.swap_hold_max_ms, s.hold_budget_ms, s.over_budget_zones
    );
}

#[test]
fn a_zone_without_a_transcript_and_one_with_nothing_to_drop_are_left_alone() {
    let fs = Arc::new(FileStore::open_in_memory().unwrap());
    assert_eq!(migrate_zone(&fs, ZONE, &quick(), &never()).outcome, Outcome::Empty);
    let plain = vec![init(), user("a"), assistant("a", "b"), result()];
    let fs = store(&plain);
    let report = migrate_zone(&fs, ZONE, &quick(), &never());
    assert!(matches!(report.outcome, Outcome::Swapped { .. }));
    assert_eq!(text(&fs, "output"), join(&plain), "kept byte for byte");
    assert_eq!(report.stats.dropped_fragments, 0);
}

#[test]
fn a_pass_over_the_store_takes_each_agent_zone_and_survives_one_that_fails() {
    let fs = store(&old_transcript(1));
    let other = "agent:def-n:current";
    fs.make_file(other, "output", FileMeta::new(), FileOpts::default()).unwrap();
    fs.append_lines(other, "output", join(&old_transcript(1)).as_bytes()).unwrap();
    fs.make_file("block-1", "output", FileMeta::new(), FileOpts::default()).unwrap();
    fs.append_lines("block-1", "output", join(&old_transcript(1)).as_bytes()).unwrap();
    let reports = migrate_all(&fs, "agent:", &quick(), &never());
    assert_eq!(reports.len(), 2);
    assert!(reports.iter().all(|r| matches!(r.outcome, Outcome::Swapped { .. })));
    assert!(text(&fs, "output").contains("answer number 0"));
    // A block's own copy is not an agent zone: the per-channel pass is another step.
    let size = fs.line_state("block-1", "output").unwrap().unwrap().size;
    assert!(String::from_utf8(fs.read_bytes_db("block-1", "output", 0, size).unwrap()).unwrap().contains("stream_event"));
}

#[test]
fn the_live_window_keeps_its_receive_times() {
    let mut old = old_transcript(2);
    old.extend([init(), user("still going")]);
    old.extend(fragments("live", "half an answer"));
    let fs = store(&old);
    let mut at = 0;
    let mut stamps = String::new();
    let mut live_user = 0;
    for (i, l) in old.iter().enumerate() {
        if l.contains("still going") {
            live_user = at;
        }
        stamps.push_str(&format!("{{\"off\":{at},\"ms\":{}}}\n", 1000 + i));
        at += l.len() + 1;
    }
    fs.make_file(ZONE, "output.tsidx", FileMeta::new(), FileOpts::default()).unwrap();
    fs.append_lines(ZONE, "output.tsidx", stamps.as_bytes()).unwrap();
    let before_tail = text(&fs, "output")[..live_user].to_string();
    migrate_zone(&fs, ZONE, &quick(), &never());
    let new_text = text(&fs, "output");
    let start = new_text.find("still going").map(|p| new_text[..p].rfind('\n').map_or(0, |n| n + 1)).unwrap();
    assert!(start < before_tail.len(), "the earlier turns shrank");
    let new_stamps = text(&fs, "output.tsidx");
    let live_ms = 1000 + old.iter().position(|l| l.contains("still going")).unwrap();
    assert!(new_stamps.contains(&format!("{{\"off\":{start},\"ms\":{live_ms}}}")), "{new_stamps}");
    // Every record points at the start of a line.
    for l in new_stamps.lines() {
        let off = serde_json::from_str::<Value>(l).unwrap()["off"].as_u64().unwrap() as usize;
        assert!(off == 0 || new_text.as_bytes()[off - 1] == b'\n', "{l}");
    }
}

#[test]
fn the_map_takes_every_kept_line_and_its_byte_to_the_same_line_in_the_new_file() {
    use super::super::consol::maps;
    // An old file with blank lines in it (an old build wrote some), fragments, and an interrupted reply.
    let mut old = old_transcript(2);
    old.splice(1..1, [String::new()]);
    old.splice(12..12, [String::new(), String::new()]);
    let mut cut = vec![init(), user("cut off")];
    cut.extend(fragments("cut", "the reply that was cut"));
    cut.push(result());
    old.extend(cut);
    let fs = Arc::new(FileStore::open_in_memory().unwrap());
    fs.make_file(ZONE, "output", FileMeta::new(), FileOpts::default()).unwrap();
    fs.append_data(ZONE, "output", join(&old).as_bytes()).unwrap();
    assert!(super::super::counting::ensure_counted(&fs, ZONE, Duration::from_secs(5)));
    let old_text = join(&old);
    let report = migrate_zone(&fs, ZONE, &quick(), &never());
    assert!(matches!(report.outcome, Outcome::Swapped { .. }), "{:?}", report.outcome);
    let map = maps(&fs, ZONE).pop().expect("a map");
    let new_text = text(&fs, "output");
    let new_lines: Vec<&str> = new_text.lines().collect();
    let new_starts: Vec<usize> = new_text.split_inclusive('\n').scan(0, |at, l| { let s = *at; *at += l.len(); Some(s) }).collect();
    // Every kept line of the old file, by its counted number and by its byte.
    let (mut counted, mut at, mut kept) = (0u64, 0usize, 0);
    for raw in old_text.split_inclusive('\n') {
        let l = raw.trim_end_matches('\n');
        if !l.trim().is_empty() {
            if !l.contains("\"stream_event\"") {
                let new_line = map.line(counted) as usize;
                assert_eq!(new_lines[new_line], l, "line {counted}");
                assert_eq!(map.byte(at as i64) as usize, new_starts[new_line], "byte {at}");
                kept += 1;
            }
            counted += 1;
        }
        at += raw.len();
    }
    assert_eq!(kept, new_lines.len() - 1, "every new line but the interrupted one is a kept old line");
    assert_eq!(map.byte(old_text.len() as i64) as usize, new_text.len(), "the end of the old file is the end of the new");
    assert_eq!(map.line(counted) as usize, new_lines.len());
}

#[test]
fn the_snapshot_s_line_moves_with_the_swap() {
    let old = old_transcript(3);
    let fs = store(&old);
    // The pane was at the end of turn 2 (20 lines of 30) when it saved.
    fs.make_file(ZONE, "output.state.json", FileMeta::new(), FileOpts::default()).unwrap();
    fs.append_data(ZONE, "output.state.json", b"{\"schemaVersion\":2,\"highWaterMark\":20,\"sourceBlockId\":\"\"}").unwrap();
    migrate_zone(&fs, ZONE, &quick(), &never());
    let snap: Value = serde_json::from_str(&text(&fs, "output.state.json")).unwrap();
    // A turn of 10 old lines (6 of them fragments) is 4 new lines: two turns are 8.
    assert_eq!(snap["highWaterMark"], 8);
    assert_eq!(snap["schemaVersion"], 2, "nothing else in it changes");
    assert_eq!(text(&fs, "output").lines().nth(8).unwrap(), old[20], "the line the pane was about to show is the same line");
}

#[test]
fn a_dry_run_does_not_count_a_file_that_has_no_line_count() {
    let fs = Arc::new(FileStore::open_in_memory().unwrap());
    fs.make_file(ZONE, "output", FileMeta::new(), FileOpts::default()).unwrap();
    fs.append_data(ZONE, "output", join(&old_transcript(2)).as_bytes()).unwrap();
    // What a file written before the line count existed looks like: no epoch.
    fs.conn()
        .lock()
        .unwrap()
        .execute("UPDATE db_wave_file SET gen = NULL, lines = NULL, lines_size = NULL, lines_tail = NULL, lines_modts = NULL, lines_rev = NULL", [])
        .unwrap();
    let before = fs.line_state(ZONE, "output").unwrap().unwrap();
    assert!(before.counted.is_none(), "a legacy file has no epoch");
    let report = migrate_zone(&fs, ZONE, &Options { dry_run: true, ..quick() }, &never());
    assert_eq!(report.outcome, Outcome::DryRun);
    assert_eq!(report.bytes_before, before.size);
    let after = fs.line_state(ZONE, "output").unwrap().unwrap();
    assert!(after.counted.is_none(), "the preview started a count");
    assert_eq!(after.size, before.size);
    // The real pass counts it and migrates it.
    let report = migrate_zone(&fs, ZONE, &quick(), &never());
    assert!(matches!(report.outcome, Outcome::Swapped { .. }), "{:?}", report.outcome);
}

#[test]
fn a_cursor_in_the_copied_tail_moves_past_the_blank_lines_the_copy_leaves_out() {
    use crate::backend::transcript::consol::{chain, maps};
    // A legacy file that holds blank lines, in its finished turns and in the reply still in progress.
    let mut old = join(&old_transcript(2));
    let tail_start = old.len();
    old.push_str(&format!("\n{}\n \n{}\n\n", init(), user("still going")));
    let fs = Arc::new(FileStore::open_in_memory().unwrap());
    fs.make_file(ZONE, "output", FileMeta::new(), FileOpts::default()).unwrap();
    fs.append_data(ZONE, "output", old.as_bytes()).unwrap();
    let report = migrate_zone(&fs, ZONE, &quick(), &never());
    assert!(matches!(report.outcome, Outcome::Swapped { .. }), "{:?}", report.outcome);
    let new_text = text(&fs, "output");
    let all = maps(&fs, ZONE);
    let hops = chain(&all, &report_gen_before(&all), &gen(&fs)).expect("the swap is recorded");
    let at = |old_pos: usize| hops.iter().fold(old_pos as i64, |p, m| m.byte(p)) as usize;
    // The end of the old file is the end of the new one.
    assert_eq!(at(old.len()), new_text.len());
    // A position right after the blank line that follows `init` is the start of the next line.
    let second = old[tail_start..].find(&user("still going")).unwrap() + tail_start;
    assert!(new_text[at(second)..].starts_with(&user("still going")), "{}", &new_text[at(second)..]);
}

fn report_gen_before(all: &[crate::backend::transcript::consol::Map]) -> String {
    all.last().expect("a map").gen_before.clone()
}

fn bytes(fs: &FileStore, name: &str) -> Vec<u8> {
    let size = fs.line_state(ZONE, name).unwrap().map_or(0, |s| s.size);
    fs.read_bytes_db(ZONE, name, 0, size).unwrap()
}

#[test]
fn a_line_that_is_not_utf8_is_kept_byte_for_byte_and_the_lines_around_it_still_compact() {
    let (first, second) = (old_transcript(2), old_transcript(2));
    let stray: Vec<u8> = [b"{\"type\":\"x\",\"t\":\"".as_slice(), &[0xff, 0xfe, 0x80], b"\"}".as_slice()].concat();
    let mut old = join(&first).into_bytes();
    old.extend_from_slice(&stray);
    old.push(b'\n');
    old.extend_from_slice(join(&second).as_bytes());
    let fs = Arc::new(FileStore::open_in_memory().unwrap());
    fs.make_file(ZONE, "output", FileMeta::new(), FileOpts::default()).unwrap();
    fs.append_lines(ZONE, "output", &old).unwrap();
    let dry = migrate_zone(&fs, ZONE, &Options { dry_run: true, ..quick() }, &never());
    assert_eq!(dry.outcome, Outcome::DryRun, "a dry run plans it all the same");
    let report = migrate_zone(&fs, ZONE, &quick(), &never());
    assert!(matches!(report.outcome, Outcome::Swapped { .. }), "{:?}", report.outcome);
    let mut want = join(&compact::compact_lines(&first, WindowEnd::Open).0).into_bytes();
    want.extend_from_slice(&stray);
    want.push(b'\n');
    want.extend_from_slice(join(&compact::compact_lines(&second, WindowEnd::Open).0).as_bytes());
    assert_eq!(bytes(&fs, "output"), want);
    assert_eq!(report.stats.dropped_fragments, 4 * 6);
    assert_eq!(done(&fs)["ok"], true);
}

#[test]
fn a_reply_left_unfinished_before_a_line_that_is_not_utf8_does_not_rebuild_the_file_every_pass() {
    // A reply that stopped mid-stream, then a line that is not UTF-8, then the turn's end. The stretch before that line is
    // planned as if more could follow, and nothing ever will.
    let mut first = vec![init(), user("q")];
    first.extend(fragments("cut", "half of an answer"));
    let mut old = join(&first).into_bytes();
    old.extend_from_slice(&[0xff, 0xfe, b'\n']);
    old.extend_from_slice(join(&[result()]).as_bytes());
    old.extend_from_slice(join(&old_transcript(2)).as_bytes());
    let fs = Arc::new(FileStore::open_in_memory().unwrap());
    fs.make_file(ZONE, "output", FileMeta::new(), FileOpts::default()).unwrap();
    fs.append_lines(ZONE, "output", &old).unwrap();
    let report = migrate_zone(&fs, ZONE, &quick(), &never());
    assert!(matches!(report.outcome, Outcome::Swapped { .. }), "{:?}", report.outcome);
    assert_eq!(report.stats.pending_fragments, 0, "nothing after it can finish that reply");
    assert_eq!(report.stats.orphan_fragments, 6, "they are kept");
    assert_eq!(done(&fs)["pending_fragments"], 0);
    let compacted = gen(&fs);
    fs.append_lines(ZONE, "output", join(&[init(), user("more"), assistant("m9", "whole"), result()]).as_bytes()).unwrap();
    let again = migrate_zone(&fs, ZONE, &quick(), &never());
    assert_eq!(again.outcome, Outcome::AlreadyCompact, "lines that are already whole need no rewrite");
    assert_eq!(gen(&fs), compacted);
}

#[test]
fn a_stretch_with_no_turn_boundary_is_cut_where_no_reply_is_in_flight() {
    // Six replies after one init and no `result`: no turn boundary for the whole file.
    let mut old = vec![init(), user("q")];
    for i in 0..6 {
        old.extend(fragments(&format!("m{i}"), &format!("answer number {i} with some words in it")));
        old.push(assistant(&format!("m{i}"), &format!("answer number {i} with some words in it")));
    }
    let small = Options { window_bytes: 600, quiet_after_bytes: 600, max_window_bytes: 1200, max_tail: 0, ..quick() };
    let fs = store(&old);
    let report = migrate_zone(&fs, ZONE, &small, &never());
    assert!(matches!(report.outcome, Outcome::Swapped { .. }), "{:?}", report.outcome);
    assert!(report.windows > 1, "the file went through in several windows");
    assert_eq!(text(&fs, "output"), join(&compact::compact_lines(&old, WindowEnd::Open).0));
    assert_eq!(report.stats.dropped_fragments, 36);
    // The same file without the quiet cut cannot find a window: the zone is left as it was, and says why.
    let fs = store(&old);
    let report = migrate_zone(&fs, ZONE, &Options { quiet_after_bytes: i64::MAX, ..small }, &never());
    assert!(matches!(&report.outcome, Outcome::Failed(why) if why.contains("no turn boundary")), "{:?}", report.outcome);
    assert_eq!(text(&fs, "output"), join(&old));
}

#[test]
fn a_dry_run_plans_a_legacy_file_that_was_never_counted_and_writes_nothing() {
    let old = old_transcript(3);
    let fs = Arc::new(FileStore::open_in_memory().unwrap());
    fs.make_file(ZONE, "output", FileMeta::new(), FileOpts::default()).unwrap();
    fs.append_data(ZONE, "output", join(&old).as_bytes()).unwrap();
    let before = bytes(&fs, "output");
    let report = migrate_zone(&fs, ZONE, &Options { dry_run: true, ..quick() }, &never());
    assert_eq!(report.outcome, Outcome::DryRun);
    assert_eq!(report.stats.dropped_fragments, 18, "planned, not only sized");
    assert_eq!(bytes(&fs, "output"), before);
}

// ── Design 2: the in-place rewrite (SPEC_TRANSCRIPT_STORE_COMPACT_PASS_HOLD §4, §8) ──

#[test]
fn an_in_place_pass_keeps_the_compact_prefix_and_rewrites_only_its_end() {
    let fs = store(&old_transcript(2));
    assert!(matches!(migrate_zone(&fs, ZONE, &quick(), &never()).outcome, Outcome::Swapped { .. }));
    let prefix = text(&fs, "output");
    let g1 = gen(&fs);
    let turn = old_turn(9);
    fs.append_lines(ZONE, "output", join(&turn).as_bytes()).unwrap();
    let report = migrate_zone(&fs, ZONE, &quick(), &never());
    assert!(matches!(report.outcome, Outcome::Swapped { .. }), "{:?}", report.outcome);
    let after = text(&fs, "output");
    assert!(after.starts_with(&prefix), "the compact prefix changed");
    assert!(!after.contains("stream_event"), "{after}");
    assert_ne!(gen(&fs), g1);
    let d = done(&fs);
    assert_eq!(d["scope"], "window");
    assert_eq!(d["gen_before"], g1.as_str());
    assert_eq!(d["gen_after"], gen(&fs).as_str());
    assert_eq!(d["covered_before"].as_i64().unwrap(), prefix.len() as i64);
    assert_eq!(d["bytes_after"].as_i64().unwrap(), after.len() as i64, "no live window: the compact prefix is the file");
    assert!(!exists(&fs, NEXT) && !exists(&fs, NEXT_TSIDX), "the half-built file is gone");
    // One whole-file pass over the same lines gives the same file: the windowed result is the
    // compact form, not a different one (the property the research measured, §8(a)).
    let mut all = old_transcript(2);
    all.extend(turn);
    let twin = store(&all);
    migrate_zone(&twin, ZONE, &quick(), &never());
    assert_eq!(after, text(&twin, "output"));
}

#[test]
fn an_in_place_pass_leaves_a_reply_in_progress_alone() {
    let fs = store(&old_transcript(2));
    migrate_zone(&fs, ZONE, &quick(), &never());
    let before = text(&fs, "output");
    let g = gen(&fs);
    let mut live = vec![init(), user("still going")];
    live.extend(fragments("live", "half an answer"));
    fs.append_lines(ZONE, "output", join(&live).as_bytes()).unwrap();
    let report = migrate_zone(&fs, ZONE, &quick(), &never());
    assert_eq!(report.outcome, Outcome::AlreadyCompact, "a reply in progress is not rewritten");
    assert_eq!(text(&fs, "output"), format!("{before}{}", join(&live)));
    assert_eq!(gen(&fs), g, "nothing changed");
    // Its turn ends: the next pass compacts the turn's fragments.
    fs.append_lines(ZONE, "output", join(&[assistant("live", "half an answer"), result()]).as_bytes()).unwrap();
    let report = migrate_zone(&fs, ZONE, &quick(), &never());
    assert!(matches!(report.outcome, Outcome::Swapped { .. }), "{:?}", report.outcome);
    assert!(!text(&fs, "output").contains("stream_event"));
    assert!(text(&fs, "output").starts_with(&before), "the prefix is still the prefix");
}

#[test]
fn an_in_place_pass_compacts_a_quiet_cut_as_final() {
    let fs = store(&old_transcript(2));
    migrate_zone(&fs, ZONE, &quick(), &never());
    let prefix = text(&fs, "output");
    // No `result` and no `init`: the pass can only cut this stretch at a quiet line. Each complete
    // line differs from its own fragments, so `Open` would leave them where `Final` closes them.
    let mut stretch = Vec::new();
    for i in 0..8 {
        let id = format!("q{i}");
        stretch.extend(fragments(&id, &format!("fragment {i}")));
        stretch.push(assistant(&id, &format!("different {i}")));
    }
    // The turn ends: a boundary the pass reaches after the quiet cuts.
    stretch.push(result());
    fs.append_lines(ZONE, "output", join(&stretch).as_bytes()).unwrap();
    let opts = Options { window_bytes: 400, quiet_after_bytes: 400, max_window_bytes: 4000, max_tail: 0, ..quick() };
    let report = migrate_zone(&fs, ZONE, &opts, &never());
    assert!(matches!(report.outcome, Outcome::Swapped { .. }), "{:?}", report.outcome);
    let after = text(&fs, "output");
    assert!(after.starts_with(&prefix));
    assert!(!after.contains("stream_event"), "compacted as Open, the quiet cut would have kept the fragments");
    let (want, _) = compact::compact_lines(&stretch, WindowEnd::Final);
    assert_eq!(&after[prefix.len()..], join(&want));
}

#[test]
fn an_in_place_pass_moves_receive_times_and_the_pane_snapshot() {
    let old = old_transcript(2);
    let fs = store(&old);
    let mut at = 0;
    let mut stamps = String::new();
    for (i, l) in old.iter().enumerate() {
        stamps.push_str(&format!("{{\"off\":{at},\"ms\":{}}}\n", 1000 + i));
        at += l.len() + 1;
    }
    fs.make_file(ZONE, "output.tsidx", FileMeta::new(), FileOpts::default()).unwrap();
    fs.append_lines(ZONE, "output.tsidx", stamps.as_bytes()).unwrap();
    fs.make_file(ZONE, "output.state.json", FileMeta::new(), FileOpts::default()).unwrap();
    fs.append_data(ZONE, "output.state.json", format!("{{\"schemaVersion\":2,\"highWaterMark\":{}}}", old.len()).as_bytes()).unwrap();
    assert!(matches!(migrate_zone(&fs, ZONE, &quick(), &never()).outcome, Outcome::Swapped { .. }));
    let prefix = text(&fs, "output");
    let prefix_lines = fs.line_state(ZONE, "output").unwrap().unwrap().counted.unwrap().lines;
    // A finished turn, with a record at each of its lines.
    let turn = old_turn(7);
    fs.append_lines(ZONE, "output", join(&turn).as_bytes()).unwrap();
    let mut at = prefix.len();
    let mut new_stamps = String::new();
    for (i, l) in turn.iter().enumerate() {
        new_stamps.push_str(&format!("{{\"off\":{at},\"ms\":{}}}\n", 5000 + i));
        at += l.len() + 1;
    }
    fs.append_lines(ZONE, "output.tsidx", new_stamps.as_bytes()).unwrap();
    let report = migrate_zone(&fs, ZONE, &quick(), &never());
    assert!(matches!(report.outcome, Outcome::Swapped { .. }), "{:?}", report.outcome);
    let after = text(&fs, "output");
    let records: Vec<(usize, i64)> = text(&fs, "output.tsidx")
        .lines()
        .map(|l| serde_json::from_str::<Value>(l).unwrap())
        .map(|v| (v["off"].as_u64().unwrap() as usize, v["ms"].as_i64().unwrap()))
        .collect();
    assert!(records.windows(2).all(|w| w[0].0 <= w[1].0), "{records:?}");
    for (off, _) in &records {
        assert!(*off == 0 || after.as_bytes()[off - 1] == b'\n', "a record points into the middle of a line");
    }
    let reply = after.find("answer number 7").unwrap();
    let start = after[..reply].rfind('\n').map_or(0, |p| p + 1);
    assert!(records.contains(&(start, 5008)), "the complete line keeps its time: {records:?}");
    let snap: Value = serde_json::from_str(&text(&fs, "output.state.json")).unwrap();
    assert_eq!(snap["highWaterMark"], prefix_lines);
    assert_eq!(after.lines().nth(prefix_lines as usize).unwrap(), turn[0].as_str());
}

#[test]
fn an_in_place_pass_shortens_and_relabels_the_line_index_instead_of_rebuilding_it() {
    use crate::backend::blockcontroller::shell::indexing::{extend_output_idx, output_index, rebuild_output_idx};
    const H: i64 = crate::backend::blockcontroller::shell::indexing::OUTPUT_IDX_HEADER_LEN;
    let fs = store(&old_transcript(2));
    migrate_zone(&fs, ZONE, &quick(), &never());
    let state = fs.line_state(ZONE, "output").unwrap().unwrap();
    let (size, g) = (state.size, state.counted.unwrap().gen);
    assert!(rebuild_output_idx(&fs, ZONE, size as u64, Some(g)).is_some(), "an index to keep");
    let prefix_lines = fs.line_state(ZONE, "output").unwrap().unwrap().counted.unwrap().lines;
    // A finished turn (fragments to drop) and a reply still in progress (a raw live window), so
    // the index's prefix ends before the file does.
    let turn = old_turn(9);
    fs.append_lines(ZONE, "output", join(&turn).as_bytes()).unwrap();
    let mut live = vec![user("still going")];
    live.extend(fragments("live", "half an answer"));
    fs.append_lines(ZONE, "output", join(&live).as_bytes()).unwrap();
    let report = migrate_zone(&fs, ZONE, &quick(), &never());
    assert!(matches!(report.outcome, Outcome::Swapped { .. }), "{:?}", report.outcome);
    let d = done(&fs);
    let index = fs.read_file(ZONE, "output.idx").unwrap().expect("the index is kept");
    let header = u64::from_le_bytes(index[..8].try_into().unwrap());
    assert_eq!(header as i64, d["covered_before"].as_i64().unwrap(), "the index keeps the bytes before the rewrite");
    let meta = fs.meta_db(ZONE, "output.idx").unwrap().expect("metadata");
    assert_eq!(meta.get("for_gen").and_then(|v| v.as_str()), Some(gen(&fs).as_str()), "relabelled for the new generation");
    assert!(index.len() as i64 >= H);
    assert_eq!(((index.len() as i64 - H) / 8) as u64, prefix_lines, "one entry per kept line");
    assert!(output_index(&fs, ZONE).unwrap().fresh_lines.is_none(), "a prefix: not fresh until extended");
    // Extending costs the tail, and gives exactly what a whole-file rebuild would.
    let extended = extend_output_idx(&fs, ZONE).expect("the prefix extends");
    let extended_bytes = fs.read_file(ZONE, "output.idx").unwrap().unwrap();
    let state = fs.line_state(ZONE, "output").unwrap().unwrap();
    let rebuilt = rebuild_output_idx(&fs, ZONE, state.size as u64, Some(state.counted.unwrap().gen)).unwrap();
    assert_eq!(extended, rebuilt, "extended and rebuilt indexes differ");
    assert_eq!(fs.read_file(ZONE, "output.idx").unwrap().unwrap(), extended_bytes, "extend matches a rebuild byte for byte");
}

#[test]
fn an_in_place_pass_whose_boundary_record_undercounts_the_lines_builds_the_whole_file() {
    let fs = store(&old_transcript(2));
    assert!(matches!(migrate_zone(&fs, ZONE, &quick(), &never()).outcome, Outcome::Swapped { .. }));
    let prefix = text(&fs, "output");
    // A done record whose `lines_after` is one short: the in-place plan would seed the counter one
    // line behind and every later line number would be wrong. It cannot be verified from the
    // counter alone, so the pass's own total catches it and the whole file is built instead.
    let patched: Vec<String> = text(&fs, CONSOL)
        .lines()
        .map(|l| {
            let mut v: Value = serde_json::from_str(l).unwrap();
            if v["k"] == "done" {
                let n = v["lines_after"].as_u64().unwrap();
                v["lines_after"] = json!(n - 1);
            }
            v.to_string()
        })
        .collect();
    fs.write_file(ZONE, CONSOL, join(&patched).as_bytes()).unwrap();
    let turn = old_turn(9);
    fs.append_lines(ZONE, "output", join(&turn).as_bytes()).unwrap();
    let report = migrate_zone(&fs, ZONE, &quick(), &never());
    assert!(matches!(report.outcome, Outcome::Swapped { .. }), "{:?}", report.outcome);
    let d = done(&fs);
    assert!(d.get("covered_before").is_none(), "the whole file was built, not only its end: {d}");
    let after = text(&fs, "output");
    assert!(after.starts_with(&prefix), "the compact prefix is kept");
    assert!(!after.contains("stream_event"));
    // The seeded count is the file's own: what a whole-file pass over the same lines gives.
    let mut all = old_transcript(2);
    all.extend(turn);
    let twin = store(&all);
    migrate_zone(&twin, ZONE, &quick(), &never());
    assert_eq!(after, text(&twin, "output"));
    let counted = fs.line_state(ZONE, "output").unwrap().unwrap().counted.unwrap();
    assert_eq!(counted.lines, text(&twin, "output").lines().count() as u64);
}

#[test]
fn an_in_place_pass_whose_boundary_record_holds_pending_fragments_builds_the_whole_file() {
    let fs = store(&old_transcript(2));
    // A whole-file pass that cannot copy the live window (`max_tail: 0`) compacts a reply still in
    // progress as Open: its fragments are kept, and the done record says they are pending. They are
    // before `bytes_after`, so the boundary is not a place an in-place pass may start from.
    let mut live = vec![init(), user("still going")];
    live.extend(fragments("live", "half an answer"));
    fs.append_lines(ZONE, "output", join(&live).as_bytes()).unwrap();
    let opts = Options { max_tail: 0, ..quick() };
    assert!(matches!(migrate_zone(&fs, ZONE, &opts, &never()).outcome, Outcome::Swapped { .. }));
    let prefix = text(&fs, "output");
    let d = done(&fs);
    assert_eq!(d["pending_fragments"], 6, "the unfinished reply's fragments are pending: {d}");
    assert_eq!(d["bytes_after"].as_i64().unwrap(), prefix.len() as i64);
    assert_eq!(prefix.matches("\"stream_event\"").count(), 6, "they are before the boundary");
    // The reply finishes. An in-place pass over the appended lines alone would never see the
    // fragments before its boundary, so it builds the whole file and drops them.
    fs.append_lines(ZONE, "output", join(&[assistant("live", "half an answer"), result()]).as_bytes()).unwrap();
    let report = migrate_zone(&fs, ZONE, &opts, &never());
    assert!(matches!(report.outcome, Outcome::Swapped { .. }), "{:?}", report.outcome);
    let after = text(&fs, "output");
    assert!(!after.contains("\"stream_event\""), "the pending fragments are revisited and dropped");
    let d = done(&fs);
    assert_eq!(d["pending_fragments"], 0);
    assert!(d.get("covered_before").is_none(), "the whole file was built, not only its end: {d}");
    // The compact form a single whole-file pass over the same lines gives.
    let mut all = old_transcript(2);
    all.extend(live);
    all.push(assistant("live", "half an answer"));
    all.push(result());
    let twin = store(&all);
    migrate_zone(&twin, ZONE, &opts, &never());
    assert_eq!(after, text(&twin, "output"));
}

#[test]
fn a_zone_with_pending_fragments_that_nothing_was_appended_to_is_not_swapped_again() {
    let fs = store(&old_transcript(2));
    // A reply that never finishes (its agent stopped): the pass keeps its fragments, and the record says they are pending.
    let mut live = vec![init(), user("stopped mid reply")];
    live.extend(fragments("live", "half an answer"));
    fs.append_lines(ZONE, "output", join(&live).as_bytes()).unwrap();
    let opts = Options { max_tail: 0, ..quick() };
    assert!(matches!(migrate_zone(&fs, ZONE, &opts, &never()).outcome, Outcome::Swapped { .. }));
    assert_eq!(done(&fs)["pending_fragments"], 6);
    let (gen_then, text_then) = (gen(&fs), text(&fs, "output"));
    let consol_then = text(&fs, "output.consol");
    // Every later pass finds the same file and leaves it as it is (before, each one built and swapped the whole file again,
    // with the same bytes_after, and held the store for as long as the file is large).
    for _ in 0..3 {
        let report = migrate_zone(&fs, ZONE, &opts, &never());
        assert!(matches!(report.outcome, Outcome::AlreadyCompact), "{:?}", report.outcome);
    }
    assert_eq!(gen(&fs), gen_then, "the file was not swapped");
    assert_eq!(text(&fs, "output"), text_then);
    assert_eq!(text(&fs, "output.consol"), consol_then, "no record was written either");
    // The reply does finish: that is an append, and the next pass takes it.
    fs.append_lines(ZONE, "output", join(&[assistant("live", "half an answer"), result()]).as_bytes()).unwrap();
    let report = migrate_zone(&fs, ZONE, &opts, &never());
    assert!(matches!(report.outcome, Outcome::Swapped { .. }), "{:?}", report.outcome);
    assert!(!text(&fs, "output").contains("\"stream_event\""));
    assert_eq!(done(&fs)["pending_fragments"], 0);
}

#[test]
fn a_reply_that_never_finished_is_settled_once_a_later_reply_completes_or_the_zone_has_been_idle() {
    let fs = store(&old_transcript(2));
    let mut live = vec![init(), user("stopped mid reply")];
    live.extend(fragments("live", "half an answer"));
    fs.append_lines(ZONE, "output", join(&live).as_bytes()).unwrap();
    let opts = Options { max_tail: 0, ..quick() };
    assert!(matches!(migrate_zone(&fs, ZONE, &opts, &never()).outcome, Outcome::Swapped { .. }));
    assert_eq!(done(&fs)["pending_fragments"], 6, "the reply is still open: its fragments stay");
    // Not idle, nothing after it: left as it is (#50997).
    assert!(matches!(migrate_zone(&fs, ZONE, &opts, &never()).outcome, Outcome::AlreadyCompact));
    // The zone sits idle for the settle time: the reply is not going to finish, and the next pass closes it.
    std::thread::sleep(Duration::from_millis(30));
    let idle = Options { settle_ms: 1, ..opts.clone() };
    let report = migrate_zone(&fs, ZONE, &idle, &never());
    assert!(matches!(report.outcome, Outcome::Swapped { .. }), "{:?}", report.outcome);
    let settled = text(&fs, "output");
    assert!(!settled.contains("\"stream_event\""), "{settled}");
    assert!(settled.contains("half an answer") && settled.contains("interrupted"));
    assert_eq!(done(&fs)["pending_fragments"], 0);
    // And it stays settled.
    assert!(matches!(migrate_zone(&fs, ZONE, &idle, &never()).outcome, Outcome::AlreadyCompact));
}

#[test]
fn a_zone_that_keeps_growing_after_a_reply_that_never_finished_settles_it_at_the_next_completed_reply() {
    let fs = store(&old_transcript(2));
    let mut live = vec![init(), user("stopped mid reply")];
    live.extend(fragments("live", "half an answer"));
    fs.append_lines(ZONE, "output", join(&live).as_bytes()).unwrap();
    let opts = Options { max_tail: 0, ..quick() };
    assert!(matches!(migrate_zone(&fs, ZONE, &opts, &never()).outcome, Outcome::Swapped { .. }));
    assert_eq!(done(&fs)["pending_fragments"], 6);
    // The zone grows: another reply completes on the stream (its fragments are in the live file, not here).
    fs.append_lines(ZONE, "output", join(&[assistant("later", "the next answer")]).as_bytes()).unwrap();
    let report = migrate_zone(&fs, ZONE, &opts, &never());
    assert!(matches!(report.outcome, Outcome::Swapped { .. }), "{:?}", report.outcome);
    let settled = text(&fs, "output");
    assert!(!settled.contains("\"stream_event\""), "{settled}");
    assert!(settled.contains("half an answer") && settled.contains("the next answer"));
    assert_eq!(done(&fs)["pending_fragments"], 0, "no pending fragments are left to rebuild for");
    assert!(matches!(migrate_zone(&fs, ZONE, &opts, &never()).outcome, Outcome::AlreadyCompact));
}

#[test]
fn a_record_without_size_after_reads_the_swap_s_copied_tail_instead() {
    // What a record written before #50997 holds: bytes_after and tail_bytes, no size_after.
    let done = json!({ "bytes_after": 1000, "tail_bytes": 385 });
    assert_eq!(left_by_the_pass(&done, 1000), Some(1385));
    assert_eq!(left_by_the_pass(&json!({ "bytes_after": 1000, "tail_bytes": 385, "size_after": 1300 }), 1000), Some(1300));
    assert_eq!(left_by_the_pass(&json!({ "bytes_after": 1000 }), 1000), None);
}

#[test]
fn a_gap_larger_than_the_in_place_cap_builds_the_whole_file_and_the_next_pass_is_in_place() {
    let fs = store(&old_transcript(2));
    // The first pass makes the zone compact, so every later pass would be in place.
    assert!(matches!(migrate_zone(&fs, ZONE, &quick(), &never()).outcome, Outcome::Swapped { .. }));
    let prefix = text(&fs, "output");
    // The appends a pass would rewrite: many hours of turns, larger than the cap it is given.
    let gap: Vec<String> = (100..160).flat_map(old_turn).collect();
    let gap_bytes = join(&gap).len() as i64;
    assert!(gap_bytes > 64 << 10, "the gap is larger than the cap: {gap_bytes} bytes");
    fs.append_lines(ZONE, "output", join(&gap).as_bytes()).unwrap();
    let opts = Options { max_compacted_bytes: 64 << 10, ..quick() };
    let report = migrate_zone(&fs, ZONE, &opts, &never());
    assert!(matches!(report.outcome, Outcome::Swapped { .. }), "{:?}", report.outcome);
    assert!(report.swap_hold_ms <= opts.hold_budget_ms, "one transaction held the writer {} ms", report.swap_hold_ms);
    let after = text(&fs, "output");
    assert!(after.starts_with(&prefix), "the compact prefix is kept");
    assert!(!after.contains("\"stream_event\""), "the gap is compacted");
    let d = done(&fs);
    assert!(d.get("covered_before").is_none(), "the whole file was built, not only its end: {d}");
    assert_eq!(d["pending_fragments"], 0);
    // The whole file, not a capped part of the gap: a single pass over the same lines gives it.
    let mut all = old_transcript(2);
    all.extend(gap);
    let twin = store(&all);
    migrate_zone(&twin, ZONE, &quick(), &never());
    assert_eq!(after, text(&twin, "output"));
    // The next pass is in place again: only the end is rewritten.
    fs.append_lines(ZONE, "output", join(&old_turn(7)).as_bytes()).unwrap();
    let report = migrate_zone(&fs, ZONE, &quick(), &never());
    assert!(matches!(report.outcome, Outcome::Swapped { .. }), "{:?}", report.outcome);
    assert_eq!(done(&fs)["scope"], "window");
    assert!(!text(&fs, "output").contains("\"stream_event\""));
}

#[test]
fn a_large_exchange_waits_until_no_conversation_is_being_written() {
    let old = old_transcript(3);
    let dir = tempfile::tempdir().unwrap();
    let fs = Arc::new(FileStore::open(&dir.path().join("filestore.db")).unwrap());
    fs.make_file(ZONE, "output", FileMeta::new(), FileOpts::default()).unwrap();
    fs.append_lines(ZONE, "output", join(&old).as_bytes()).unwrap();
    let busy = Options { quiet_ms: 3_600_000, busy_swap_max: 100, ..quick() };
    let report = migrate_zone(&fs, ZONE, &busy, &never());
    assert_eq!(report.outcome, Outcome::Deferred);
    assert_eq!(text(&fs, "output"), join(&old), "the file is as it was");
    assert!(!exists(&fs, NEXT) && !exists(&fs, NEXT_TSIDX), "nothing was built");
    // A small file is exchanged while agents write; so is a large one once the store has been quiet.
    let quiet = Options { quiet_ms: 1, ..busy.clone() };
    std::thread::sleep(Duration::from_millis(20));
    assert!(matches!(migrate_zone(&fs, ZONE, &quiet, &never()).outcome, Outcome::Swapped { .. }));
    fs.append_lines(ZONE, "output", join(&old_turn(9)).as_bytes()).unwrap();
    let report = migrate_zone(&fs, ZONE, &busy, &never());
    assert!(matches!(report.outcome, Outcome::Swapped { .. }), "an in-place pass does not wait: {:?}", report.outcome);
}

#[test]
fn one_pass_exchanges_every_large_history_of_an_idle_store() {
    let other = "agent:def-n:current";
    let fs = store(&old_transcript(3));
    fs.make_file(other, "output", FileMeta::new(), FileOpts::default()).unwrap();
    fs.append_lines(other, "output", join(&old_transcript(3)).as_bytes()).unwrap();
    // Both were last written long ago.
    fs.conn().lock().unwrap().execute("UPDATE db_wave_file SET modts = 1000, lines_modts = 1000", []).unwrap();
    fs.drop_cache_for_test();
    let opts = Options { quiet_ms: 3_600_000, busy_swap_max: 100, ..quick() };
    let reports = migrate_all(&fs, "agent:", &opts, &never());
    assert_eq!(reports.len(), 2, "{reports:?}");
    assert!(reports.iter().all(|r| matches!(r.outcome, Outcome::Swapped { .. })), "the first exchange is no one else being busy: {reports:?}");
}

/// Finished turns with no fragment in them: nothing for a rewrite to drop.
fn clean_turns(turns: usize) -> Vec<String> {
    (0..turns).flat_map(|n| vec![init(), user(&format!("question {n}")), assistant(&format!("c{n}"), &format!("answer {n}")), result()]).collect()
}

#[test]
fn a_large_file_with_nothing_to_drop_is_recorded_and_not_rewritten() {
    let lines = clean_turns(20);
    let fs = store(&lines);
    let before = gen(&fs);
    // Just written, so an exchange would have to wait.
    let opts = Options { quiet_ms: 3_600_000, busy_swap_max: 100, ..quick() };
    let report = migrate_zone(&fs, ZONE, &opts, &never());
    assert_eq!(report.outcome, Outcome::Kept);
    assert_eq!(text(&fs, "output"), join(&lines), "not a byte changed");
    assert_eq!(gen(&fs), before, "readers keep their positions");
    assert!(!exists(&fs, NEXT) && !exists(&fs, NEXT_TSIDX), "nothing was built");
    let d = done(&fs);
    assert_eq!(d["kept"], true);
    assert_eq!(d["bytes_after"], join(&lines).len() as i64);
    assert_eq!(d["lines_after"], lines.len() as u64);
    assert_eq!(d["pending_fragments"], 0);
    assert!(crate::backend::transcript::consol::maps(&fs, ZONE).is_empty(), "no position moved, so there is no map");
    assert_eq!(migrate_zone(&fs, ZONE, &opts, &never()).outcome, Outcome::AlreadyCompact);
    // A turn appended with fragments is compacted in place, after what was kept.
    fs.append_lines(ZONE, "output", join(&old_turn(99)).as_bytes()).unwrap();
    let report = migrate_zone(&fs, ZONE, &opts, &never());
    assert!(matches!(report.outcome, Outcome::Swapped { .. }), "{:?}", report.outcome);
    let after = text(&fs, "output");
    assert!(after.starts_with(&join(&lines)) && !after.contains("\"stream_event\""));
}

#[test]
fn a_file_that_looks_clean_but_ends_in_a_fragment_is_not_recorded_as_clean_to_its_end() {
    let clean = clean_turns(20);
    let mut lines = clean.clone();
    lines.push(user("the last question"));
    lines.extend(fragments("last", "a reply that has not finished yet"));
    let fs = store(&lines);
    let opts = Options { busy_swap_max: 100, ..quick() };
    assert_eq!(migrate_zone(&fs, ZONE, &opts, &never()).outcome, Outcome::Kept);
    assert_eq!(text(&fs, "output"), join(&lines), "the unfinished reply is all there");
    assert_eq!(done(&fs)["bytes_after"], join(&clean).len() as i64, "compact only up to the last turn boundary");
    // The reply finishes: the next pass reads from the boundary and drops its fragments.
    fs.append_lines(ZONE, "output", join(&[assistant("last", "a reply that has not finished yet"), result()]).as_bytes()).unwrap();
    let report = migrate_zone(&fs, ZONE, &opts, &never());
    assert!(matches!(report.outcome, Outcome::Swapped { .. }), "{:?}", report.outcome);
    let after = text(&fs, "output");
    assert!(after.starts_with(&join(&clean)) && !after.contains("\"stream_event\""));
}

#[test]
fn a_kept_file_with_a_long_unfinished_reply_is_measured_again_when_the_reply_finishes() {
    let text_of_reply = "a long answer ".repeat(300);
    let mut lines = clean_turns(20);
    lines.push(user("the last question"));
    lines.extend(fragments("last", &text_of_reply));
    let fs = store(&lines);
    // `max_tail: 0`: the unfinished reply is too long to be left as the live window, so the measure plans it too.
    let opts = Options { max_tail: 0, busy_swap_max: 100, ..quick() };
    assert_eq!(migrate_zone(&fs, ZONE, &opts, &never()).outcome, Outcome::Kept);
    assert_eq!(text(&fs, "output"), join(&lines), "not a byte changed");
    let d = done(&fs);
    assert_eq!(d["bytes_after"], join(&lines).len() as i64, "the fragments are before the boundary");
    assert_eq!(d["pending_fragments"], 6, "so they are recorded as pending: {d}");
    assert_eq!(migrate_zone(&fs, ZONE, &opts, &never()).outcome, Outcome::AlreadyCompact, "nothing was appended");
    // The reply finishes: its fragments are now worth a rewrite, and the pass sees them.
    fs.append_lines(ZONE, "output", join(&[assistant("last", &text_of_reply), result()]).as_bytes()).unwrap();
    let report = migrate_zone(&fs, ZONE, &opts, &never());
    assert!(matches!(report.outcome, Outcome::Swapped { .. }), "{:?}", report.outcome);
    assert!(!text(&fs, "output").contains("\"stream_event\""));
    assert_eq!(done(&fs)["pending_fragments"], 0);
}

#[test]
fn a_file_with_little_to_drop_in_its_last_turn_is_kept_whole() {
    let mut lines = clean_turns(200);
    lines.extend(old_turn(1));
    let fs = store(&lines);
    let opts = Options { busy_swap_max: 100, ..quick() };
    assert_eq!(migrate_zone(&fs, ZONE, &opts, &never()).outcome, Outcome::Kept);
    assert_eq!(text(&fs, "output"), join(&lines), "nothing is lost");
    assert!(done(&fs)["would_drop_fragments"].as_u64().unwrap() > 0, "the last turn was read");
}

#[test]
fn a_file_over_the_running_limit_is_not_exchanged_however_quiet_the_store_is() {
    let old = old_transcript(3);
    let fs = store(&old);
    let opts = Options { busy_swap_max: 100, max_running_swap: 200, ..quick() };
    let first = migrate_zone(&fs, ZONE, &opts, &never());
    assert_eq!(first.outcome, Outcome::TooLarge);
    assert_eq!(text(&fs, "output"), join(&old), "the file is as it was");
    assert!(!exists(&fs, NEXT) && !exists(&fs, NEXT_TSIDX), "nothing was built");
    let again = migrate_zone(&fs, ZONE, &opts, &never());
    assert_eq!(again.outcome, Outcome::TooLarge);
    assert_eq!(again.windows, 0, "it is not read again while it has not changed much");
    // Without the limit it is exchanged: the note does not hold it back.
    assert!(matches!(migrate_zone(&fs, ZONE, &quick(), &never()).outcome, Outcome::Swapped { .. }));
}

#[test]
fn a_pass_stands_back_while_another_caller_waits_for_the_writer() {
    let dir = tempfile::tempdir().unwrap();
    let fs = Arc::new(FileStore::open(&dir.path().join("filestore.db")).unwrap());
    let held = fs.lock_conn();
    let second = {
        let fs = Arc::clone(&fs);
        std::thread::spawn(move || drop(fs.lock_conn()))
    };
    let deadline = Instant::now() + Duration::from_secs(10);
    while fs.waiters() == 0 && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(1));
    }
    assert_eq!(fs.waiters(), 1, "the second caller is waiting");
    let stood_back = {
        let fs = Arc::clone(&fs);
        std::thread::spawn(move || {
            let asked = Instant::now();
            yield_to_others(&fs, &quick());
            asked.elapsed()
        })
    };
    std::thread::sleep(Duration::from_millis(100));
    drop(held);
    second.join().unwrap();
    assert!(stood_back.join().unwrap() >= Duration::from_millis(50), "the step waited for the caller ahead of it");
    assert_eq!(fs.waiters(), 0);
}

#[test]
fn an_append_is_cut_into_runs_of_whole_lines() {
    let text = b"aaaa\nbb\ncccccccccc\nd\n";
    let steps: Vec<&[u8]> = line_steps(text, 8).collect();
    assert_eq!(steps, [b"aaaa\nbb\n".as_slice(), b"cccccccccc\n", b"d\n"]);
    assert_eq!(steps.concat(), text);
}

#[test]
fn appends_that_grow_past_the_cap_while_the_pass_runs_build_the_whole_file() {
    let fs = store(&old_transcript(2));
    // The first pass makes the zone compact, so the next one starts in place.
    assert!(matches!(migrate_zone(&fs, ZONE, &quick(), &never()).outcome, Outcome::Swapped { .. }));
    let prefix = text(&fs, "output");
    assert!(fs.stat(ZONE, NEXT).unwrap().is_none());
    // A settled turn well under the cap: the pass takes the in-place branch.
    let start = old_turn(100);
    fs.append_lines(ZONE, "output", join(&start).as_bytes()).unwrap();
    let opts = Options { max_compacted_bytes: 64 << 10, pause: Duration::from_millis(25), ..Options::default() };
    // Turns appended while the pass runs, over the cap by themselves. The writer waits for
    // `output.next` (made only after the pass commits to the in-place rewrite and passed the cap
    // check at its start), so the growth lands while the build is still reading windows: the
    // boundary cannot move through one transaction that small, and the pass builds the whole file.
    let gap: Vec<String> = (200..260).flat_map(old_turn).collect();
    assert!(join(&gap).len() as i64 > opts.max_compacted_bytes, "the appends outgrow the cap");
    let writer = {
        let fs = Arc::clone(&fs);
        let appended = gap.clone();
        std::thread::spawn(move || {
            let deadline = Instant::now() + Duration::from_secs(10);
            while Instant::now() < deadline && fs.stat(ZONE, NEXT).unwrap().is_none() {
                std::thread::sleep(Duration::from_millis(1));
            }
            assert!(fs.stat(ZONE, NEXT).unwrap().is_some(), "the pass never started an in-place build");
            fs.append_lines(ZONE, "output", join(&appended).as_bytes()).unwrap();
        })
    };
    let report = migrate_zone(&fs, ZONE, &opts, &never());
    writer.join().unwrap();
    assert!(matches!(report.outcome, Outcome::Swapped { .. }), "{:?}", report.outcome);
    assert!(report.swap_hold_ms <= opts.hold_budget_ms, "one transaction held the writer {} ms", report.swap_hold_ms);
    let d = done(&fs);
    assert!(d.get("covered_before").is_none(), "the whole file was built, not only its end: {d}");
    assert_eq!(d["pending_fragments"], 0);
    let after = text(&fs, "output");
    assert!(after.starts_with(&prefix), "the compact prefix is kept");
    assert!(!after.contains("\"stream_event\""), "the appends that arrived mid-pass are compacted");
    // The whole file, including the appends that arrived while the pass ran: a single pass over
    // the same lines gives the same bytes.
    let mut all = old_transcript(2);
    all.extend(start);
    all.extend(gap);
    let twin = store(&all);
    migrate_zone(&twin, ZONE, &quick(), &never());
    assert_eq!(after, text(&twin, "output"));
    // The next pass is in place again.
    fs.append_lines(ZONE, "output", join(&old_turn(7)).as_bytes()).unwrap();
    let report = migrate_zone(&fs, ZONE, &quick(), &never());
    assert!(matches!(report.outcome, Outcome::Swapped { .. }), "{:?}", report.outcome);
    assert_eq!(done(&fs)["scope"], "window");
}

/// One pass over a store whose boundary record was written before `stamps_at` existed: the pass has
/// to find the sidecar byte itself. `strip` removes the field; both runs must end byte for byte the
/// same.
fn legacy_stamps_pass(strip: bool) -> (String, String) {
    let fs = store(&old_transcript(2));
    fs.make_file(ZONE, "output.tsidx", FileMeta::new(), FileOpts::default()).unwrap();
    fs.append_lines(ZONE, "output.tsidx", b"{\"off\":0,\"ms\":11}\n").unwrap();
    assert!(matches!(migrate_zone(&fs, ZONE, &quick(), &never()).outcome, Outcome::Swapped { .. }));
    // A finished turn, with a receive-time record for each of its lines.
    let turn = old_turn(7);
    let start = fs.line_state(ZONE, "output").unwrap().unwrap().size;
    fs.append_lines(ZONE, "output", join(&turn).as_bytes()).unwrap();
    let mut at = start;
    let mut stamps = String::new();
    for (i, l) in turn.iter().enumerate() {
        stamps.push_str(&format!("{{\"off\":{at},\"ms\":{}}}\n", 7000 + i));
        at += l.len() as i64 + 1;
    }
    fs.append_lines(ZONE, "output.tsidx", stamps.as_bytes()).unwrap();
    if strip {
        let patched: Vec<String> = text(&fs, CONSOL)
            .lines()
            .map(|l| {
                let mut v: Value = serde_json::from_str(l).unwrap();
                if v["k"] == "done" {
                    v.as_object_mut().unwrap().remove("stamps_at");
                }
                v.to_string()
            })
            .collect();
        fs.write_file(ZONE, CONSOL, join(&patched).as_bytes()).unwrap();
    }
    let report = migrate_zone(&fs, ZONE, &quick(), &never());
    assert!(matches!(report.outcome, Outcome::Swapped { .. }), "strip={strip}: {:?}", report.outcome);
    assert!(done(&fs)["stamps_at"].as_i64().unwrap() > 0, "the pass records where the live window starts");
    (text(&fs, "output"), text(&fs, "output.tsidx"))
}

#[test]
fn a_boundary_record_without_stamps_at_finds_the_sidecar_byte_the_record_would_have_given() {
    assert_eq!(legacy_stamps_pass(true), legacy_stamps_pass(false), "the scan and the recorded byte agree");
}

#[test]
fn the_sidecar_scan_finds_a_record_past_the_first_chunk() {
    let fs = store(&old_transcript(1));
    fs.make_file(ZONE, "output.tsidx", FileMeta::new(), FileOpts::default()).unwrap();
    // Records whose length varies, so one of them straddles the 1 MiB chunk boundary.
    let mut filler = String::new();
    for i in 1..=80_000u64 {
        filler.push_str(&format!("{{\"off\":0,\"ms\":{i}}}\n"));
    }
    fs.append_lines(ZONE, "output.tsidx", filler.as_bytes()).unwrap();
    let last = "{\"off\":5000,\"ms\":99}\n";
    fs.append_lines(ZONE, "output.tsidx", last.as_bytes()).unwrap();
    let size = fs.line_state(ZONE, "output.tsidx").unwrap().unwrap().size;
    assert!(size > 1 << 20, "the sidecar spans more than one chunk: {size}");
    assert_eq!(sidecar_at(&fs, ZONE, 5000).unwrap(), size - last.len() as i64);
    assert_eq!(sidecar_at(&fs, ZONE, 0).unwrap(), 0, "the first record is at byte 0");
    assert_eq!(sidecar_at(&fs, ZONE, 6000).unwrap(), size, "no record: the sidecar's end");
}

#[test]
fn the_scan_of_a_long_gap_stops_when_asked_pauses_between_chunks_and_finds_a_mark_across_two() {
    const CHUNK: usize = 8 << 20;
    let whole_line = |n: usize| format!("{{\"type\":\"x\",\"pad\":\"{}\"}}", "a".repeat(n));
    // Three chunks of whole lines with no fragment in them.
    let lines: Vec<String> = (0..17).map(|_| whole_line(1 << 20)).collect();
    let fs = store(&lines);
    let size = fs.line_state(ZONE, "output").unwrap().unwrap().size;
    assert!(size > 2 * CHUNK as i64);

    assert_eq!(no_fragment_between(&fs, ZONE, 0, size, &quick(), &never()), Compact::Yes);
    assert_eq!(no_fragment_between(&fs, ZONE, 0, size, &quick(), &AtomicBool::new(true)), Compact::Stopped, "a stop is seen before the next chunk");
    let limit = Options { already_scan_bytes: size - 1, ..quick() };
    assert_eq!(no_fragment_between(&fs, ZONE, 0, size, &limit, &never()), Compact::No, "a gap past the limit is not read at all");

    // The pause is taken between chunks, not after the last one.
    let slow = Options { pause: Duration::from_millis(40), ..quick() };
    let at = Instant::now();
    assert_eq!(no_fragment_between(&fs, ZONE, 0, size, &slow, &never()), Compact::Yes);
    let chunks = (size as usize).div_ceil(CHUNK);
    assert!(at.elapsed() >= Duration::from_millis(40 * (chunks as u64 - 1)), "paused between {chunks} chunks: {:?}", at.elapsed());

    // A mark that starts five bytes before the end of the first chunk and ends in the second is found.
    let mark = "\"stream_event\"";
    let head = "{\"k\":";
    let pad = " ".repeat(CHUNK - 5 - head.len());
    let straddling = vec![format!("{head}{pad}{mark}}}"), whole_line(1 << 20)];
    let fs = store(&straddling);
    let size = fs.line_state(ZONE, "output").unwrap().unwrap().size;
    let first = fs.read_bytes_db(ZONE, "output", (CHUNK - 5) as i64, mark.len() as i64).unwrap();
    assert_eq!(first, mark.as_bytes(), "the mark begins five bytes before the chunk ends");
    assert_eq!(no_fragment_between(&fs, ZONE, 0, size, &quick(), &never()), Compact::No);
}

#[test]
fn a_pass_asked_to_stop_while_it_reads_a_long_gap_ends_as_stopped_and_writes_nothing() {
    let fs = store(&old_transcript(2));
    assert!(matches!(migrate_zone(&fs, ZONE, &quick(), &never()).outcome, Outcome::Swapped { .. }));
    fs.append_lines(ZONE, "output", join(&[init(), user("later"), assistant("z", "fine"), result()]).as_bytes()).unwrap();
    let before = text(&fs, "output");
    let report = migrate_zone(&fs, ZONE, &quick(), &AtomicBool::new(true));
    assert_eq!(report.outcome, Outcome::Stopped);
    assert_eq!(text(&fs, "output"), before);
    assert!(!exists(&fs, "output.next"));
}

// ---- ACP chunk coalescing: incremental, lossless -------------------------------------------------

fn acp_update(u: Value) -> String {
    line(json!({ "jsonrpc": "2.0", "method": "session/update", "params": { "sessionId": "x", "update": u } }))
}

fn acp_chunk(kind: &str, text: &str) -> String {
    acp_update(json!({ "sessionUpdate": kind, "content": { "type": "text", "text": text } }))
}

/// A turn of an ACP harness: the question, a few thought chunks, the reply in `pieces` chunks, a tool call and its
/// update, the answer. With `closed` false it ends in the reply's chunks (the turn is still streaming).
fn acp_turn(n: usize, pieces: usize, closed: bool) -> Vec<String> {
    let mut v = vec![user(&format!("question {n}"))];
    v.extend(["hm ", "let me ", "see"].iter().map(|t| acp_chunk("agent_thought_chunk", t)));
    v.extend((0..pieces).map(|i| acp_chunk("agent_message_chunk", &format!("w{n}.{i} wörld 日本 \"q\" \\ \n "))));
    if closed {
        v.push(acp_update(json!({ "sessionUpdate": "tool_call", "toolCallId": format!("c{n}"), "title": "ls", "status": "pending", "rawInput": { "command": "ls" } })));
        v.push(acp_update(json!({ "sessionUpdate": "tool_call_update", "toolCallId": format!("c{n}"), "status": "completed" })));
        v.push(line(json!({ "jsonrpc": "2.0", "id": n, "result": { "stopReason": "end_turn" } })));
    }
    v
}

fn acp_text(lines: &[String], kind: &str) -> String {
    lines.iter().filter_map(|l| coalesce_text(l, kind)).collect()
}

fn coalesce_text(l: &str, kind: &str) -> Option<String> {
    let v: Value = serde_json::from_str(l).ok()?;
    let u = v.pointer("/params/update")?;
    (u.get("sessionUpdate")?.as_str()? == kind).then(|| u.pointer("/content/text").and_then(Value::as_str).unwrap_or_default().to_string())
}

fn stored_lines(fs: &FileStore) -> Vec<String> {
    text(fs, "output").lines().map(str::to_string).collect()
}

#[test]
fn a_streamed_acp_reply_becomes_one_line_with_the_exact_text_and_everything_else_is_the_line_it_was() {
    let raw: Vec<String> = (0..4).flat_map(|n| acp_turn(n, 40, true)).collect();
    let fs = store(&raw);
    let report = migrate_zone(&fs, ZONE, &quick(), &never());
    assert!(matches!(report.outcome, Outcome::Swapped { .. }), "{:?}", report.outcome);
    let got = stored_lines(&fs);
    assert_eq!(got.len(), 4 * 6, "per turn: the question, one thought, one reply, the tool call, its update and the answer");
    for kind in ["agent_message_chunk", "agent_thought_chunk"] {
        assert_eq!(acp_text(&got, kind), acp_text(&raw, kind), "{kind}: the text is the concatenation of the chunks, to the byte");
    }
    let others = |ls: &[String]| ls.iter().filter(|l| !l.contains("_chunk\"")).cloned().collect::<Vec<_>>();
    assert_eq!(others(&got), others(&raw), "the lines that are not chunks are byte for byte what they were");
    let d = done(&fs);
    assert_eq!(d["coalesced_chunks"], 4 * 43, "the pass says how many chunks it joined");
    assert_eq!(migrate_zone(&fs, ZONE, &quick(), &never()).outcome, Outcome::AlreadyCompact);
}

#[test]
fn a_place_in_a_reply_right_behind_a_thought_is_the_replys_line_and_not_the_thoughts() {
    // Line 0 is the question, 1 to 3 the thought's pieces, 4 to 13 the reply's, 14 the tool call.
    let fs = store(&acp_turn(0, 10, true));
    let before = gen(&fs);
    migrate_zone(&fs, ZONE, &quick(), &never());
    let map: Value = serde_json::from_str(text(&fs, CONSOL).lines().next().unwrap()).unwrap();
    assert_eq!(map["runs"], json!([[1, 3, 1], [4, 10, 1]]));
    let (all, after) = (crate::backend::transcript::consol::maps(&fs, ZONE), gen(&fs));
    let now = |line: u64| crate::backend::transcript::consol::translate_line(&all, &before, &after, line).unwrap();
    assert_eq!([1, 2, 3].map(now), [1, 1, 1], "in the thought");
    assert_eq!(now(4), 2, "right behind the whole thought");
    assert_eq!([5, 9, 13].map(now), [2, 2, 2], "in the reply");
    assert_eq!(now(14), 3, "behind the reply");
}

#[test]
fn a_pass_joins_only_the_chunks_appended_since_the_last_one_and_leaves_the_rest_of_the_file_alone() {
    let first: Vec<String> = (0..3).flat_map(|n| acp_turn(n, 30, true)).collect();
    let fs = store(&first);
    migrate_zone(&fs, ZONE, &quick(), &never());
    let prefix = text(&fs, "output");
    let g1 = gen(&fs);
    let more: Vec<String> = (3..6).flat_map(|n| acp_turn(n, 30, true)).collect();
    fs.append_lines(ZONE, "output", join(&more).as_bytes()).unwrap();
    let report = migrate_zone(&fs, ZONE, &quick(), &never());
    assert!(matches!(report.outcome, Outcome::Swapped { .. }), "{:?}", report.outcome);
    let after = text(&fs, "output");
    assert!(after.starts_with(&prefix), "what an earlier pass wrote is not rewritten");
    let d = done(&fs);
    assert_eq!(d["scope"], "window", "the appended lines were rewritten in place, not the whole zone");
    assert_eq!(d["gen_before"], g1.as_str());
    assert_eq!(d["coalesced_chunks"], 3 * 33);
    // The same file as one pass over every line.
    let all: Vec<String> = first.iter().chain(&more).cloned().collect();
    assert_eq!(after, join(&compact::compact_lines(&all, WindowEnd::Final).0));
}

#[test]
fn a_reply_still_streaming_is_joined_once_it_is_closed_and_never_loses_a_piece_between_passes() {
    let fs = store(&acp_turn(0, 10, true));
    migrate_zone(&fs, ZONE, &quick(), &never());
    let mut raw = acp_turn(0, 10, true);
    // The next turn is streaming: its chunks are the end of the file.
    let streaming = acp_turn(1, 25, false);
    fs.append_lines(ZONE, "output", join(&streaming).as_bytes()).unwrap();
    raw.extend(streaming.clone());
    migrate_zone(&fs, ZONE, &quick(), &never());
    let mid = stored_lines(&fs);
    assert_eq!(acp_text(&mid, "agent_message_chunk"), acp_text(&raw, "agent_message_chunk"), "nothing lost while it streams");
    assert!(mid.len() <= raw.len(), "{} lines for {}", mid.len(), raw.len());
    // More of it arrives, then it closes.
    let rest = {
        let mut r: Vec<String> = (25..40).map(|i| acp_chunk("agent_message_chunk", &format!("w1.{i} wörld 日本 \"q\" \\ \n "))).collect();
        r.extend(acp_turn(1, 0, true).into_iter().skip(4));
        r
    };
    fs.append_lines(ZONE, "output", join(&rest).as_bytes()).unwrap();
    raw.extend(rest);
    migrate_zone(&fs, ZONE, &quick(), &never());
    let got = stored_lines(&fs);
    assert_eq!(acp_text(&got, "agent_message_chunk"), acp_text(&raw, "agent_message_chunk"));
    assert_eq!(acp_text(&got, "agent_thought_chunk"), acp_text(&raw, "agent_thought_chunk"));
    // A reader that appends chunks sees the same conversation; the check of the store's lines against the old ones holds.
    compact::verify(&raw, &got).expect("the stored lines are the conversation that was streamed");
    assert!(got.len() < raw.len() / 2, "the closed reply is joined ({} of {} lines)", got.len(), raw.len());
    assert_eq!(migrate_zone(&fs, ZONE, &quick(), &never()).outcome, Outcome::AlreadyCompact);
}

#[test]
fn a_pass_that_sees_a_dropped_chunk_in_its_result_writes_nothing() {
    // The check can fail: a plan whose result lost a piece of the text is refused by `verify`, so a bug in the joining
    // can never reach the store. (The planner's own result is proven in `coalesce_tests`; here, the store's side.)
    let raw: Vec<String> = acp_turn(0, 12, true);
    let mut wrong = compact::compact_lines(&raw, WindowEnd::Final).0;
    let at = wrong.iter().position(|l| l.contains("agent_message_chunk")).unwrap();
    wrong[at] = wrong[at].replacen("w0.7 ", "w0.7", 1);
    assert!(compact::verify(&raw, &wrong).is_err());
}
