// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;
use serde_json::json;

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
fn a_zone_over_the_swap_byte_budget_is_left_raw_and_reported() {
    let fs = store(&old_transcript(2));
    let before = gen(&fs);
    // One byte of budget: every zone is over it. It must be left exactly as it was, and say so.
    let report = migrate_zone(&fs, ZONE, &Options { max_swap_bytes: 1, ..quick() }, &never());
    assert!(matches!(report.outcome, Outcome::TooBig { bytes } if bytes > 0), "{:?}", report.outcome);
    assert!(report.bytes_before > 0, "the report carries the zone's bytes for the backlog count");
    assert_eq!(gen(&fs), before, "nothing was written");
    assert!(text(&fs, "output").contains("\"stream_event\""), "left raw, not half compacted");
    assert!(!exists(&fs, CONSOL), "no record claims it was compacted");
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
