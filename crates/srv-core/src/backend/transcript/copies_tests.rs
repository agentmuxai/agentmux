// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::backend::storage::filestore::{FileMeta, FileOpts};

const BLOCK: &str = "blk-copies";
const DEF: &str = "def-copies-1";

fn never() -> AtomicBool {
    AtomicBool::new(false)
}

fn opts() -> Options {
    Options { quiet_ms: 0, pause: Duration::ZERO, ..Options::default() }
}

fn line(n: usize) -> String {
    format!("{{\"type\":\"user\",\"n\":{n}}}\n")
}

fn event(event: serde_json::Value) -> String {
    format!("{}\n", serde_json::json!({ "type": "stream_event", "session_id": "s", "parent_tool_use_id": null, "event": event }))
}

/// The fragments of a streamed reply of one text block, and the complete line that follows them.
fn streamed(id: &str, text: &str) -> (String, String) {
    let fragments = [
        event(serde_json::json!({ "type": "message_start", "message": { "id": id, "role": "assistant", "content": [] } })),
        event(serde_json::json!({ "type": "content_block_start", "index": 0, "content_block": { "type": "text", "text": "" } })),
        event(serde_json::json!({ "type": "content_block_delta", "index": 0, "delta": { "type": "text_delta", "text": text } })),
    ]
    .concat();
    let complete = format!(
        "{}\n",
        serde_json::json!({ "type": "assistant", "session_id": "s", "message": { "id": id, "role": "assistant", "content": [{ "type": "text", "text": text }] } })
    );
    (fragments, complete)
}

fn put(fs: &FileStore, zone: &str, body: &str) {
    fs.make_file(zone, OUTPUT_FILE, FileMeta::default(), FileOpts::default()).unwrap();
    fs.append_lines(zone, OUTPUT_FILE, body.as_bytes()).unwrap();
}

fn text(fs: &FileStore, zone: &str) -> String {
    String::from_utf8(fs.read_file(zone, OUTPUT_FILE).unwrap().unwrap_or_default()).unwrap()
}

fn lines(range: std::ops::Range<usize>) -> String {
    range.map(line).collect()
}

struct Stores {
    own: FileStore,
    global: Arc<FileStore>,
}

fn stores() -> Stores {
    Stores { own: FileStore::open_in_memory().unwrap(), global: Arc::new(FileStore::open_in_memory().unwrap()) }
}

fn reconcile(s: &Stores, opts: Options) -> Report {
    let stop = never();
    Run { own: &s.own, global: &s.global, opts, stop: &stop }.reconcile(BLOCK, DEF)
}

fn copy_is_gone(s: &Stores) -> bool {
    [OUTPUT_FILE, TSIDX_FILE, "output.idx"].iter().all(|f| s.own.stat(BLOCK, f).unwrap().is_none())
}

#[test]
fn a_copy_whose_lines_are_all_in_the_store_is_deleted() {
    let s = stores();
    put(&s.own, BLOCK, &lines(0..4));
    s.own.make_file(BLOCK, TSIDX_FILE, FileMeta::default(), FileOpts::default()).unwrap();
    put(&s.global, &agent_current_zone(DEF), &lines(0..6));
    let report = reconcile(&s, opts());
    assert_eq!(report.outcome, Outcome::Deleted);
    assert_eq!((report.kept, report.missing, report.placed), (4, 0, Placed::No));
    assert!(copy_is_gone(&s));
    assert_eq!(text(&s.global, &agent_current_zone(DEF)), lines(0..6), "the store is as it was");
}

#[test]
fn blank_lines_and_the_fragments_of_a_complete_reply_are_not_a_copys_conversation() {
    let s = stores();
    let (fragments, complete) = streamed("m1", "the whole reply");
    put(&s.own, BLOCK, &format!("{}{}\n  \n{}{}", line(0), fragments, complete, line(1)));
    put(&s.global, &agent_current_zone(DEF), &format!("{}{}{}", line(0), complete, line(1)));
    let report = reconcile(&s, opts());
    assert_eq!(report.outcome, Outcome::Deleted, "{report:?}");
    assert_eq!(report.kept, 3);
}

