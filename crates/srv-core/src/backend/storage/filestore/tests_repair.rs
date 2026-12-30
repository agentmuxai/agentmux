// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Rebuilding a damaged shared store (`repair.rs`): what can be read is kept, what cannot is named,
//! the damaged original is never deleted, and every interrupted state comes right.

use std::path::{Path, PathBuf};

use super::frames::{FrameOutcome, CODEC_ZSTD, FRAME_PARTS};
use super::repair::{self, Outcome, Paths};
use super::{FileMeta, FileOpts, FileStore};

const N: &str = "output";
const ZONES: [&str; 3] = ["agent:a:current", "agent:b:current", "agent:c:current"];

fn transcript(bytes: usize, seed: u64) -> Vec<u8> {
    let mut out = Vec::with_capacity(bytes + 1024);
    let mut x = seed;
    let mut n = 0u64;
    while out.len() < bytes {
        x = x.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        let body: String = (0..(40 + (x >> 40) as usize % 700)).map(|i| (b'a' + ((x >> (i % 48)) as u8 % 26)) as char).collect();
        out.extend_from_slice(format!("{{\"n\":{n},\"text\":\"{body}\"}}\n").as_bytes());
        n += 1;
    }
    out
}

/// A shared store with three transcripts, the first framed. Returns its path and what each reads.
fn store(dir: &Path) -> (PathBuf, Vec<Vec<u8>>) {
    let path = dir.join("filestore.db");
    let fs = FileStore::open_global_transcripts(&path).unwrap();
    let mut kept = Vec::new();
    for (i, zone) in ZONES.iter().enumerate() {
        let data = transcript(40 * 65536 + 777, i as u64 + 1);
        fs.make_file(zone, N, FileMeta::new(), FileOpts::default()).unwrap();
        fs.append_lines(zone, N, &data).unwrap();
        kept.push(data);
    }
    assert!(matches!(fs.frame_parts(ZONES[0], N, 0, FRAME_PARTS, CODEC_ZSTD).unwrap(), FrameOutcome::Framed { .. }));
    fs.checkpoint_truncate_apart().unwrap();
    (path, kept)
}

/// Overwrite the frame table's root page, as a cross-linked page looks to a query that walks it.
fn damage_the_frame_table(path: &Path) {
    use std::io::{Seek, SeekFrom, Write};
    let root: i64 = {
        let c = rusqlite::Connection::open(path).unwrap();
        c.query_row("SELECT rootpage FROM sqlite_master WHERE name = 'db_file_frame'", [], |r| r.get(0)).unwrap()
    };
    let mut f = std::fs::OpenOptions::new().write(true).open(path).unwrap();
    f.seek(SeekFrom::Start((root as u64 - 1) * 4096)).unwrap();
    f.write_all(&[0xFFu8; 4096]).unwrap();
}

fn checks_out(path: &Path) -> bool {
    let c = rusqlite::Connection::open(path).unwrap();
    repair::check(&c).is_ok()
}

fn alone() -> Option<String> {
    None
}

fn no_restore(_: &FileStore, _: &[String]) {}

#[test]
fn a_store_that_passes_its_check_is_left_as_it_is() {
    let dir = tempfile::tempdir().unwrap();
    let (path, _) = store(dir.path());
    assert_eq!(repair::run_at_start(&path, alone, no_restore, 1), Outcome::NotRequested);
    repair::request(&path, "test", None, 1).unwrap();
    let before = std::fs::read(&path).unwrap();
    assert_eq!(repair::run_at_start(&path, alone, no_restore, 2), Outcome::NotNeeded);
    assert_eq!(std::fs::read(&path).unwrap(), before, "not a byte of it written");
    assert!(!repair::requested(&path), "the request is dropped");
}

