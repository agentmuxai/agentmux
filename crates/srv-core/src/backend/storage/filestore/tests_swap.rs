// Copyright 2025-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The migration's swap: `output.next` becomes `output` in one transaction (`swap.rs`).

use super::swap::{InPlacePlan, Shorten, SwapBase, SwapOutcome, SwapPlan, SwapRename};
use super::{FileMeta, FileOpts, FileStore};

const ZONE: &str = "agent:def-1:current";

fn mem() -> FileStore {
    FileStore::open_in_memory().unwrap()
}

fn put(fs: &FileStore, name: &str, data: &[u8]) {
    fs.make_file(ZONE, name, FileMeta::new(), FileOpts::default()).unwrap();
    fs.append_lines(ZONE, name, data).unwrap();
}

fn gen(fs: &FileStore, name: &str) -> String {
    fs.line_state(ZONE, name).unwrap().unwrap().counted.unwrap().gen
}

fn exists(fs: &FileStore, name: &str) -> bool {
    fs.line_state(ZONE, name).unwrap().is_some()
}

/// `name` as last written at `at`, its line count still valid.
fn written_at(fs: &FileStore, name: &str, at: i64) {
    fs.conn()
        .lock()
        .unwrap()
        .execute("UPDATE db_wave_file SET modts = ?1, lines_modts = ?1 WHERE zoneid = ?2 AND name = ?3", rusqlite::params![at, ZONE, name])
        .unwrap();
    fs.drop_cache_for_test();
}

#[test]
fn a_whole_file_exchange_keeps_the_time_the_file_was_last_written() {
    let fs = mem();
    let base = setup(&fs, b"a\nfrag\n", b"a\n");
    fs.append_lines(ZONE, "output", b"later\n").unwrap();
    written_at(&fs, "output", 1_000);
    let out = fs.swap_in_next(ZONE, &base, &plan(1024)).unwrap();
    assert!(matches!(out, SwapOutcome::Swapped { .. }), "{out:?}");
    assert_eq!(fs.stat(ZONE, "output").unwrap().unwrap().modts, 1_000, "compacting is not writing");
    assert!(fs.line_state(ZONE, "output").unwrap().unwrap().counted.is_some(), "the line count stays valid");
    assert!(!fs.output_written_within(60_000).unwrap(), "the store is as quiet as before");
}

fn text(fs: &FileStore, name: &str) -> String {
    let size = fs.line_state(ZONE, name).unwrap().unwrap().size;
    String::from_utf8(fs.read_bytes_db(ZONE, name, 0, size).unwrap()).unwrap()
}

/// `output` with `old`, a finished `output.next` with `new`, sidecars for both, and the base the
/// build covered.
fn setup(fs: &FileStore, old: &[u8], new: &[u8]) -> SwapBase {
    put(fs, "output", old);
    put(fs, "output.tsidx", b"{\"off\":0,\"ms\":1}\n");
    put(fs, "output.idx", b"idx");
    put(fs, "output.next", new);
    put(fs, "output.next.tsidx", b"{\"off\":0,\"ms\":1}\n");
    SwapBase { gen: gen(fs, "output"), size: old.len() as i64 }
}

fn plan(max_tail: i64) -> SwapPlan<'static> {
    SwapPlan {
        next: "output.next",
        name: "output",
        renames: vec![SwapRename { from: "output.next.tsidx", to: "output.tsidx" }],
        drop: vec!["output.idx"],
        records: vec![("output.consol", b"{\"done\":1}\n".to_vec())],
        max_tail,
        settle_ms: 0,
        stamps: None,
        rewrite: vec![],
    }
}

