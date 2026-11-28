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

fn fragment(n: usize) -> String {
    format!("{{\"type\":\"stream_event\",\"n\":{n}}}\n")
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
fn blank_lines_and_fragments_are_not_a_copys_conversation() {
    let s = stores();
    put(&s.own, BLOCK, &format!("{}{}\n  \n{}{}", line(0), fragment(1), line(1), fragment(2)));
    put(&s.global, &agent_current_zone(DEF), &lines(0..2));
    let report = reconcile(&s, opts());
    assert_eq!(report.outcome, Outcome::Deleted, "{report:?}");
    assert_eq!(report.kept, 2);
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
    put(&s.own, BLOCK, &format!("{}{}", lines(0..3), fragment(9)));
    let report = reconcile(&s, opts());
    assert_eq!(report.outcome, Outcome::Deleted, "{report:?}");
    assert_eq!(report.placed, Placed::Current);
    assert_eq!(text(&s.global, &agent_current_zone(DEF)), lines(0..3), "kept lines only: the fragment is not carried over");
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
fn another_agents_conversation_does_not_vouch_for_a_copy() {
    let s = stores();
    put(&s.own, BLOCK, &lines(0..2));
    put(&s.global, &agent_current_zone("def-other"), &lines(0..2));
    let report = reconcile(&s, opts());
    assert_eq!((report.missing, report.placed), (2, Placed::Current), "{report:?}");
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