#[test]
fn a_damaged_store_is_rebuilt_keeping_what_reads_and_naming_what_does_not() {
    let dir = tempfile::tempdir().unwrap();
    let (path, kept) = store(dir.path());
    // What is derived from the framed transcript: a line index, and a counter set on its file.
    {
        let fs = FileStore::open_global_transcripts(&path).unwrap();
        fs.make_file(ZONES[0], "output.idx", FileMeta::new(), FileOpts::default()).unwrap();
        fs.append_lines(ZONES[0], "output.idx", b"{}\n").unwrap();
        fs.make_file(ZONES[1], "output.idx", FileMeta::new(), FileOpts::default()).unwrap();
        fs.append_lines(ZONES[1], "output.idx", b"{}\n").unwrap();
        fs.checkpoint_truncate_apart().unwrap();
    }
    rusqlite::Connection::open(&path).unwrap().execute("UPDATE db_wave_file SET lines = 7, lines_size = 99 WHERE name = 'output'", []).unwrap();
    damage_the_frame_table(&path);
    assert!(!checks_out(&path), "the damage is real");
    let original = std::fs::read(&path).unwrap();

    repair::request(&path, "test", None, 1).unwrap();
    let restored = std::cell::RefCell::new(Vec::new());
    let restore = |fs: &FileStore, zones: &[String]| {
        // It is given the rebuilt store, with the other zones whole, before anything else can write to it.
        assert_eq!(fs.read_file(ZONES[1], N).unwrap().unwrap(), kept[1]);
        restored.borrow_mut().extend_from_slice(zones);
    };
    let Outcome::Done(last) = repair::run_at_start(&path, alone, restore, 7) else { panic!("expected Done") };
    assert_eq!(*restored.borrow(), vec![ZONES[0].to_string()], "the damaged conversation is put back, once");
    assert!(!last.restore_pending && !repair::needs_start(&path), "and it is done");

    // The damaged original is kept, whole, and the request is gone.
    assert_eq!(std::fs::read(&last.kept_as).unwrap(), original);
    assert!(last.kept_as.ends_with(".damaged-7"), "{}", last.kept_as);
    assert!(!repair::requested(&path));
    assert!(checks_out(&path), "the new store passes its check");

    // What was on the damaged page is named, with its zone; the other zones are whole.
    assert!(last.rows_lost >= 1, "{last:?}");
    assert!(last.lost.iter().all(|l| l.table == "db_file_frame" && l.zone.as_deref() == Some(ZONES[0])), "{:?}", last.lost);
    assert_eq!(last.damaged_zones, vec![ZONES[0].to_string()]);
    let fs = FileStore::open_global_transcripts(&path).unwrap();
    assert_eq!(fs.read_file(ZONES[1], N).unwrap().unwrap(), kept[1]);
    assert_eq!(fs.read_file(ZONES[2], N).unwrap().unwrap(), kept[2]);
    assert_eq!(fs.stat(ZONES[0], N).unwrap().unwrap().size, kept[0].len() as i64, "the file's row is kept");
    assert_eq!(repair::status(&path).1.unwrap().rows_lost, last.rows_lost);
    // What was derived from the zone that lost rows is dropped, so the app counts and indexes what is left;
    // another zone keeps its own.
    assert!(fs.stat(ZONES[0], "output.idx").unwrap().is_none());
    assert!(fs.stat(ZONES[1], "output.idx").unwrap().is_some());
    let counted = |zone: &str| -> Option<i64> {
        let c = rusqlite::Connection::open(&path).unwrap();
        c.query_row("SELECT lines FROM db_wave_file WHERE zoneid = ?1 AND name = 'output'", [zone], |r| r.get(0)).unwrap()
    };
    assert_eq!(counted(ZONES[0]), None);
    assert_eq!(counted(ZONES[1]), Some(7));
}

#[test]
fn a_zone_whose_frame_does_not_decode_is_put_back_though_the_store_passes_its_check() {
    let dir = tempfile::tempdir().unwrap();
    let (path, _) = store(dir.path());
    // The table is sound, so there is nothing to rebuild; the zones that named damage are still restored.
    repair::request(&path, "read", Some(ZONES[0]), 1).unwrap();
    repair::request(&path, "read", Some(ZONES[0]), 2).unwrap();
    repair::request(&path, "append", Some(ZONES[2]), 3).unwrap();
    assert_eq!(repair::status(&path).0.unwrap().zones, vec![ZONES[0].to_string(), ZONES[2].to_string()]);
    let restored = std::cell::RefCell::new(Vec::new());
    let restore = |_: &FileStore, zones: &[String]| restored.borrow_mut().extend_from_slice(zones);
    assert!(matches!(repair::run_at_start(&path, alone, restore, 4), Outcome::Done(_)));
    assert_eq!(*restored.borrow(), vec![ZONES[0].to_string(), ZONES[2].to_string()]);
    assert!(!repair::requested(&path) && !repair::needs_start(&path));
}