#[test]
fn a_reply_that_was_cut_off_and_is_only_in_the_copy_is_kept_as_its_interrupted_line() {
    let s = stores();
    let (fragments, _) = streamed("m2", "half of an answer");
    put(&s.own, BLOCK, &format!("{}{}", line(0), fragments));
    put(&s.global, &agent_current_zone(DEF), &line(0));
    let report = reconcile(&s, opts());
    assert_eq!((report.outcome.clone(), report.missing, report.placed), (Outcome::Deleted, 1, Placed::Recovered), "{report:?}");
    let archives = s.global.zone_ids_with_prefix(&format!("agent:{DEF}:archive:")).unwrap();
    let held = text(&s.global, &archives[0]);
    assert!(held.contains("half of an answer") && held.contains("interrupted"), "{held}");
    assert!(copy_is_gone(&s));
}

#[test]
fn a_fragment_that_cannot_be_proven_redundant_is_not_dropped_with_the_copy() {
    let s = stores();
    // A fragment of a message nothing in the copy started: it is kept by the reduce pass, so it must be in the store.
    let orphan = event(serde_json::json!({ "type": "content_block_delta", "index": 0, "delta": { "type": "text_delta", "text": "found nowhere else" } }));
    put(&s.own, BLOCK, &format!("{}{}", line(0), orphan));
    put(&s.global, &agent_current_zone(DEF), &line(0));
    let report = reconcile(&s, opts());
    assert_eq!((report.missing, report.placed), (1, Placed::Recovered), "{report:?}");
    let archives = s.global.zone_ids_with_prefix(&format!("agent:{DEF}:archive:")).unwrap();
    assert!(text(&s.global, &archives[0]).contains("found nowhere else"));
}

#[test]
fn a_line_the_store_lacks_is_put_in_the_store_before_the_copy_goes() {
    let s = stores();
    put(&s.own, BLOCK, &lines(0..5));
    // The store has lines 0, 1 and 3; 2 and 4 are only in the copy.
    put(&s.global, &agent_current_zone(DEF), &format!("{}{}{}", line(0), line(1), line(3)));
    let report = reconcile(&s, opts());
    assert_eq!(report.outcome, Outcome::Deleted, "{report:?}");
    assert_eq!((report.missing, report.placed), (2, Placed::Recovered));
    assert!(copy_is_gone(&s));
    // The current conversation is not touched: a line inserted into it would be out of order.
    assert_eq!(text(&s.global, &agent_current_zone(DEF)), format!("{}{}{}", line(0), line(1), line(3)));
    let archives: Vec<String> = s.global.zone_ids_with_prefix(&format!("agent:{DEF}:archive:")).unwrap();
    assert_eq!(archives.len(), 1, "{archives:?}");
    assert_eq!(text(&s.global, &archives[0]), format!("{}{}", line(2), line(4)), "the missing lines, in the copy's order");
}

#[test]
fn a_store_that_holds_no_conversation_takes_the_copy_as_its_current_one() {
    let s = stores();
    let (fragments, complete) = streamed("m1", "reply");
    put(&s.own, BLOCK, &format!("{}{}{}", lines(0..3), fragments, complete));
    let report = reconcile(&s, opts());
    assert_eq!(report.outcome, Outcome::Deleted, "{report:?}");
    assert_eq!(report.placed, Placed::Current);
    assert_eq!(text(&s.global, &agent_current_zone(DEF)), format!("{}{}", lines(0..3), complete), "the compact form: the fragments are not carried over");
    assert!(copy_is_gone(&s));
    assert!(s.global.zone_ids_with_prefix(&format!("agent:{DEF}:archive:")).unwrap().is_empty());
}

#[test]
fn a_line_that_is_in_an_archive_of_the_agent_is_in_the_store() {
    let s = stores();
    put(&s.own, BLOCK, &lines(0..3));
    put(&s.global, &agent_current_zone(DEF), &line(2));
    put(&s.global, &crate::backend::agent_session::zone_naming::agent_archive_zone(DEF, 5), &lines(0..2));
    assert_eq!(reconcile(&s, opts()).outcome, Outcome::Deleted);
    assert!(copy_is_gone(&s));
    assert_eq!(s.global.zone_ids_with_prefix(&format!("agent:{DEF}:archive:")).unwrap().len(), 1, "nothing was added");
}