#[test]
fn the_built_file_takes_the_old_one_s_name_and_everything_derived_is_replaced() {
    let fs = mem();
    let base = setup(&fs, b"a\nfrag\nb\n", b"a\nb\n");
    let g_old = gen(&fs, "output");
    let g_next = gen(&fs, "output.next");
    let out = fs.swap_in_next(ZONE, &base, &plan(1 << 20)).unwrap();
    let SwapOutcome::Swapped { old_size, tail, new_gen, hold_ms } = out else { panic!("{out:?}") };
    assert_eq!((old_size, tail), (9, 0));
    assert_eq!(new_gen, g_next);
    assert!(hold_ms < 1_000, "the swap of a few bytes held the writer {hold_ms} ms");
    assert_eq!(text(&fs, "output"), "a\nb\n");
    assert_eq!(gen(&fs, "output"), g_next);
    assert_ne!(gen(&fs, "output"), g_old, "a reader holding the old generation must reopen");
    assert_eq!(fs.line_state(ZONE, "output").unwrap().unwrap().counted.unwrap().lines, 2);
    assert!(!exists(&fs, "output.next") && !exists(&fs, "output.next.tsidx"));
    assert!(!exists(&fs, "output.idx"), "the old index describes the old bytes");
    assert_eq!(text(&fs, "output.tsidx"), "{\"off\":0,\"ms\":1}\n");
    assert_eq!(text(&fs, "output.consol"), "{\"done\":1}\n");
    // Through the cache too.
    assert_eq!(fs.stat(ZONE, "output").unwrap().unwrap().size, 4);
    assert_eq!(fs.read_file(ZONE, "output").unwrap().unwrap(), b"a\nb\n");
}