/// The record of a start that rebuilt nothing says nothing of an earlier repair as its own, but finishes that of one that
/// was cut off, and carries a finished rebuild's record beside it.
#[test]
fn a_sound_store_takes_over_only_the_record_of_a_repair_that_was_cut_off() {
    let dir = tempfile::tempdir().unwrap();
    let (path, _) = store(dir.path());
    let earlier = repair::Last { at_ms: 1, kept_as: "filestore.db.damaged-1".into(), before_bytes: 9, after_bytes: 8, rows_lost: 5, damaged_zones: vec![ZONES[1].to_string()], ..Default::default() };
    let record_after = |earlier: &repair::Last| {
        std::fs::write(Paths::for_db(&path).last, serde_json::to_vec(earlier).unwrap()).unwrap();
        repair::request(&path, "read", Some(ZONES[0]), 2).unwrap();
        assert!(matches!(repair::run_at_start(&path, alone, no_restore, 3), Outcome::Done(_)));
        repair::status(&path).1.unwrap()
    };
    assert_eq!(record_after(&earlier), repair::Last { at_ms: 3, damaged_zones: vec![ZONES[0].to_string()], put_back_only: vec![ZONES[0].to_string()], earlier: vec![earlier.clone()], ..Default::default() });
    let after_bytes = std::fs::metadata(&path).unwrap().len();
    let before_its_restore = repair::Last { restore_pending: true, ..earlier.clone() };
    let both = vec![ZONES[1].to_string(), ZONES[0].to_string()];
    assert_eq!(record_after(&before_its_restore), repair::Last { at_ms: 3, after_bytes, damaged_zones: both, put_back_only: vec![ZONES[0].to_string()], ..earlier.clone() });
    // Cut off right past the swap, with nothing of its own to put back.
    let past_the_swap = repair::Last { after_bytes: 0, damaged_zones: vec![], ..earlier };
    let finished = record_after(&past_the_swap);
    let read = vec![ZONES[0].to_string()];
    assert_eq!(finished, repair::Last { at_ms: 3, after_bytes, damaged_zones: read.clone(), put_back_only: read, ..past_the_swap.clone() });
    assert_eq!(record_after(&finished).before_bytes, 0, "it has ended now, so it is not taken over again");
    // The same with a request that names no zone.
    std::fs::write(Paths::for_db(&path).last, serde_json::to_vec(&past_the_swap).unwrap()).unwrap();
    repair::request(&path, "quick_check", None, 4).unwrap();
    assert_eq!(repair::run_at_start(&path, alone, no_restore, 5), Outcome::NotNeeded);
    assert_eq!(repair::status(&path).1, Some(repair::Last { after_bytes, ..past_the_swap }));
}

#[test]
fn nothing_is_rebuilt_while_another_srv_runs_and_the_request_waits() {
    let dir = tempfile::tempdir().unwrap();
    let (path, _) = store(dir.path());
    damage_the_frame_table(&path);
    repair::request(&path, "test", None, 1).unwrap();
    let other = || Some("agentmux-srv (pid 7) is running".to_string());
    assert_eq!(repair::run_at_start(&path, other, no_restore, 2), Outcome::Waiting("agentmux-srv (pid 7) is running".to_string()));
    assert!(repair::requested(&path), "it is asked again at the next start");
    assert!(!checks_out(&path), "the store is as it was");
    // An srv that shows up after the rebuild, before the swap, stops it too.
    let calls = std::cell::Cell::new(0);
    let late = || {
        calls.set(calls.get() + 1);
        (calls.get() > 1).then(|| "a late srv".to_string())
    };
    assert_eq!(repair::run_at_start(&path, late, no_restore, 3), Outcome::Waiting("a late srv".to_string()));
    assert!(!Paths::for_db(&path).new.exists(), "the rebuilt file is removed");
    assert!(!checks_out(&path));
}

#[test]
fn a_swap_interrupted_between_its_renames_puts_the_original_back() {
    let dir = tempfile::tempdir().unwrap();
    let (path, _) = store(dir.path());
    let paths = Paths::for_db(&path);
    std::fs::rename(&path, &paths.pre).unwrap();
    std::fs::write(&paths.new, b"half a store").unwrap();
    repair::recover(&paths);
    assert!(path.exists() && !paths.pre.exists() && !paths.new.exists());
    assert!(checks_out(&path));
}

#[test]
fn a_swap_that_finished_keeps_the_original_where_a_repair_keeps_it() {
    let dir = tempfile::tempdir().unwrap();
    let (path, _) = store(dir.path());
    let paths = Paths::for_db(&path);
    std::fs::copy(&path, &paths.pre).unwrap();
    repair::recover(&paths);
    assert!(path.exists() && !paths.pre.exists());
    assert!(std::fs::read_dir(dir.path()).unwrap().flatten().any(|e| e.file_name().to_string_lossy().contains(".damaged-")));
}

#[test]
fn a_start_after_a_crash_past_the_swap_still_puts_the_conversations_back() {
    let dir = tempfile::tempdir().unwrap();
    let (path, _) = store(dir.path());
    // The swap was done and the process died before the restore: the store is whole, no request is left,
    // and the result written before the swap still names the zones.
    let paths = Paths::for_db(&path);
    let pending = repair::Last { at_ms: 5, damaged_zones: vec![ZONES[0].to_string()], restore_pending: true, ..Default::default() };
    std::fs::write(&paths.last, serde_json::to_vec(&pending).unwrap()).unwrap();
    assert!(repair::needs_start(&path));
    let restored = std::cell::RefCell::new(Vec::new());
    let restore = |_: &FileStore, zones: &[String]| restored.borrow_mut().extend_from_slice(zones);
    assert!(matches!(repair::run_at_start(&path, alone, restore, 9), Outcome::Done(_)));
    assert_eq!(*restored.borrow(), vec![ZONES[0].to_string()]);
    assert!(!repair::needs_start(&path));
    assert_eq!(repair::run_at_start(&path, alone, no_restore, 10), Outcome::NotRequested, "once");
}