#[test]
fn a_line_the_copy_holds_twice_must_be_in_the_store_twice() {
    let s = stores();
    put(&s.own, BLOCK, &format!("{}{}{}", line(0), line(1), line(1)));
    put(&s.global, &agent_current_zone(DEF), &lines(0..2));
    let report = reconcile(&s, opts());
    assert_eq!((report.missing, report.placed), (1, Placed::Recovered), "{report:?}");
    let archives = s.global.zone_ids_with_prefix(&format!("agent:{DEF}:archive:")).unwrap();
    assert_eq!(text(&s.global, &archives[0]), line(1));
}

#[test]
fn lines_in_another_agents_history_are_not_put_in_this_ones() {
    let s = stores();
    // Another agent's lines, which its history holds, then two that no history holds.
    put(&s.own, BLOCK, &lines(0..4));
    put(&s.global, &agent_current_zone("def-other"), &lines(0..2));
    let report = reconcile(&s, opts());
    assert_eq!((report.missing, report.placed), (2, Placed::Current), "{report:?}");
    assert_eq!(text(&s.global, &agent_current_zone(DEF)), lines(2..4));
    assert_eq!(text(&s.global, &agent_current_zone("def-other")), lines(0..2));
}

#[test]
fn the_same_typed_words_in_another_agents_history_do_not_drop_this_ones() {
    let s = stores();
    let typed = "{\"type\":\"user\",\"message\":{\"role\":\"user\",\"content\":\"continue\"}}\n";
    let reply = |session: &str| format!("{{\"type\":\"assistant\",\"session_id\":\"{session}\"}}\n");
    // The same words twice in the pane: once to the agent that used it before, once to this one.
    put(&s.own, BLOCK, &[typed, &reply("theirs"), typed, &reply("ours")].concat());
    put(&s.global, &agent_current_zone("def-other"), &[typed, &reply("theirs")].concat());
    let report = reconcile(&s, opts());
    assert_eq!((report.missing, report.placed), (2, Placed::Current), "{report:?}");
    assert_eq!(text(&s.global, &agent_current_zone(DEF)), [typed, &reply("ours")].concat());
}

#[test]
fn an_agent_with_a_history_gets_its_own_typed_words_under_its_own_session() {
    let s = stores();
    let typed = "{\"type\":\"user\",\"message\":{\"role\":\"user\",\"content\":\"continue\"}}\n";
    let reply = |session: &str| format!("{{\"type\":\"assistant\",\"session_id\":\"{session}\"}}\n");
    put(&s.own, BLOCK, &[typed, &reply("theirs"), typed, &reply("ours")].concat());
    put(&s.global, &agent_current_zone("def-other"), &[typed, &reply("theirs")].concat());
    put(&s.global, &agent_current_zone(DEF), &reply("earlier"));
    let report = reconcile(&s, opts());
    assert_eq!((report.missing, report.placed), (2, Placed::Recovered), "{report:?}");
    // One part: the words stand before this agent's reply, so they are of its session and not the other's.
    let archives = s.global.zone_ids_with_prefix(&format!("agent:{DEF}:archive:")).unwrap();
    assert_eq!(archives.len(), 1, "{archives:?}");
    assert_eq!(text(&s.global, &archives[0]), [typed, &reply("ours")].concat());
}

#[test]
fn typed_words_both_histories_already_hold_are_not_written_again() {
    let s = stores();
    let typed = "{\"type\":\"user\",\"message\":{\"role\":\"user\",\"content\":\"continue\"}}\n";
    let reply = |session: &str| format!("{{\"type\":\"assistant\",\"session_id\":\"{session}\"}}\n");
    put(&s.own, BLOCK, &[typed, &reply("theirs"), typed, &reply("ours")].concat());
    put(&s.global, &agent_current_zone("def-other"), &[typed, &reply("theirs")].concat());
    put(&s.global, &agent_current_zone(DEF), &[typed, &reply("ours")].concat());
    let report = reconcile(&s, opts());
    assert_eq!((report.missing, report.placed), (0, Placed::No), "{report:?}");
}