#[test]
fn lines_appended_since_the_build_are_copied_across_as_they_are() {
    let fs = mem();
    let base = setup(&fs, b"a\nb\n", b"a\nb\n");
    fs.append_lines(ZONE, "output", b"c\nd\n").unwrap();
    let out = fs.swap_in_next(ZONE, &base, &plan(1 << 20)).unwrap();
    assert!(matches!(out, SwapOutcome::Swapped { old_size: 8, tail: 4, .. }), "{out:?}");
    assert_eq!(text(&fs, "output"), "a\nb\nc\nd\n");
    assert_eq!(fs.line_state(ZONE, "output").unwrap().unwrap().counted.unwrap().lines, 4);
    // They have no record of their own and the sidecar has one before them: they keep its time.
    assert_eq!(text(&fs, "output.tsidx"), "{\"off\":0,\"ms\":1}
");
}

#[test]
fn a_sidecar_with_no_records_gets_one_for_the_copied_lines() {
    let fs = mem();
    let base = setup(&fs, b"a
b
", b"a
b
");
    fs.delete_files(ZONE, &["output.next.tsidx"]).unwrap();
    fs.append_lines(ZONE, "output", b"c
d
").unwrap();
    fs.swap_in_next(ZONE, &base, &plan(1 << 20)).unwrap();
    assert!(text(&fs, "output.tsidx").starts_with("{\"off\":4,\"ms\":"), "{}", text(&fs, "output.tsidx"));
}

#[test]
fn a_file_rewritten_since_the_build_is_stale_and_nothing_changes() {
    let fs = mem();
    let base = setup(&fs, b"a\nb\n", b"a\nb\n");
    fs.write_file(ZONE, "output", b"a\nB\n").unwrap();
    assert_eq!(fs.swap_in_next(ZONE, &base, &plan(1 << 20)).unwrap(), SwapOutcome::Stale);
    assert_eq!(text(&fs, "output"), "a\nB\n");
    assert!(exists(&fs, "output.next") && exists(&fs, "output.idx") && !exists(&fs, "output.consol"));
}

#[test]
fn a_file_that_shrank_is_stale() {
    let fs = mem();
    let base = setup(&fs, b"a\nb\n", b"a\nb\n");
    fs.replace_file(ZONE, "output", b"a\n", &[]).unwrap();
    assert_eq!(fs.swap_in_next(ZONE, &base, &plan(1 << 20)).unwrap(), SwapOutcome::Stale);
    assert_eq!(text(&fs, "output"), "a\n");
}

#[test]
fn a_build_that_does_not_end_on_a_line_boundary_is_stale() {
    let fs = mem();
    let mut base = setup(&fs, b"abc\ndef\n", b"abc\ndef\n");
    base.size = 6;
    assert_eq!(fs.swap_in_next(ZONE, &base, &plan(1 << 20)).unwrap(), SwapOutcome::Stale);
    assert_eq!(text(&fs, "output"), "abc\ndef\n");
}

#[test]
fn more_than_the_most_tail_is_behind_and_changes_nothing() {
    let fs = mem();
    let base = setup(&fs, b"a\n", b"a\n");
    fs.append_lines(ZONE, "output", b"bbbbbbbb\n").unwrap();
    assert_eq!(fs.swap_in_next(ZONE, &base, &plan(4)).unwrap(), SwapOutcome::Behind { old_size: 11 });
    assert_eq!(text(&fs, "output"), "a\nbbbbbbbb\n");
    assert_eq!(text(&fs, "output.next"), "a\n");
}

#[test]
fn an_unterminated_end_waits_until_the_file_has_been_idle_and_is_then_left_out() {
    let fs = mem();
    let base = setup(&fs, b"a\nb\n", b"a\nb\n");
    fs.append_data(ZONE, "output", b"c\n{\"type\"").unwrap();
    // Still being written: behind, however long the limit is not set.
    assert_eq!(fs.swap_in_next(ZONE, &base, &plan(1 << 20)).unwrap(), SwapOutcome::Behind { old_size: 13 });
    let mut idle = plan(1 << 20);
    idle.settle_ms = 3_600_000;
    assert_eq!(fs.swap_in_next(ZONE, &base, &idle).unwrap(), SwapOutcome::Behind { old_size: 13 }, "written a moment ago");
    assert_eq!(text(&fs, "output"), "a\nb\nc\n{\"type\"");
    idle.settle_ms = 1;
    std::thread::sleep(std::time::Duration::from_millis(30));
    let out = fs.swap_in_next(ZONE, &base, &idle).unwrap();
    assert!(matches!(out, SwapOutcome::Swapped { old_size: 13, tail: 9, .. }), "{out:?}");
    assert_eq!(text(&fs, "output"), "a\nb\nc\n", "the complete lines are copied, the torn fragment is not");
    assert_eq!(fs.line_state(ZONE, "output").unwrap().unwrap().counted.unwrap().lines, 3);
}

#[test]
fn a_file_that_ends_in_only_a_torn_fragment_swaps_with_nothing_copied() {
    let fs = mem();
    let base = setup(&fs, b"a\nb\n", b"a\nb\n");
    fs.append_data(ZONE, "output", b"{\"type\"").unwrap();
    let mut idle = plan(1 << 20);
    idle.settle_ms = 1;
    std::thread::sleep(std::time::Duration::from_millis(30));
    let out = fs.swap_in_next(ZONE, &base, &idle).unwrap();
    assert!(matches!(out, SwapOutcome::Swapped { old_size: 11, tail: 7, .. }), "{out:?}");
    assert_eq!(text(&fs, "output"), "a\nb\n");
    assert!(!exists(&fs, "output.next") && !exists(&fs, "output.idx"));
}

#[test]
fn a_missing_next_is_not_built() {
    let fs = mem();
    put(&fs, "output", b"a\n");
    let base = SwapBase { gen: gen(&fs, "output"), size: 2 };
    assert_eq!(fs.swap_in_next(ZONE, &base, &plan(1 << 20)).unwrap(), SwapOutcome::NotBuilt);
    assert_eq!(text(&fs, "output"), "a\n");
}

#[test]
fn a_failure_part_way_leaves_every_file_as_it_was() {
    let fs = mem();
    let base = setup(&fs, b"a\nfrag\nb\n", b"a\nb\n");
    let g_old = gen(&fs, "output");
    // The record is the last step; make it fail.
    fs.conn()
        .lock()
        .unwrap()
        .execute_batch(
            "CREATE TRIGGER no_consol BEFORE INSERT ON db_wave_file WHEN NEW.name = 'output.consol'
             BEGIN SELECT RAISE(ABORT, 'injected'); END;",
        )
        .unwrap();
    assert!(fs.swap_in_next(ZONE, &base, &plan(1 << 20)).is_err());
    assert_eq!(text(&fs, "output"), "a\nfrag\nb\n");
    assert_eq!(gen(&fs, "output"), g_old);
    assert_eq!(text(&fs, "output.next"), "a\nb\n");
    assert!(exists(&fs, "output.idx") && exists(&fs, "output.next.tsidx"));
    assert_eq!(text(&fs, "output.tsidx"), "{\"off\":0,\"ms\":1}\n");
}

#[test]
fn frames_move_with_their_file() {
    use super::frames::{CODEC_ZSTD, FRAME_PARTS};
    let fs = mem();
    let base = setup(&fs, b"a
", b"a
");
    // A built file big enough for one whole frame of parts, and the frame written.
    let line = "x".repeat(255) + "
";
    let big = line.repeat(5000);
    fs.append_lines(ZONE, "output.next", big.as_bytes()).unwrap();
    let pds = super::core::PART_DATA_SIZE as i64;
    let size = fs.line_state(ZONE, "output.next").unwrap().unwrap().size;
    assert!(size > (FRAME_PARTS as i64 + 1) * pds, "setup: the file must span a frame and more");
    let framed = fs.frame_parts(ZONE, "output.next", 0, FRAME_PARTS, CODEC_ZSTD).unwrap();
    assert!(matches!(framed, super::frames::FrameOutcome::Framed { .. }), "setup: {framed:?}");
    assert!(!fs.frame_starts(ZONE, "output.next").unwrap().is_empty());
    let want = text(&fs, "output.next");
    let out = fs.swap_in_next(ZONE, &base, &plan(1 << 20)).unwrap();
    assert!(matches!(out, SwapOutcome::Swapped { .. }), "{out:?}");
    assert_eq!(text(&fs, "output"), want, "the framed bytes read back under the new name");
    assert!(!fs.frame_starts(ZONE, "output").unwrap().is_empty(), "the frame moved with the file");
    assert!(fs.frame_starts(ZONE, "output.next").unwrap().is_empty());
}


#[test]
fn the_receive_times_of_the_copied_lines_move_with_them() {
    use super::swap::SwapStamps;
    let fs = mem();
    let base = setup(&fs, b"a\nb\n", b"a\nb\n");
    let read_to = fs.line_state(ZONE, "output.tsidx").unwrap().unwrap().size;
    // Two lines and a blank one between them appended since, each with its record: `c` at 4, `d` at 7.
    fs.append_data(ZONE, "output", b"c\n\nd\n").unwrap();
    fs.append_data(ZONE, "output.tsidx", b"{\"off\":4,\"ms\":50}\n{\"off\":7,\"ms\":60}\n").unwrap();
    let mut p = plan(1 << 20);
    p.stamps = Some(SwapStamps { old: "output.tsidx", read_to });
    let out = fs.swap_in_next(ZONE, &base, &p).unwrap();
    assert!(matches!(out, SwapOutcome::Swapped { tail: 5, .. }), "{out:?}");
    assert_eq!(text(&fs, "output"), "a\nb\nc\nd\n", "the blank line is not a line");
    let stamps = text(&fs, "output.tsidx");
    assert!(stamps.ends_with("{\"off\":4,\"ms\":50}\n{\"off\":6,\"ms\":60}\n"), "{stamps}");
}

#[test]
fn a_build_made_a_moment_ago_is_not_discarded_and_an_old_one_is() {
    let fs = mem();
    put(&fs, "output.next", b"x\n");
    put(&fs, "output.next.tsidx", b"y\n");
    assert!(!fs.discard_unless_fresh(ZONE, &["output.next", "output.next.tsidx"], 60_000).unwrap());
    assert!(exists(&fs, "output.next") && exists(&fs, "output.next.tsidx"));
    assert!(fs.discard_unless_fresh(ZONE, &["output.next", "output.next.tsidx"], 0).unwrap());
    assert!(!exists(&fs, "output.next") && !exists(&fs, "output.next.tsidx"));
    assert!(fs.discard_unless_fresh(ZONE, &["output.next", "output.next.tsidx"], 60_000).unwrap(), "nothing there is gone");
}

#[test]
fn an_in_place_rewrite_keeps_the_compact_prefix_and_replaces_only_the_end() {
    let fs = mem();
    put(&fs, "output", b"a\nb\nc\nfrag\n");
    put(&fs, "output.consol", b"{\"k\":\"old\"}\n");
    let base = SwapBase { gen: gen(&fs, "output"), size: 4 };
    let old = gen(&fs, "output");
    let plan = InPlacePlan {
        base,
        old_size: 11,
        kept_lines: 2,
        old_lines: 4,
        compacted: b"c\n",
        tail: b"d\n",
        new_gen: "0123456789abcdef",
        shorten: vec![],
        drop: vec![],
        rewrite: vec![("output.state.json", &|b: &[u8]| Some(b.to_vec()))],
        records: vec![("output.consol", b"{\"k\":\"done\"}\n".to_vec())],
    };
    written_at(&fs, "output", 1_000);
    let out = fs.compact_in_place(ZONE, "output", &plan).unwrap();
    assert!(matches!(out, SwapOutcome::Swapped { old_size: 11, tail: 2, .. }), "{out:?}");
    assert_eq!(fs.stat(ZONE, "output").unwrap().unwrap().modts, 1_000, "compacting is not writing");
    assert_eq!(text(&fs, "output"), "a\nb\nc\nd\n", "the prefix is kept and the end replaced");
    assert_ne!(gen(&fs, "output"), old, "a reader holding the old generation must reopen");
    assert_eq!(gen(&fs, "output"), "0123456789abcdef");
    let state = fs.line_state(ZONE, "output").unwrap().unwrap().counted.unwrap();
    assert_eq!(state.lines, 4, "the prefix lines plus the appended ones");
    assert_eq!(text(&fs, "output.consol"), "{\"k\":\"old\"}\n{\"k\":\"done\"}\n");
}

#[test]
fn an_in_place_rewrite_is_behind_when_the_file_grew_and_stale_when_it_was_rewritten() {
    let fs = mem();
    put(&fs, "output", b"a\nb\n");
    let plan = InPlacePlan {
        base: SwapBase { gen: gen(&fs, "output"), size: 2 },
        old_size: 4,
        kept_lines: 1,
        old_lines: 2,
        compacted: b"b\n",
        tail: b"",
        new_gen: "0123456789abcdef",
        shorten: vec![],
        drop: vec![],
        rewrite: vec![],
        records: vec![],
    };
    fs.append_lines(ZONE, "output", b"c\n").unwrap();
    assert_eq!(fs.compact_in_place(ZONE, "output", &plan).unwrap(), SwapOutcome::Behind { old_size: 6 });
    assert_eq!(text(&fs, "output"), "a\nb\nc\n", "nothing changed");
    fs.write_file(ZONE, "output", b"a\nB\n").unwrap();
    assert_eq!(fs.compact_in_place(ZONE, "output", &plan).unwrap(), SwapOutcome::Stale);
    assert_eq!(text(&fs, "output"), "a\nB\n", "nothing changed");
}

#[test]
fn an_in_place_rewrite_shortens_the_derived_files_for_the_kept_prefix() {
    let fs = mem();
    put(&fs, "output", b"a\nb\nc\nd\n");
    // The index's shape is not the primitive's business: a header and two 8-byte entries.
    let mut idx = Vec::new();
    idx.extend_from_slice(&4u64.to_le_bytes());
    idx.extend_from_slice(&0u64.to_le_bytes());
    idx.extend_from_slice(&2u64.to_le_bytes());
    fs.make_file(ZONE, "output.idx", FileMeta::new(), FileOpts::default()).unwrap();
    fs.append_data(ZONE, "output.idx", &idx).unwrap();
    put(&fs, "output.tsidx", b"{\"off\":0,\"ms\":1}\n{\"off\":2,\"ms\":2}\n{\"off\":4,\"ms\":3}\n");
    put(&fs, "output.next", b"x\n");
    let idx_size = idx.len() as i64;
    let ts_size = text(&fs, "output.tsidx").len() as i64;
    let header = 4u64.to_le_bytes();
    let new_records = b"{\"off\":4,\"ms\":30}\n";
    let plan = InPlacePlan {
        base: SwapBase { gen: gen(&fs, "output"), size: 4 },
        old_size: 8,
        kept_lines: 2,
        old_lines: 4,
        compacted: b"c\n",
        tail: b"d\n",
        new_gen: "0123456789abcdef",
        shorten: vec![
            Shorten::To {
                name: "output.idx",
                keep: 8 + 2 * 8,
                header: &header,
                meta: vec![("for_gen", serde_json::json!("0123456789abcdef"))],
                append: &[],
                expected_size: idx_size,
            },
            Shorten::To {
                name: "output.tsidx",
                keep: 34,
                header: &[],
                meta: vec![],
                append: new_records,
                expected_size: ts_size,
            },
            Shorten::Drop { name: "output.next" },
        ],
        drop: vec![],
        rewrite: vec![],
        records: vec![],
    };
    assert!(matches!(fs.compact_in_place(ZONE, "output", &plan).unwrap(), SwapOutcome::Swapped { .. }));
    let index = fs.read_file(ZONE, "output.idx").unwrap().unwrap();
    assert_eq!((index.len(), u64::from_le_bytes(index[..8].try_into().unwrap())), (24, 4), "two entries under a new header");
    let meta = fs.meta_db(ZONE, "output.idx").unwrap().unwrap();
    assert_eq!(meta.get("for_gen").and_then(|v| v.as_str()), Some("0123456789abcdef"), "relabelled");
    let stamps = text(&fs, "output.tsidx");
    assert_eq!(stamps, "{\"off\":0,\"ms\":1}\n{\"off\":2,\"ms\":2}\n{\"off\":4,\"ms\":30}\n", "the prefix kept, the tail appended");
    assert!(!exists(&fs, "output.next"), "a dropped derived file is gone");
}

#[test]
fn an_in_place_rewrite_drops_a_derived_file_whose_shortening_is_refused_and_the_reader_rebuilds() {
    use crate::backend::blockcontroller::shell::indexing::{output_index, rebuild_output_idx};
    let fs = mem();
    put(&fs, "output", b"a\nb\nc\nd\n");
    // The index describes the old file; the sidecar holds a record for each line.
    let mut idx = Vec::new();
    idx.extend_from_slice(&4u64.to_le_bytes());
    idx.extend_from_slice(&0u64.to_le_bytes());
    idx.extend_from_slice(&2u64.to_le_bytes());
    fs.make_file(ZONE, "output.idx", FileMeta::new(), FileOpts::default()).unwrap();
    fs.append_data(ZONE, "output.idx", &idx).unwrap();
    put(&fs, "output.tsidx", b"{\"off\":0,\"ms\":1}\n{\"off\":2,\"ms\":2}\n{\"off\":4,\"ms\":3}\n");
    let header = 4u64.to_le_bytes();
    // Both derived files grew after the pass computed the shortening: each `expected_size` is one
    // byte short of what is there now, so `shorten_derived_in_tx` refuses and writes nothing.
    let plan = InPlacePlan {
        base: SwapBase { gen: gen(&fs, "output"), size: 4 },
        old_size: 8,
        kept_lines: 2,
        old_lines: 4,
        compacted: b"c\n",
        tail: b"d\n",
        new_gen: "0123456789abcdef",
        shorten: vec![
            Shorten::To {
                name: "output.idx",
                keep: 8 + 2 * 8,
                header: &header,
                meta: vec![("for_gen", serde_json::json!("0123456789abcdef"))],
                append: &[],
                expected_size: idx.len() as i64 - 1,
            },
            Shorten::To {
                name: "output.tsidx",
                keep: 34,
                header: &[],
                meta: vec![],
                append: b"{\"off\":4,\"ms\":30}\n",
                expected_size: text(&fs, "output.tsidx").len() as i64 - 1,
            },
        ],
        drop: vec![],
        rewrite: vec![],
        records: vec![],
    };
    assert!(matches!(fs.compact_in_place(ZONE, "output", &plan).unwrap(), SwapOutcome::Swapped { .. }));
    assert_eq!(text(&fs, "output"), "a\nb\nc\nd\n", "the file itself is rewritten regardless");
    assert!(!exists(&fs, "output.idx"), "the stale index is dropped, not left behind");
    assert!(!exists(&fs, "output.tsidx"), "the stale sidecar is dropped too");
    // A reader finds no index and rebuilds it from the file, which is correct again.
    assert!(output_index(&fs, ZONE).unwrap().fresh_lines.is_none());
    let state = fs.line_state(ZONE, "output").unwrap().unwrap();
    let built = rebuild_output_idx(&fs, ZONE, state.size as u64, state.counted.map(|c| c.gen)).expect("a rebuild");
    assert_eq!(built, 4, "one entry per line");
    assert_eq!(output_index(&fs, ZONE).unwrap().fresh_lines, Some(4), "fresh after the rebuild");
}

#[test]
fn a_tail_with_no_record_of_its_own_keeps_the_time_of_the_record_before_it() {
    let fs = mem();
    let base = setup(&fs, b"a\nb\n", b"a\nb\n");
    fs.append_lines(ZONE, "output", b"c\n").unwrap();
    fs.swap_in_next(ZONE, &base, &plan(1 << 20)).unwrap();
    assert_eq!(text(&fs, "output.tsidx"), "{\"off\":0,\"ms\":1}\n", "no made-up time for the tail");
}

/// Measurement, not a CI test (#49143): where the swap's hold goes, by size.
///
/// A big old file and a tiny built one isolates the **delete** of the old file's
/// rows; a tiny old file and a big built one isolates the **rename** of the built
/// rows; both big is what the hourly pass does. Run with
/// `cargo test -p srv-core --lib filestore::tests_swap::swap_hold_by_size -- --ignored --nocapture`
#[test]
#[ignore]
fn swap_hold_by_size() {
    use std::time::Instant;
    const MIB: usize = 1 << 20;
    // Line-shaped, ending on a content line: a trailing blank line would be dropped by the store and
    // the base would then be past the file's size (`Stale`).
    fn body(n: usize, tag: u8) -> Vec<u8> {
        let line = [tag; 16];
        let mut v = Vec::with_capacity(n + 17);
        while v.len() < n {
            v.extend_from_slice(&line);
            v.push(b'\n');
        }
        v
    }
    // (label, old bytes, built bytes)
    let cases = [
        ("delete 64 MiB old, tiny built", 64 * MIB, 0usize),
        ("tiny old, rename 64 MiB built", 0, 64 * MIB),
        ("both 64 MiB (the pass's shape)", 64 * MIB, 64 * MIB),
        ("both 8 MiB", 8 * MIB, 8 * MIB),
        ("both 128 MiB", 128 * MIB, 128 * MIB),
        ("tiny both (fixed cost)", 0, 0),
    ];
    for (label, old_n, next_n) in cases {
        let dir = tempfile::tempdir().unwrap();
        let fs = FileStore::open(&dir.path().join("filestore.db")).unwrap();
        let old = if old_n == 0 { b"a\n".to_vec() } else { body(old_n, b'o') };
        let new = if next_n == 0 { b"a\n".to_vec() } else { body(next_n, b'n') };
        let base = setup(&fs, &old, &new);
        let started = Instant::now();
        let out = fs.swap_in_next(ZONE, &base, &plan(0)).unwrap();
        let took = started.elapsed();
        println!(
            "{label}: {:?} (old {} KiB, built {} KiB, {out:?})",
            took,
            old.len() / 1024,
            new.len() / 1024
        );
        drop(fs);
        drop(dir);
    }
}

#[test]
fn a_snapshot_is_rewritten_in_the_same_transaction_and_a_failure_leaves_it() {
    let fs = mem();
    let base = setup(&fs, b"a\nb\n", b"a\nb\n");
    put(&fs, "output.state.json", b"{\"highWaterMark\":10}\n");
    let bump = |b: &[u8]| -> Option<Vec<u8>> { Some(String::from_utf8_lossy(b).replace("10", "7").into_bytes()) };
    let mut p = plan(1 << 20);
    p.rewrite = vec![("output.state.json", &bump), ("missing.json", &bump)];
    fs.conn()
        .lock()
        .unwrap()
        .execute_batch(
            "CREATE TRIGGER no_consol BEFORE INSERT ON db_wave_file WHEN NEW.name = 'output.consol'
             BEGIN SELECT RAISE(ABORT, 'injected'); END;",
        )
        .unwrap();
    assert!(fs.swap_in_next(ZONE, &base, &p).is_err());
    assert_eq!(text(&fs, "output.state.json"), "{\"highWaterMark\":10}\n");
    fs.conn().lock().unwrap().execute_batch("DROP TRIGGER no_consol").unwrap();
    assert!(matches!(fs.swap_in_next(ZONE, &base, &p).unwrap(), SwapOutcome::Swapped { .. }));
    assert_eq!(text(&fs, "output.state.json"), "{\"highWaterMark\":7}\n");
}

/// The production shape: a multi-part transcript whose early parts are framed, rewritten in place at
/// a boundary that falls inside a frame, at a part edge, and at a frame edge.
#[test]
fn an_in_place_rewrite_of_a_framed_multi_part_file_keeps_every_byte_and_the_count() {
    use super::frames::{CODEC_ZSTD, FRAME_PARTS};
    for boundary_line in [1000usize, 768, 4096, 4097, 4500] {
        let fs = mem();
        let lines: Vec<String> = (0..5000).map(|i| format!("{:0>255}\n", i)).collect();
        let body = lines.concat();
        put(&fs, "output", body.as_bytes());
        let framed = fs.frame_parts(ZONE, "output", 0, FRAME_PARTS, CODEC_ZSTD).unwrap();
        assert!(matches!(framed, super::frames::FrameOutcome::Framed { .. }), "setup: {framed:?}");
        let covered = (boundary_line * 256) as i64;
        let base = SwapBase { gen: gen(&fs, "output"), size: covered };
        let compacted = "C".repeat(63) + "\n";
        let compacted = compacted.repeat(7);
        let tail = "T".repeat(127) + "\n";
        let plan = InPlacePlan {
            base,
            old_size: body.len() as i64,
            kept_lines: boundary_line as u64,
            old_lines: 5000,
            compacted: compacted.as_bytes(),
            tail: tail.as_bytes(),
            new_gen: "0123456789abcdef",
            shorten: vec![],
            drop: vec![],
            rewrite: vec![],
            records: vec![],
        };
        let out = fs.compact_in_place(ZONE, "output", &plan).unwrap();
        assert!(matches!(out, SwapOutcome::Swapped { .. }), "line {boundary_line}: {out:?}");
        let want = format!("{}{compacted}{tail}", &body[..covered as usize]);
        assert!(text(&fs, "output") == want, "line {boundary_line}: bytes differ");
        let st = fs.line_state(ZONE, "output").unwrap().unwrap();
        assert_eq!(st.size as usize, want.len(), "line {boundary_line}");
        assert_eq!(st.counted.unwrap().lines as usize, boundary_line + 8, "line {boundary_line}: counted lines");
        // A later ordinary append and a second in-place rewrite at the new boundary.
        fs.append_lines(ZONE, "output", b"later\n").unwrap();
        let want2 = format!("{want}later\n");
        assert!(text(&fs, "output") == want2, "line {boundary_line}: after append");
        let st = fs.line_state(ZONE, "output").unwrap().unwrap();
        let new_boundary = covered + compacted.len() as i64;
        let plan2 = InPlacePlan {
            base: SwapBase { gen: st.counted.as_ref().unwrap().gen.clone(), size: new_boundary },
            old_size: st.size,
            kept_lines: boundary_line as u64 + 7,
            old_lines: boundary_line as u64 + 9,
            compacted: b"",
            tail: b"T2\nlater\n",
            new_gen: "fedcba9876543210",
            shorten: vec![],
            drop: vec![],
            rewrite: vec![],
            records: vec![],
        };
        let out = fs.compact_in_place(ZONE, "output", &plan2).unwrap();
        assert!(matches!(out, SwapOutcome::Swapped { .. }), "line {boundary_line} second: {out:?}");
        let want3 = format!("{}{compacted}T2\nlater\n", &body[..covered as usize]);
        assert!(text(&fs, "output") == want3, "line {boundary_line}: second rewrite bytes");
        let n = fs.line_state(ZONE, "output").unwrap().unwrap().counted.unwrap().lines as usize;
        assert_eq!(n, want3.matches('\n').count(), "line {boundary_line}: final count");
    }
}