// A rebuilt store that read every row makes the damaged original redundant: it is erased, not kept.

fn put_original(paths: &Paths) {
    std::fs::write(&paths.pre, vec![0xABu8; 70_000]).unwrap();
    std::fs::write(super::reclaim::sidecar(&paths.pre, "-wal"), vec![0xCDu8; 9_000]).unwrap();
}

fn put_rebuilt(paths: &Paths) {
    let c = rusqlite::Connection::open(&paths.db).unwrap();
    c.execute_batch("CREATE TABLE t(a INTEGER PRIMARY KEY, b TEXT); INSERT INTO t(b) VALUES ('x');").unwrap();
}

#[test]
fn an_original_whose_rows_were_all_copied_is_overwritten_and_deleted() {
    let dir = tempfile::tempdir().unwrap();
    let paths = Paths::for_db(&dir.path().join("filestore.db"));
    put_rebuilt(&paths);
    put_original(&paths);
    let kept = paths.damaged(5);
    super::erase::seen::take();
    assert_eq!(repair::settle_original(&paths, &kept, true), repair::Settled::Erased);
    assert!(!paths.pre.exists() && !kept.exists());
    assert!(!super::reclaim::sidecar(&paths.pre, "-wal").exists());
    let erased = super::erase::seen::take();
    assert_eq!(erased.len(), 2, "the original and its log: {erased:?}");
    assert!(erased.iter().all(|e| e.2), "each read back as zeros before it was unlinked");
}

#[test]
fn an_original_with_unread_rows_is_kept_whole() {
    let dir = tempfile::tempdir().unwrap();
    let paths = Paths::for_db(&dir.path().join("filestore.db"));
    put_original(&paths);
    let kept = paths.damaged(5);
    super::erase::seen::take();
    assert_eq!(repair::settle_original(&paths, &kept, false), repair::Settled::Kept(kept.clone()));
    assert_eq!(std::fs::read(&kept).unwrap(), vec![0xABu8; 70_000]);
    assert!(!paths.pre.exists());
    assert!(super::erase::seen::take().is_empty(), "nothing was overwritten");
}

#[test]
fn an_original_that_was_not_verified_is_kept() {
    let dir = tempfile::tempdir().unwrap();
    let paths = Paths::for_db(&dir.path().join("filestore.db"));
    put_original(&paths);
    let kept = paths.damaged(5);
    assert_eq!(repair::settle_original(&paths, &kept, false), repair::Settled::Kept(kept.clone()));
    assert!(kept.exists());
}

#[test]
fn a_swap_that_finished_after_a_verified_copy_erases_the_original() {
    let dir = tempfile::tempdir().unwrap();
    let (path, _) = store(dir.path());
    let paths = Paths::for_db(&path);
    std::fs::copy(&path, &paths.pre).unwrap();
    super::reclaim::write_json(&paths.last, &repair::Last { rows_copied: 9, rows_lost: 0, original_verified: true, ..Default::default() }).unwrap();
    super::erase::seen::take();
    repair::recover(&paths);
    assert!(path.exists() && !paths.pre.exists());
    assert!(!std::fs::read_dir(dir.path()).unwrap().flatten().any(|e| e.file_name().to_string_lossy().contains(".damaged-")));
    assert!(super::erase::seen::take().iter().any(|e| e.0 == paths.pre && e.2), "the original was overwritten first");
}

// The record of the interrupted repair named the `.damaged` path the original would be kept at; once
// recovery erases the original instead, the record must not point at a file that never existed.
#[test]
fn a_swap_that_finished_and_erased_the_original_clears_the_kept_path_in_the_record() {
    let dir = tempfile::tempdir().unwrap();
    let (path, _) = store(dir.path());
    let paths = Paths::for_db(&path);
    std::fs::copy(&path, &paths.pre).unwrap();
    let kept = paths.damaged(7);
    let recorded = repair::Last {
        at_ms: 11,
        kept_as: kept.to_string_lossy().into_owned(),
        original_verified: true,
        rows_copied: 9,
        before_bytes: 123,
        ..Default::default()
    };
    super::reclaim::write_json(&paths.last, &recorded).unwrap();
    repair::recover(&paths);
    assert!(!paths.pre.exists() && !kept.exists());
    let after = super::reclaim::read_json::<repair::Last>(&paths.last).expect("the record is still there");
    assert_eq!(after.kept_as, "", "it names no file");
    assert!(after.original_verified);
    assert_eq!((after.at_ms, after.rows_copied, after.before_bytes), (11, 9, 123), "the rest of the record is as it was");
}