#[test]
fn of_the_same_typed_words_twice_the_one_the_store_lacks_is_recovered_not_the_one_it_holds() {
    use crate::backend::history::record::AgentRecords;
    let s = stores();
    let (q, theirs, ours) = (typed("continue"), answered("theirs", "their answer"), answered("ours", "our answer"));
    put(&s.own, BLOCK, &format!("{q}{theirs}{q}{ours}"));
    put(&s.global, &agent_current_zone("def-other"), &theirs);
    put(&s.global, &agent_current_zone(DEF), &format!("{q}{ours}"));
    let report = reconcile(&s, opts());
    assert_eq!((report.missing, report.placed), (1, Placed::Recovered), "{report:?}");
    // Filed where the copy had the missing words, before the other answer: not a second time in our own session.
    let (sessions, _) = AgentRecords::new(Some(s.global.clone())).sessions_of(DEF);
    let session = sessions.iter().find(|x| x.session_id == "theirs").expect("the missing words' session");
    assert!(session.ranges.iter().any(|r| r.0 == archive_zones(&s)[0]), "{:?}", session.ranges);
}

#[test]
fn of_the_same_typed_words_twice_the_one_whose_answer_the_store_lacks_is_recovered() {
    let s = stores();
    let (q, first, second) = (typed("continue"), answered("s1", "first answer"), answered("s2", "second answer"));
    put(&s.own, BLOCK, &format!("{q}{first}{q}{second}"));
    put(&s.global, &agent_current_zone(DEF), &format!("{q}{second}"));
    let report = reconcile(&s, opts());
    assert_eq!((report.missing, report.placed), (2, Placed::Recovered), "{report:?}");
    assert_eq!(text(&s.global, &archive_zones(&s)[0]), format!("{q}{first}"), "the words stand before their answer");
}

#[test]
fn a_pane_two_agents_used_gives_the_second_no_line_of_the_first() {
    let s = stores();
    put(&s.own, BLOCK, &lines(0..4));
    put(&s.global, &agent_current_zone("def-other"), &lines(0..2));
    put(&s.global, &agent_current_zone(DEF), &lines(2..4));
    let report = reconcile(&s, opts());
    assert_eq!((report.missing, report.placed), (0, Placed::No), "{report:?}");
    assert_eq!(text(&s.global, &agent_current_zone(DEF)), lines(2..4));
    assert!(s.global.zone_ids_with_prefix(&format!("agent:{DEF}:archive:")).unwrap().is_empty());
}

#[test]
fn a_line_no_history_holds_is_placed_once_for_two_agents_panes() {
    let s = stores();
    put(&s.own, BLOCK, &lines(0..2));
    put(&s.own, "block-two", &lines(0..2));
    let stop = never();
    let run = Run { own: &s.own, global: &s.global, opts: opts(), stop: &stop };
    let reports = run.reconcile_all(vec![(BLOCK.to_string(), DEF.to_string()), ("block-two".to_string(), "def-other".to_string())]);
    assert!(reports.iter().all(|r| r.outcome == Outcome::Deleted), "{reports:?}");
    assert_eq!(reports.iter().map(|r| r.missing).sum::<usize>(), 2, "{reports:?}");
    assert_eq!(text(&s.global, &agent_current_zone(DEF)), lines(0..2));
    assert!(s.global.zone_ids_with_prefix("agent:def-other:").unwrap().is_empty());
}

#[test]
fn a_dry_run_checks_and_changes_nothing() {
    let s = stores();
    put(&s.own, BLOCK, &lines(0..4));
    put(&s.global, &agent_current_zone(DEF), &lines(0..2));
    let report = reconcile(&s, Options { dry_run: true, ..opts() });
    assert_eq!((report.outcome, report.kept, report.missing), (Outcome::DryRun, 4, 2));
    assert_eq!(text(&s.own, BLOCK), lines(0..4));
    assert_eq!(text(&s.global, &agent_current_zone(DEF)), lines(0..2));
    assert!(s.global.zone_ids_with_prefix(&format!("agent:{DEF}:archive:")).unwrap().is_empty());
}

#[test]
fn a_copy_written_to_lately_is_left_alone() {
    let s = stores();
    put(&s.own, BLOCK, &lines(0..2));
    put(&s.global, &agent_current_zone(DEF), &lines(0..2));
    let report = reconcile(&s, Options { quiet_ms: 3_600_000, ..opts() });
    assert_eq!(report.outcome, Outcome::Recent);
    assert_eq!(text(&s.own, BLOCK), lines(0..2));
}