#[test]
fn a_swap_that_finished_and_kept_the_original_leaves_the_kept_path_in_the_record() {
    let dir = tempfile::tempdir().unwrap();
    let (path, _) = store(dir.path());
    let paths = Paths::for_db(&path);
    std::fs::copy(&path, &paths.pre).unwrap();
    let kept = paths.damaged(7);
    let recorded = repair::Last { kept_as: kept.to_string_lossy().into_owned(), original_verified: false, rows_copied: 9, ..Default::default() };
    super::reclaim::write_json(&paths.last, &recorded).unwrap();
    repair::recover(&paths);
    let after = super::reclaim::read_json::<repair::Last>(&paths.last).unwrap();
    assert_eq!(after.kept_as, recorded.kept_as);
}

#[test]
fn a_swap_that_finished_after_a_copy_that_lost_rows_keeps_the_original() {
    let dir = tempfile::tempdir().unwrap();
    let (path, _) = store(dir.path());
    let paths = Paths::for_db(&path);
    std::fs::copy(&path, &paths.pre).unwrap();
    super::reclaim::write_json(&paths.last, &repair::Last { rows_copied: 9, rows_lost: 2, ..Default::default() }).unwrap();
    repair::recover(&paths);
    assert!(std::fs::read_dir(dir.path()).unwrap().flatten().any(|e| e.file_name().to_string_lossy().contains(".damaged-")));
}

// The loss count is not proof (a row the primary-key index does not list is never counted), so the
// original is erased only when each table also counts the same, by a scan of the table, in both stores.

#[test]
fn two_stores_with_the_same_rows_count_the_same() {
    let dir = tempfile::tempdir().unwrap();
    let (path, _) = store(dir.path());
    let copy = dir.path().join("copy.db");
    std::fs::copy(&path, &copy).unwrap();
    assert!(repair::same_row_counts(&path, &copy));
}

#[test]
fn a_store_missing_a_row_the_original_has_does_not_count_the_same() {
    let dir = tempfile::tempdir().unwrap();
    let (path, _) = store(dir.path());
    let copy = dir.path().join("copy.db");
    std::fs::copy(&path, &copy).unwrap();
    {
        let c = rusqlite::Connection::open(&copy).unwrap();
        let gone = c.execute("DELETE FROM db_file_data WHERE rowid = (SELECT min(rowid) FROM db_file_data)", []).unwrap();
        assert_eq!(gone, 1);
    }
    assert!(!repair::same_row_counts(&path, &copy));
}

#[test]
fn a_store_that_does_not_open_does_not_count_the_same() {
    let dir = tempfile::tempdir().unwrap();
    let (path, _) = store(dir.path());
    assert!(!repair::same_row_counts(&path, &dir.path().join("missing.db")));
}

#[test]
fn a_swap_that_finished_after_a_copy_that_was_not_verified_keeps_the_original() {
    let dir = tempfile::tempdir().unwrap();
    let (path, _) = store(dir.path());
    let paths = Paths::for_db(&path);
    std::fs::copy(&path, &paths.pre).unwrap();
    // No lost rows recorded, but the counts were not proved equal.
    super::reclaim::write_json(&paths.last, &repair::Last { rows_copied: 9, rows_lost: 0, original_verified: false, ..Default::default() }).unwrap();
    repair::recover(&paths);
    assert!(std::fs::read_dir(dir.path()).unwrap().flatten().any(|e| e.file_name().to_string_lossy().contains(".damaged-")));
}

#[test]
fn a_verified_original_is_kept_when_the_rebuilt_store_cannot_be_flushed() {
    let dir = tempfile::tempdir().unwrap();
    let paths = Paths::for_db(&dir.path().join("filestore.db"));
    // No rebuilt store at `paths.db`: nothing to make durable, so the original must not be destroyed.
    put_original(&paths);
    let kept = paths.damaged(5);
    super::erase::seen::take();
    assert_eq!(repair::settle_original(&paths, &kept, true), repair::Settled::Kept(kept.clone()));
    assert_eq!(std::fs::read(&kept).unwrap(), vec![0xABu8; 70_000]);
    assert!(super::erase::seen::take().is_empty(), "nothing was overwritten");
}

#[test]
fn the_regular_check_asks_for_a_repair_but_not_again_within_a_week_of_one_that_was_given_up() {
    const DAY: u64 = 24 * 60 * 60 * 1000;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("filestore.db");
    assert!(repair::request_by_check(&path, 1).unwrap() && repair::requested(&path), "asked for");
    repair::cancel(&path).unwrap();

    let gave_up = repair::Last { at_ms: DAY, error: Some("no".into()), ..Default::default() };
    std::fs::write(Paths::for_db(&path).last, serde_json::to_vec(&gave_up).unwrap()).unwrap();
    assert!(!repair::request_by_check(&path, 7 * DAY).unwrap() && !repair::requested(&path), "six days after it");
    assert!(repair::request_by_check(&path, 8 * DAY).unwrap() && repair::requested(&path), "a week after it");
}