#[test]
fn a_block_with_a_reply_in_progress_is_left_alone() {
    let s = stores();
    put(&s.own, BLOCK, &lines(0..2));
    put(&s.global, &agent_current_zone(DEF), &lines(0..2));
    s.own.make_file(BLOCK, LIVE_FILE, FileMeta::default(), FileOpts::default()).unwrap();
    s.own.append_data(BLOCK, LIVE_FILE, b"{\"type\":\"stream_event\"}\n").unwrap();
    assert_eq!(reconcile(&s, opts()).outcome, Outcome::LiveFile);
    assert_eq!(text(&s.own, BLOCK), lines(0..2));
}

#[test]
fn a_zone_found_damaged_keeps_its_copy_as_the_way_back() {
    let s = stores();
    let def = "def-copies-damaged";
    put(&s.own, BLOCK, &lines(0..2));
    put(&s.global, &agent_current_zone(def), &lines(0..2));
    crate::backend::transcript::damage::note_corrupt_text(&agent_current_zone(def), "test", "database disk image is malformed");
    let stop = never();
    let report = Run { own: &s.own, global: &s.global, opts: opts(), stop: &stop }.reconcile(BLOCK, def);
    assert_eq!(report.outcome, Outcome::Damaged);
    assert_eq!(text(&s.own, BLOCK), lines(0..2));
}

#[test]
fn a_block_with_no_copy_has_nothing_and_an_empty_one_is_cleaned_up() {
    let s = stores();
    assert_eq!(reconcile(&s, opts()).outcome, Outcome::Nothing);
    s.own.make_file(BLOCK, OUTPUT_FILE, FileMeta::default(), FileOpts::default()).unwrap();
    s.own.make_file(BLOCK, TSIDX_FILE, FileMeta::default(), FileOpts::default()).unwrap();
    // An empty file is a copy with nothing to prove: it goes, and so does its sidecar.
    assert_eq!(reconcile(&s, opts()).outcome, Outcome::Deleted);
    assert!(copy_is_gone(&s));
}

#[test]
fn a_copy_that_grew_since_it_was_read_is_not_deleted() {
    let s = stores();
    put(&s.own, BLOCK, &lines(0..2));
    let was = seen(&s.own, BLOCK, OUTPUT_FILE).unwrap().unwrap();
    s.own.append_lines(BLOCK, OUTPUT_FILE, line(2).as_bytes()).unwrap();
    let stop = never();
    let run = Run { own: &s.own, global: &s.global, opts: opts(), stop: &stop };
    assert!(!run.delete_if_unchanged(BLOCK, &was).unwrap());
    assert_eq!(text(&s.own, BLOCK), lines(0..3), "the line written after the read is still there");
}

#[test]
fn a_file_larger_than_one_read_is_read_whole_and_its_lines_are_not_cut() {
    let s = stores();
    // Lines of about 1 KiB, a few MiB in all, so a line straddles the 4 MiB read boundary.
    let big: String = (0..5000).map(|n| format!("{{\"type\":\"user\",\"n\":{n},\"pad\":\"{}\"}}\n", "x".repeat(1000))).collect();
    assert!(big.len() as i64 > CHUNK);
    put(&s.own, BLOCK, &big);
    put(&s.global, &agent_current_zone(DEF), &big);
    let report = reconcile(&s, opts());
    assert_eq!((report.outcome.clone(), report.kept, report.missing), (Outcome::Deleted, 5000, 0), "{report:?}");
}

#[test]
fn only_a_defined_agents_blocks_are_checked() {
    use crate::backend::obj::{Block, MetaMapType};
    let mstore = Store::open_in_memory().unwrap();
    for (oid, agent) in [("b-def", Some("def-copies-1")), ("b-quick", Some("claude")), ("b-term", None), ("b-bad", Some("not a def!"))] {
        let mut meta = MetaMapType::default();
        if let Some(a) = agent {
            meta.insert("agentId".into(), serde_json::json!(a));
        }
        let mut b = Block { oid: oid.into(), parentoref: String::new(), version: 1, runtimeopts: None, stickers: None, meta, subblockids: None };
        mstore.insert(&mut b).unwrap();
    }
    assert_eq!(agent_blocks(&mstore).unwrap(), vec![("b-def".to_string(), "def-copies-1".to_string())]);
}