#[test]
fn a_store_is_unfinished_from_the_damage_to_the_end_of_its_repair() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("filestore.db");
    let last = |l: &repair::Last| std::fs::write(Paths::for_db(&path).last, serde_json::to_vec(l).unwrap()).unwrap();
    assert!(!repair::unfinished(&path, Some(true)));
    assert!(repair::unfinished(&path, None), "not known before this process's first check has ended");
    assert!(repair::unfinished(&path, Some(false)), "this process's check found a problem");
    repair::request(&path, "read", None, 1).unwrap();
    assert!(repair::unfinished(&path, Some(true)), "a repair is asked for, whatever the check says");
    repair::cancel(&path).unwrap();
    last(&repair::Last { restore_pending: true, ..Default::default() });
    assert!(repair::unfinished(&path, Some(true)), "conversations are still to be put back");
    last(&repair::Last { error: Some("no".into()), ..Default::default() });
    assert!(!repair::unfinished(&path, Some(true)), "given up, and a check that passed since then settles it");
    last(&repair::Last::default());
    assert!(!repair::unfinished(&path, Some(true)), "repaired");
}

#[test]
fn a_rebuild_carries_the_record_of_the_one_before_it() {
    let dir = tempfile::tempdir().unwrap();
    let (path, _) = store(dir.path());
    let before = repair::Last { at_ms: 1, kept_as: "filestore.db.damaged-1".into(), before_bytes: 9, rows_lost: 5, ..Default::default() };
    std::fs::write(Paths::for_db(&path).last, serde_json::to_vec(&before).unwrap()).unwrap();
    damage_the_frame_table(&path);
    repair::request(&path, "test", None, 2).unwrap();
    assert!(matches!(repair::run_at_start(&path, alone, no_restore, 3), Outcome::Done(_)));
    assert_eq!(repair::status(&path).1.unwrap().earlier, vec![before]);
}

#[test]
fn a_swap_that_fails_leaves_no_record_of_a_rebuild() {
    let dir = tempfile::tempdir().unwrap();
    let (path, _) = store(dir.path());
    let paths = Paths::for_db(&path);
    let before = repair::Last { at_ms: 1, kept_as: "filestore.db.damaged-1".into(), before_bytes: 9, after_bytes: 8, rows_lost: 5, ..Default::default() };
    std::fs::write(&paths.last, serde_json::to_vec(&before).unwrap()).unwrap();
    damage_the_frame_table(&path);
    repair::request(&path, "test", None, 2).unwrap();
    // The rebuilt file is gone when it is to be moved in (`others` is asked again right before), so the original goes back.
    let asked = std::cell::Cell::new(0);
    let others = || {
        asked.set(asked.get() + 1);
        if asked.get() == 2 {
            std::fs::remove_file(&paths.new).unwrap();
        }
        None
    };
    assert!(matches!(repair::run_at_start(&path, others, no_restore, 3), Outcome::Failed(_)));
    assert!(!checks_out(&path), "the original is where it was");
    assert_eq!(repair::status(&path).1, Some(before), "the record says only what happened");
}

#[test]
fn a_try_stopped_before_its_swap_leaves_no_record_of_a_rebuild() {
    let dir = tempfile::tempdir().unwrap();
    let paths = Paths::for_db(&dir.path().join("filestore.db"));
    put_rebuilt(&paths);
    std::fs::write(&paths.new, b"a rebuilt store that was not moved in").unwrap();
    let marker = repair::Marker { requested_at_ms: 2, last_try_ms: 3, ..Default::default() };
    std::fs::write(&paths.marker, serde_json::to_vec(&marker).unwrap()).unwrap();
    let written = repair::Last { at_ms: 3, before_bytes: 9, ..Default::default() };
    std::fs::write(&paths.last, serde_json::to_vec(&written).unwrap()).unwrap();
    repair::recover(&paths);
    assert_eq!(repair::status(&paths.db).1, None);
}

/// A record that says conversations of `ZONES[1]` are still to be put back.
fn owing(paths: &Paths, record: repair::Last) -> repair::Last {
    let record = repair::Last { at_ms: 1, damaged_zones: vec![ZONES[1].to_string()], restore_pending: true, ..record };
    std::fs::write(&paths.last, serde_json::to_vec(&record).unwrap()).unwrap();
    record
}

/// A start whose rebuilt file is gone when it is to be moved in (`others` is asked again right before).
fn run_with_a_failing_swap(path: &Path, now_ms: u64) -> Outcome {
    let asked = std::cell::Cell::new(0);
    let others = || {
        asked.set(asked.get() + 1);
        if asked.get() == 2 {
            std::fs::remove_file(Paths::for_db(path).new).unwrap();
        }
        None
    };
    repair::run_at_start(path, others, no_restore, now_ms)
}

/// A start that succeeds in whatever it was asked for, and the zones it put back.
fn run_and_note_what_is_put_back(path: &Path, now_ms: u64) -> (Outcome, Vec<String>) {
    let restored = std::cell::RefCell::new(Vec::new());
    let outcome = repair::run_at_start(path, alone, |_, zones| restored.borrow_mut().extend_from_slice(zones), now_ms);
    (outcome, restored.into_inner())
}

#[test]
fn a_second_rebuild_still_puts_back_what_the_first_one_owes() {
    let dir = tempfile::tempdir().unwrap();
    let (path, _) = store(dir.path());
    owing(&Paths::for_db(&path), repair::Last { before_bytes: 9, after_bytes: 8, rows_lost: 5, ..Default::default() });
    damage_the_frame_table(&path);
    repair::request(&path, "test", None, 2).unwrap();
    let (outcome, restored) = run_and_note_what_is_put_back(&path, 3);
    assert!(matches!(outcome, Outcome::Done(_)), "{outcome:?}");
    assert_eq!(restored, vec![ZONES[0].to_string(), ZONES[1].to_string()], "what this rebuild lost and what the first still owes");
    let last = repair::status(&path).1.unwrap();
    assert!(!last.restore_pending);
    assert_eq!(last.put_back_only, vec![ZONES[1].to_string()], "this rebuild lost nothing of the one only owed");
    assert_eq!(last.earlier.iter().map(|l| l.rows_lost).collect::<Vec<_>>(), vec![5], "what the first rebuild lost is still told");
}

#[test]
fn a_repair_that_is_given_up_still_owes_what_the_one_before_it_did() {
    let dir = tempfile::tempdir().unwrap();
    let (path, _) = store(dir.path());
    owing(&Paths::for_db(&path), repair::Last { before_bytes: 9, after_bytes: 8, rows_lost: 5, ..Default::default() });
    damage_the_frame_table(&path);
    repair::request(&path, "test", None, 2).unwrap();
    assert!(matches!(run_with_a_failing_swap(&path, 3), Outcome::Failed(_)));
    let later = 3 + 60 * 60 * 1000;
    assert!(matches!(run_with_a_failing_swap(&path, later), Outcome::Failed(_)));
    let last = repair::status(&path).1.unwrap();
    assert!(last.error.is_some() && !repair::requested(&path), "given up: {last:?}");
    assert_eq!((last.restore_pending, last.damaged_zones), (true, vec![ZONES[1].to_string()]), "still owed");
    assert!(repair::unfinished(&path, Some(true)), "other copies are kept meanwhile");
    assert!(!repair::needs_start(&path), "nothing to do until a repair is asked for again");
    repair::request(&path, "test", None, later + 1).unwrap();
    let (_, restored) = run_and_note_what_is_put_back(&path, later + 2);
    assert!(restored.contains(&ZONES[1].to_string()), "the repair that works puts it back: {restored:?}");
}

#[test]
fn a_store_that_passes_its_check_takes_what_a_given_up_repair_owes() {
    let dir = tempfile::tempdir().unwrap();
    let (path, _) = store(dir.path());
    owing(&Paths::for_db(&path), repair::Last { error: Some("no space".into()), ..Default::default() });
    repair::request(&path, "test", None, 2).unwrap();
    let (_, restored) = run_and_note_what_is_put_back(&path, 3);
    assert_eq!(restored, vec![ZONES[1].to_string()]);
    let last = repair::status(&path).1.unwrap();
    assert!(!last.restore_pending && last.error.is_none(), "{last:?}");
}

#[test]
fn a_swap_that_fails_keeps_what_was_owed_with_no_rebuild_behind_it() {
    let dir = tempfile::tempdir().unwrap();
    let (path, _) = store(dir.path());
    let before = owing(&Paths::for_db(&path), repair::Last::default());
    damage_the_frame_table(&path);
    repair::request(&path, "test", None, 2).unwrap();
    assert!(matches!(run_with_a_failing_swap(&path, 3), Outcome::Failed(_)));
    assert_eq!(repair::status(&path).1, Some(before));
}

/// A damaged store as a stopped computer leaves it: its last message is only in the `-wal`. Returns the store, how many bytes
/// that conversation has with it, and what keeps the store's folder.
fn stopped_with_a_message_in_the_log() -> (PathBuf, usize, tempfile::TempDir) {
    let (made, dir) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (live, _) = store(made.path());
    let path = dir.path().join("filestore.db");
    let last_message = b"{\"text\":\"the last thing said before the computer stopped\"}\n";
    std::fs::copy(&live, &path).unwrap();
    damage_the_frame_table(&path);
    let wal = super::reclaim::sidecar(&path, "-wal");
    {
        let fs = FileStore::open_global_transcripts(&live).unwrap();
        fs.append_lines(ZONES[2], N, last_message).unwrap();
        std::fs::copy(super::reclaim::sidecar(&live, "-wal"), &wal).unwrap();
    }
    assert!(std::fs::metadata(&wal).unwrap().len() > 0, "the last message is in the -wal");
    (path, transcript(40 * 65536 + 777, 3).len() + last_message.len(), dir)
}