#[test]
fn a_pass_summary_counts_and_names_nothing() {
    let r = |outcome, missing, placed| Report { block: "b".into(), outcome, bytes: 10, kept: 3, missing, placed };
    let s = summarize(
        &[r(Outcome::Deleted, 0, Placed::No), r(Outcome::Deleted, 2, Placed::Recovered), r(Outcome::Recent, 0, Placed::No), r(Outcome::Failed("x".into()), 0, Placed::No)],
        false,
    );
    assert_eq!((s.blocks, s.deleted, s.waiting, s.failed, s.missing_lines, s.placed_recovered, s.bytes), (4, 2, 1, 1, 2, 1, 40));
}

#[test]
fn a_pass_settles_only_when_no_copy_failed_or_was_left_for_later() {
    let r = |outcome| Report { block: "b".into(), outcome, bytes: 0, kept: 0, missing: 0, placed: Placed::No };
    let ok = [r(Outcome::Deleted), r(Outcome::Nothing)];
    assert!(summarize(&ok, false).settled());
    assert!(summarize(&[], false).settled(), "no copy at all: nothing is unproven");
    assert!(!summarize(&ok, true).settled(), "a dry run proves nothing");
    for left in [
        Outcome::Failed("x".into()),
        Outcome::Recent,
        Outcome::LiveFile,
        Outcome::Damaged,
        Outcome::Changed,
        Outcome::Stopped,
    ] {
        let mut reports = ok.to_vec();
        reports.push(r(left.clone()));
        assert!(!summarize(&reports, false).settled(), "{left:?} leaves a copy unproven");
    }
}
#[test]
fn an_agent_with_an_archive_and_a_new_empty_session_does_not_take_the_copy_as_its_current_conversation() {
    let s = stores();
    put(&s.own, BLOCK, &lines(0..3));
    put(&s.global, &crate::backend::agent_session::zone_naming::agent_archive_zone(DEF, 5), &lines(0..1));
    s.global.make_file(&agent_current_zone(DEF), OUTPUT_FILE, FileMeta::default(), FileOpts::default()).unwrap();
    let report = reconcile(&s, opts());
    assert_eq!((report.missing, report.placed), (2, Placed::Recovered), "{report:?}");
    assert_eq!(text(&s.global, &agent_current_zone(DEF)), "", "the new session starts clean");
}

#[test]
fn the_sidecars_of_a_copy_that_is_not_there_are_removed_under_the_lock() {
    let s = stores();
    s.own.make_file(BLOCK, TSIDX_FILE, FileMeta::default(), FileOpts::default()).unwrap();
    s.own.make_file(BLOCK, "output.idx", FileMeta::default(), FileOpts::default()).unwrap();
    assert_eq!(reconcile(&s, opts()).outcome, Outcome::Nothing);
    assert!(copy_is_gone(&s));
    // A copy that appeared since the look is not touched.
    let stop = never();
    let run = Run { own: &s.own, global: &s.global, opts: opts(), stop: &stop };
    put(&s.own, BLOCK, &line(0));
    run.remove_leftovers(BLOCK).unwrap();
    assert_eq!(text(&s.own, BLOCK), line(0));
}

/// A copy whose lines were received at `times`, one append each, as the write path stamps them.
fn put_received(fs: &FileStore, zone: &str, bodies: &[String], times: &[i64]) {
    fs.make_file(zone, OUTPUT_FILE, FileMeta::default(), FileOpts::default()).unwrap();
    for (body, at) in bodies.iter().zip(times) {
        fs.append_lines_stamped_at(zone, OUTPUT_FILE, body.as_bytes(), TSIDX_FILE, *at).unwrap();
    }
}

fn tsidx(fs: &FileStore, zone: &str) -> String {
    String::from_utf8(fs.read_file(zone, TSIDX_FILE).unwrap().unwrap_or_default()).unwrap()
}

const T: [i64; 3] = [1_700_000_000_000, 1_700_000_020_000, 1_700_000_040_000];

#[test]
fn a_line_recovered_into_an_archive_keeps_the_time_it_was_received_at() {
    let s = stores();
    put_received(&s.own, BLOCK, &[line(0), line(1), line(2)], &T);
    put(&s.global, &agent_current_zone(DEF), &format!("{}{}", line(0), line(2)));
    let report = reconcile(&s, opts());
    assert_eq!((report.outcome.clone(), report.missing, report.placed), (Outcome::Deleted, 1, Placed::Recovered), "{report:?}");
    let archives = s.global.zone_ids_with_prefix(&format!("agent:{DEF}:archive:")).unwrap();
    assert_eq!(text(&s.global, &archives[0]), line(1));
    assert_eq!(tsidx(&s.global, &archives[0]), format!("{{\"off\":0,\"ms\":{}}}\n", T[1]));
}

#[test]
fn lines_recovered_into_an_empty_store_keep_their_times_at_their_new_offsets() {
    let s = stores();
    put_received(&s.own, BLOCK, &[line(0), line(1), line(2)], &T);
    let report = reconcile(&s, opts());
    assert_eq!((report.outcome.clone(), report.placed), (Outcome::Deleted, Placed::Current), "{report:?}");
    let each = line(0).len();
    let expected: String = T.iter().enumerate().map(|(i, ms)| format!("{{\"off\":{},\"ms\":{ms}}}\n", i * each)).collect();
    assert_eq!(tsidx(&s.global, &agent_current_zone(DEF)), expected);
}

#[test]
fn a_reply_cut_off_in_the_copy_is_recovered_at_the_time_of_its_last_fragment() {
    let s = stores();
    let (fragments, _) = streamed("m3", "half of an answer");
    let parts: Vec<String> = fragments.lines().map(|l| format!("{l}\n")).collect();
    let times = [T[0], T[1], T[2]];
    put_received(&s.own, BLOCK, &[parts[0].clone(), parts[1].clone(), parts[2].clone()], &times);
    put(&s.global, &agent_current_zone(DEF), &line(0));
    let report = reconcile(&s, opts());
    assert_eq!((report.missing, report.placed), (1, Placed::Recovered), "{report:?}");
    let archives = s.global.zone_ids_with_prefix(&format!("agent:{DEF}:archive:")).unwrap();
    assert_eq!(tsidx(&s.global, &archives[0]), format!("{{\"off\":0,\"ms\":{}}}\n", T[2]));
}

fn typed(text: &str) -> String {
    format!("{}\n", serde_json::json!({ "type": "user", "message": { "role": "user", "content": text } }))
}

fn answered(session: &str, text: &str) -> String {
    format!(
        "{}\n",
        serde_json::json!({ "type": "assistant", "session_id": session, "message": { "role": "assistant", "content": [{ "type": "text", "text": text }] } })
    )
}

fn archive_zones(s: &Stores) -> Vec<String> {
    s.global.zone_ids_with_prefix(&format!("agent:{DEF}:archive:")).unwrap()
}

#[test]
fn a_recovered_message_with_no_session_id_stays_in_the_session_that_answered_it() {
    use crate::backend::history::record::AgentRecords;
    let s = stores();
    let (q1, a1, q2, a2) = (typed("first question"), answered("s1", "first answer"), typed("second question"), answered("s1", "second answer"));
    put(&s.own, BLOCK, &format!("{q1}{a1}{q2}{a2}"));
    put(&s.global, &agent_current_zone(DEF), &format!("{a1}{a2}"));
    let report = reconcile(&s, opts());
    assert_eq!((report.outcome.clone(), report.missing, report.placed), (Outcome::Deleted, 2, Placed::Recovered), "{report:?}");
    let archives = archive_zones(&s);
    assert_eq!(text(&s.global, &archives[0]), format!("{q1}{q2}"), "the answers are in the store already: not repeated");
    let (sessions, problems) = AgentRecords::new(Some(s.global.clone())).sessions_of(DEF);
    assert!(problems.is_empty(), "{problems:?}");
    let session = sessions.iter().find(|x| x.session_id == "s1").expect("the session");
    let size = s.global.stat(&archives[0], OUTPUT_FILE).unwrap().unwrap().size;
    assert!(session.ranges.contains(&(archives[0].clone(), 0, size)), "{:?}", session.ranges);
}

#[test]
fn lines_the_record_reader_can_place_are_one_archive_with_no_owner_file() {
    let s = stores();
    let (q, a) = (typed("a question"), answered("s1", "its answer"));
    put(&s.own, BLOCK, &format!("{q}{a}"));
    put(&s.global, &agent_current_zone(DEF), &line(0));
    reconcile(&s, opts());
    let archives = archive_zones(&s);
    assert_eq!((archives.len(), text(&s.global, &archives[0])), (1, format!("{q}{a}")));
    assert!(s.global.stat(&archives[0], crate::backend::agent_session::OWNER_FILE).unwrap().is_none());
}