fn bytes_of_the_conversation(db: &Path) -> usize {
    let conn = rusqlite::Connection::open(db).unwrap();
    conn.query_row("SELECT size FROM db_wave_file WHERE zoneid = ?1", [ZONES[2]], |r| r.get::<_, i64>(0)).unwrap() as usize
}

/// On Windows a backup or virus scanner that has one of the files open is enough: the repair is given up, and the store must
/// still have its `-wal`. A folder in the place a file is moved to stops the move for every user.
#[test]
fn a_repair_that_cannot_move_the_original_leaves_it_with_its_last_messages() {
    for held in ["", "-wal"] {
        let (path, bytes, _dir) = stopped_with_a_message_in_the_log();
        repair::request(&path, "test", None, 1).unwrap();
        let in_the_way = super::reclaim::sidecar(&Paths::for_db(&path).pre, held);
        // From the moment the rebuild is ready.
        let asked = std::cell::Cell::new(0);
        let others = || {
            asked.set(asked.get() + 1);
            if asked.get() == 2 {
                std::fs::create_dir(&in_the_way).unwrap();
            }
            None
        };
        let outcome = repair::run_at_start(&path, others, no_restore, 2);
        assert!(matches!(&outcome, Outcome::Failed(why) if why.contains("moving the original aside")), "{held}: {outcome:?}");
        std::fs::remove_dir(&in_the_way).unwrap();
        assert!(!Paths::for_db(&path).pre.exists(), "{held}: nothing of it stays aside");
        assert_eq!(bytes_of_the_conversation(&path), bytes, "{held}: the last message is still in the original");
    }
}

/// A computer that stops while the store is moved aside, or back, after each of the moves.
#[test]
fn a_move_that_was_cut_off_is_put_right_with_the_last_messages() {
    // What is already in the place it is moved to: aside (the file first), and back into use (the file last).
    for (aside, new_there) in [(&[""][..], true), (&["", "-wal"], true), (&["", "-wal", "-shm"], true), (&["", "-shm"], false), (&[""], false)] {
        let (path, bytes, _dir) = stopped_with_a_message_in_the_log();
        std::fs::write(super::reclaim::sidecar(&path, "-shm"), vec![0u8; 32768]).unwrap();
        let paths = Paths::for_db(&path);
        for ext in aside {
            std::fs::rename(super::reclaim::sidecar(&paths.db, ext), super::reclaim::sidecar(&paths.pre, ext)).unwrap();
        }
        if new_there {
            std::fs::write(&paths.new, "a rebuilt store").unwrap();
        }
        assert!(repair::needs_start(&path));
        assert!(FileStore::open_global_transcripts(&path).is_err(), "{aside:?}: no empty store takes its place meanwhile");
        repair::recover(&paths);
        assert!(!paths.pre.exists() && !super::reclaim::sidecar(&paths.pre, "-wal").exists(), "{aside:?}");
        assert_eq!(bytes_of_the_conversation(&path), bytes, "{aside:?}: with its last message");
    }
}

/// The original of a finished swap is moved to where it is kept, and the move is cut off or fails: file and log stay together.
#[test]
fn an_original_is_kept_with_its_log_when_its_move_is_cut_off() {
    for cut_off in [true, false] {
        let (path, bytes, dir) = stopped_with_a_message_in_the_log();
        std::fs::create_dir(dir.path().join("rebuilt")).unwrap();
        let (rebuilt, _) = store(dir.path().join("rebuilt").as_path());
        let paths = Paths::for_db(&path);
        super::reclaim::move_aside(&paths.db, &paths.pre).unwrap();
        std::fs::rename(&rebuilt, &paths.db).unwrap();
        let kept = paths.damaged(0);
        if cut_off {
            std::fs::rename(super::reclaim::sidecar(&paths.pre, "-wal"), super::reclaim::sidecar(&kept, "-wal")).unwrap();
        } else {
            std::fs::create_dir(&kept).unwrap();
            repair::recover(&paths);
            assert!(super::reclaim::sidecar(&paths.pre, "-wal").exists(), "it could not be moved, so its log is back beside it");
            std::fs::remove_dir(&kept).unwrap();
        }
        repair::recover(&paths);
        assert!(!paths.pre.exists());
        assert_eq!(bytes_of_the_conversation(&kept), bytes, "cut_off={cut_off}");
    }
}