#[test]
fn messages_of_two_sessions_are_recovered_into_one_archive_each() {
    let s = stores();
    let (q1, a1, q2, a2) = (typed("one"), answered("s1", "uno"), typed("two"), answered("s2", "dos"));
    put(&s.own, BLOCK, &format!("{q1}{a1}{q2}{a2}"));
    put(&s.global, &agent_current_zone(DEF), &format!("{a1}{a2}"));
    reconcile(&s, opts());
    let mut held: Vec<String> = archive_zones(&s).iter().map(|z| text(&s.global, z)).collect();
    held.sort();
    let mut want = vec![q1, q2];
    want.sort();
    assert_eq!(held, want);
}

#[test]
fn an_agent_gaining_a_conversation_before_the_copy_is_placed_is_not_seeded() {
    let s = stores();
    put(&s.global, &crate::backend::agent_session::zone_naming::agent_archive_zone(DEF, 5), &line(0));
    let landed = crate::backend::transcript::append::mirror_seed_with_stamps(&s.global, DEF, line(1).as_bytes(), &[]).unwrap();
    assert!(landed.is_none());
    assert_eq!(text(&s.global, &agent_current_zone(DEF)), "");
    // With no conversation in the store it seeds, with the times it is given.
    let empty = stores();
    let landed = crate::backend::transcript::append::mirror_seed_with_stamps(&empty.global, DEF, line(1).as_bytes(), &[(0, 77)]).unwrap();
    assert!(landed.is_some());
    assert_eq!(tsidx(&empty.global, &agent_current_zone(DEF)), "{\"off\":0,\"ms\":77}\n");
    // And a second seeding finds the first.
    let again = crate::backend::transcript::append::mirror_seed_with_stamps(&empty.global, DEF, line(2).as_bytes(), &[]).unwrap();
    assert!(again.is_none());
    assert_eq!(text(&empty.global, &agent_current_zone(DEF)), line(1));
}

fn chunk_line(text: &str) -> String {
    format!("{}\n", serde_json::json!({ "jsonrpc": "2.0", "method": "session/update", "params": { "sessionId": "x", "update": { "sessionUpdate": "agent_message_chunk", "content": { "type": "text", "text": text } } } }))
}

fn answer_line(n: usize) -> String {
    format!("{}\n", serde_json::json!({ "jsonrpc": "2.0", "id": n, "result": { "stopReason": "end_turn" } }))
}

#[test]
fn a_copy_of_streamed_chunks_is_the_store_s_when_the_store_joined_them_in_other_runs() {
    let pieces: Vec<String> = (0..10).map(|i| format!("piece {i} wörld ")).collect();
    let s = stores();
    let copy: String = pieces.iter().map(|p| chunk_line(p)).chain([answer_line(1)]).collect();
    put(&s.own, BLOCK, &copy);
    // The store's passes joined 4 and 6 of them (two windows), and the answer is as it was.
    let store = format!("{}{}{}", chunk_line(&pieces[..4].concat()), chunk_line(&pieces[4..].concat()), answer_line(1));
    put(&s.global, &agent_current_zone(DEF), &store);
    let report = reconcile(&s, opts());
    assert_eq!((report.outcome.clone(), report.missing), (Outcome::Deleted, 0), "{report:?}");
    assert!(copy_is_gone(&s));
    assert_eq!(text(&s.global, &agent_current_zone(DEF)), store, "the store is as it was");
}

#[test]
fn a_copy_whose_chunks_say_more_than_the_store_s_joined_line_is_not_taken_for_redundant() {
    let pieces: Vec<String> = (0..6).map(|i| format!("piece {i} ")).collect();
    let s = stores();
    put(&s.own, BLOCK, &pieces.iter().map(|p| chunk_line(p)).chain([answer_line(1)]).collect::<String>());
    // The store lost the last piece.
    put(&s.global, &agent_current_zone(DEF), &format!("{}{}", chunk_line(&pieces[..5].concat()), answer_line(1)));
    let report = reconcile(&s, opts());
    assert_eq!((report.missing, report.placed), (1, Placed::Recovered), "{report:?}");
    let archives = s.global.zone_ids_with_prefix(&format!("agent:{DEF}:archive:")).unwrap();
    assert!(text(&s.global, &archives[0]).contains(&pieces.concat()), "the whole text is put in the store before the copy goes");
}
