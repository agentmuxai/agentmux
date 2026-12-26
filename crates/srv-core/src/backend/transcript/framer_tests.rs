// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The framer: what it frames and what it leaves, the version stamp, and
//! waiting while a build that can't read frames runs.

use super::*;
use crate::backend::storage::filestore::{FileMeta, FileOpts};

const P: i64 = 65536;
const MS_PER_DAY: i64 = 24 * 60 * 60 * 1000;

fn user_version(fs: &FileStore) -> i64 {
    fs.lock_conn().query_row("PRAGMA user_version", [], |r| r.get(0)).unwrap()
}

/// A transcript of `bytes`, of delta lines and replies, written in one append.
fn transcript(fs: &FileStore, zone: &str, bytes: i64) -> Vec<u8> {
    let mut data = Vec::new();
    let mut n = 0u64;
    while (data.len() as i64) < bytes {
        data.extend_from_slice(
            format!("{{\"type\":\"stream_event\",\"event\":{{\"type\":\"content_block_delta\",\"index\":0,\"delta\":{{\"type\":\"text_delta\",\"text\":\"word {n} \"}}}},\"session_id\":\"s\",\"parent_tool_use_id\":null,\"uuid\":\"{:08x}-0000-4000-8000-{:012x}\"}}\n", n, n).as_bytes(),
        );
        if n % 40 == 39 {
            data.extend_from_slice(format!("{{\"type\":\"assistant\",\"n\":{n}}}\n").as_bytes());
        }
        n += 1;
    }
    fs.make_file(zone, "output", FileMeta::new(), FileOpts::default()).unwrap();
    fs.append_lines(zone, "output", &data).unwrap();
    data
}

fn open() -> (tempfile::TempDir, FileStore) {
    let dir = tempfile::tempdir().unwrap();
    let fs = FileStore::open_global_transcripts(&dir.path().join("filestore.db")).unwrap();
    (dir, fs)
}

fn nobody_blocks() -> Option<String> {
    None
}

#[test]
fn a_pass_frames_what_is_behind_the_tail() {
    let (_dir, fs) = open();
    // 40 parts with a tail of 16: the first 24 parts are behind it, one whole group of 16 (the other 8 wait for a whole group).
    let data = transcript(&fs, "agent:a:current", 40 * P);
    // A transcript no longer than its tail is left alone.
    let short = transcript(&fs, "agent:b:current", 12 * P);
    let mut skip = HashSet::new();
    let report = pass_with(&fs, &nobody_blocks, PASS_FRAMES, &mut skip, agentmux_common::time::now_ms()).unwrap();
    assert_eq!(report.frames, 1);
    assert!(report.done);
    assert_eq!(user_version(&fs), 4, "stamped before looking for frames, with the deltas on");

    let more = transcript(&fs, "agent:c:current", 200 * P);
    let report = pass_with(&fs, &nobody_blocks, PASS_FRAMES, &mut skip, agentmux_common::time::now_ms()).unwrap();
    // 200 parts, 16 of them the tail: 184 parts behind it, 11 whole groups.
    assert_eq!(report.frames, 11);
    assert_eq!(report.codec2, 11, "delta lines without a message id: codec 2, though codec 3 was asked for");
    assert!(report.stored_bytes * 5 < report.raw_bytes, "{} of {}", report.stored_bytes, report.raw_bytes);
    assert!(report.done);
    for (zone, d) in [("agent:a:current", &data), ("agent:b:current", &short), ("agent:c:current", &more)] {
        assert_eq!(&fs.read_file(zone, "output").unwrap().unwrap(), d, "{zone}");
    }
    // A second pass finds nothing new.
    let again = pass_with(&fs, &nobody_blocks, PASS_FRAMES, &mut skip, agentmux_common::time::now_ms()).unwrap();
    assert_eq!(again.frames, 0);
}

/// Current CLI lines carry an `api_message_id`: they are framed with codec 3 (deltas stored as uuid and length) and
/// the store is stamped 4, so a build that reads only codecs 1 and 2 refuses it instead of reading a frame as damage.
#[test]
fn a_pass_writes_codec_three_for_current_cli_lines_and_stamps_four() {
    let (_dir, fs) = open();
    let mut data = Vec::new();
    for n in 0..(210 * P as u64 / 300) {
        data.extend_from_slice(
            format!("{{\"type\":\"stream_event\",\"event\":{{\"type\":\"content_block_delta\",\"index\":0,\"delta\":{{\"type\":\"text_delta\",\"text\":\"word {n} \"}}}},\"session_id\":\"s\",\"parent_tool_use_id\":null,\"uuid\":\"{:08x}-0000-4000-8000-{:012x}\",\"api_message_id\":\"msg_01XXXXXXXXXXXXXXXXXXXXXX\"}}\n", n, n).as_bytes(),
        );
    }
    fs.make_file("agent:a:current", "output", FileMeta::new(), FileOpts::default()).unwrap();
    fs.append_lines("agent:a:current", "output", &data).unwrap();
    let mut skip = HashSet::new();
    let report = pass_with(&fs, &nobody_blocks, PASS_FRAMES, &mut skip, agentmux_common::time::now_ms()).unwrap();
    assert!(report.frames > 0, "something was framed: {report:?}");
    assert_eq!(report.codec2, report.frames, "every frame took the lines that carry a message id: {report:?}");
    assert!(report.stored_bytes * 4 < report.raw_bytes, "the saving the older codec left on the table: {} of {}", report.stored_bytes, report.raw_bytes);
    assert_eq!(user_version(&fs), 4, "stamped 4 before the first frame");
    assert_eq!(fs.read_file("agent:a:current", "output").unwrap().unwrap(), data, "and it reads back byte for byte");
    let stored: i64 = fs.lock_conn().query_row("SELECT COUNT(*) FROM db_file_frame WHERE codec = 3", [], |r| r.get(0)).unwrap();
    assert_eq!(stored, report.frames as i64, "the frames are codec 3");
}

#[test]
fn a_pass_stops_at_its_budget_and_the_next_carries_on() {
    let (_dir, fs) = open();
    let data = transcript(&fs, "agent:a:current", 240 * P);
    let mut skip = HashSet::new();
    let first = pass_with(&fs, &nobody_blocks, 2, &mut skip, agentmux_common::time::now_ms()).unwrap();
    assert_eq!((first.frames, first.done), (2, false));
    let second = pass_with(&fs, &nobody_blocks, 100, &mut skip, agentmux_common::time::now_ms()).unwrap();
    assert_eq!((second.frames, second.done), (12, true), "224 parts behind the tail: 14 frames, 2 in the first pass");
    assert_eq!(fs.read_file("agent:a:current", "output").unwrap().unwrap(), data);
}

/// A receive-time sidecar saying the last line arrived `ago_ms` before `now`.
fn received(fs: &FileStore, zone: &str, now: i64, ago_ms: i64) {
    let sidecar = format!("{{\"off\":0,\"ms\":{}}}\n", now - ago_ms);
    fs.make_file(zone, "output.tsidx", FileMeta::new(), FileOpts::default()).unwrap();
    fs.append_lines(zone, "output.tsidx", sidecar.as_bytes()).unwrap();
}

#[test]
fn a_conversation_with_no_line_for_ten_minutes_is_framed_up_to_its_last_part_and_a_live_one_keeps_its_tail() {
    let (_dir, fs) = open();
    let now = agentmux_common::time::now_ms();
    let live = transcript(&fs, "agent:live:current", 200 * P);
    received(&fs, "agent:live:current", now, 60_000);
    let quiet = transcript(&fs, "agent:quiet:current", 200 * P);
    received(&fs, "agent:quiet:current", now, 3_600_000);
    let mut skip = HashSet::new();
    let report = pass_with(&fs, &nobody_blocks, 1000, &mut skip, now).unwrap();
    // live: 184 parts behind the tail, 11 whole groups. quiet: parts 0 to 198, 12 whole groups and a last group of 7.
    assert_eq!(report.frames, 11 + 13);
    assert_eq!(fs.frame_starts("agent:live:current", "output").unwrap().len(), 11);
    assert_eq!(fs.frame_starts("agent:quiet:current", "output").unwrap().len(), 13);
    assert_eq!(fs.read_file("agent:live:current", "output").unwrap().unwrap(), live);
    assert_eq!(fs.read_file("agent:quiet:current", "output").unwrap().unwrap(), quiet);
    // The quiet one's last part is still a row: appends go there.
    let last = ((fs.stat("agent:quiet:current", "output").unwrap().unwrap().size - 1) / P) as i32;
    assert_eq!(fs.raw_parts_below("agent:quiet:current", "output", 1000).unwrap(), vec![last]);
}

#[test]
fn the_sidecars_and_the_files_written_once_are_framed_like_the_transcript() {
    let (_dir, fs) = open();
    let now = agentmux_common::time::now_ms();
    let zone = "agent:a:current";
    transcript(&fs, zone, 20 * P);
    received(&fs, zone, now, 3_600_000);
    // A sidecar of 100 parts in the quiet conversation, an imported session file and the provider copy in a provider zone.
    let body: Vec<u8> = (0..100 * P as usize).map(|i| b'a' + (i % 7) as u8).collect();
    fs.make_file(zone, "output.consol", FileMeta::new(), FileOpts::default()).unwrap();
    fs.append_data(zone, "output.consol", &body).unwrap();
    let provider = "agent-uid:u1:provider";
    fs.make_file(provider, "import/s1/s1.jsonl", FileMeta::new(), FileOpts::default()).unwrap();
    fs.append_data(provider, "import/s1/s1.jsonl", &body).unwrap();
    fs.make_file(provider, "output.provider", FileMeta::new(), FileOpts::default()).unwrap();
    fs.append_data(provider, "output.provider", &body[..40 * P as usize]).unwrap();
    let mut skip = HashSet::new();
    let report = pass_with(&fs, &nobody_blocks, 1000, &mut skip, now).unwrap();
    assert!(report.done);
    // Every part but the last is a frame, whatever the stream.
    for (z, n) in [(zone, "output.consol"), (provider, "import/s1/s1.jsonl"), (provider, "output.provider")] {
        let raw = fs.raw_parts_below(z, n, 10_000).unwrap();
        assert_eq!(raw.len(), 1, "{z} {n}: only the last part is still a row, got {raw:?}");
    }
    assert_eq!(fs.read_file(zone, "output.consol").unwrap().unwrap(), body);
    assert_eq!(fs.read_file(provider, "import/s1/s1.jsonl").unwrap().unwrap(), body);
    assert_eq!(fs.read_file(provider, "output.provider").unwrap().unwrap(), &body[..40 * P as usize]);
    assert_eq!(report.codec2, fs.frame_starts(zone, "output").unwrap().len(), "the delta codecs are for the transcript only");
    // A pass again finds nothing, and an append after framing still lands and reads back.
    assert_eq!(pass_with(&fs, &nobody_blocks, 1000, &mut skip, now).unwrap().frames, 0);
    fs.append_data(provider, "import/s1/s1.jsonl", b"tail").unwrap();
    let mut want = body.clone();
    want.extend_from_slice(b"tail");
    assert_eq!(fs.read_file(provider, "import/s1/s1.jsonl").unwrap().unwrap(), want);
}

#[test]
fn groups_are_runs_of_part_rows_cut_at_sixteen_and_a_short_one_waits_unless_the_file_is_quiet() {
    let raw: Vec<i32> = (0..16).chain(20..24).chain(30..60).collect();
    assert_eq!(groups_of(&raw, 16, false), vec![(0, 16), (30, 16)], "a live file takes whole groups only");
    assert_eq!(groups_of(&raw, 16, true), vec![(0, 16), (20, 4), (30, 16), (46, 14)]);
    assert!(groups_of(&[], 16, true).is_empty());
}

#[test]
fn a_build_that_cant_read_frames_holds_everything_off() {
    let (_dir, fs) = open();
    transcript(&fs, "agent:a:current", 200 * P);
    let mut skip = HashSet::new();
    let old = || Some("agentmux-srv-0.59.36 (pid 1) can't read compressed history".to_string());
    let report = pass_with(&fs, &old, PASS_FRAMES, &mut skip, agentmux_common::time::now_ms()).unwrap();
    assert_eq!(report.frames, 0);
    assert!(report.waiting.as_deref().is_some_and(|w| w.contains("0.59.36")));
    assert_eq!(user_version(&fs), 2, "not stamped while an older build runs");
}

#[test]
fn a_part_that_cant_be_framed_is_skipped_once() {
    let (_dir, fs) = open();
    let zone = "agent:a:current";
    let data = transcript(&fs, zone, 200 * P);
    fs.lock_conn().execute("UPDATE db_file_data SET data = substr(data, 1, 100) WHERE zoneid = ?1 AND partidx = 3", rusqlite::params![zone]).unwrap();
    let mut skip = HashSet::new();
    let report = pass_with(&fs, &nobody_blocks, PASS_FRAMES, &mut skip, agentmux_common::time::now_ms()).unwrap();
    assert_eq!((report.frames, report.skipped), (10, 1), "the group holding the short part is skipped");
    assert!(skip.contains(&(zone.to_string(), 0)));
    let again = pass_with(&fs, &nobody_blocks, PASS_FRAMES, &mut skip, agentmux_common::time::now_ms()).unwrap();
    assert_eq!((again.frames, again.skipped), (0, 0), "and not tried again");
    // The short part reads as stored; every other part reads as written, framed or not.
    let got = fs.read_file(zone, "output").unwrap().unwrap();
    let (p3, p4) = (3 * P as usize, 4 * P as usize);
    assert_eq!(got.len(), data.len() - (P as usize - 100));
    assert_eq!(&got[..p3 + 100], &data[..p3 + 100]);
    assert_eq!(&got[p3 + 100..], &data[p4..]);
}

#[test]
fn a_readers_file_counts_only_for_its_own_process() {
    let file = serde_json::json!({"pid": 7, "started_s": 1000, "version": "x", "codecs": [1, 2, 3]}).to_string();
    assert!(reads_frames(file.as_bytes(), 1000));
    let codec_one_two = serde_json::json!({"pid": 7, "started_s": 1000, "codecs": [1, 2]}).to_string();
    assert!(!reads_frames(codec_one_two.as_bytes(), 1000), "a build that reads codecs 1 and 2 only would take a codec 3 frame for damage");
    assert!(reads_frames(file.as_bytes(), 1001), "start times are whole seconds");
    assert!(!reads_frames(file.as_bytes(), 2000), "a reused pid is another process");
    let codec1_only = serde_json::json!({"pid": 7, "started_s": 1000, "codecs": [1]}).to_string();
    assert!(!reads_frames(codec1_only.as_bytes(), 1000), "a build that reads codec 1 only can't read every frame");
    assert!(!reads_frames(b"not json", 1000));
}

#[test]
fn two_srvs_framing_at_once_never_conflict() {
    let (dir, fs) = open();
    let data = transcript(&fs, "agent:a:current", 400 * P);
    let path = dir.path().join("filestore.db");
    // Two connections to the same store, as two srvs on one machine have.
    let other = FileStore::open_global_transcripts(&path).unwrap();
    let now = agentmux_common::time::now_ms();
    let reports = std::thread::scope(|s| {
        let a = s.spawn(|| pass_with(&fs, &nobody_blocks, 100, &mut HashSet::new(), now).unwrap_or_else(|e| panic!("framer a: {e:?}")));
        let b = s.spawn(|| pass_with(&other, &nobody_blocks, 100, &mut HashSet::new(), now).unwrap_or_else(|e| panic!("framer b: {e:?}")));
        [a.join().unwrap(), b.join().unwrap()]
    });
    // 400 parts, 16 of them the tail: 384 parts behind it, 24 frames, each written once.
    assert_eq!(reports[0].frames + reports[1].frames, 24, "{reports:?}");
    assert_eq!(fs.frame_starts("agent:a:current", "output").unwrap().len(), 24);
    assert_eq!(fs.read_file("agent:a:current", "output").unwrap().unwrap(), data);
    assert_eq!(other.read_file("agent:a:current", "output").unwrap().unwrap(), data);
}

/// Passes until one finishes, as the loop in `bootstrap/shutdown.rs` runs them
/// (a pass cut short by a busy store is run again a few seconds later).
fn drain(store: &FileStore, now: i64) -> usize {
    let mut skip = HashSet::new();
    let mut frames = 0;
    for _ in 0..2000 {
        let report = pass_with(store, &nobody_blocks, 100, &mut skip, now).unwrap_or_else(|e| panic!("a pass failed: {e:?}"));
        frames += report.frames;
        if report.done {
            return frames;
        }
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    panic!("the framer never finished");
}

/// What two srvs on a loaded machine do: the other srv holds the store's write lock
/// for longer than this one's busy timeout (5 s in production; shortened here so the
/// test doesn't wait). Framing must end its pass quietly and finish on a later one,
/// not fail (the failure AgentA saw in `two_srvs_framing_at_once_never_conflict`).
#[test]
fn a_store_busy_for_longer_than_the_timeout_ends_the_pass_quietly() {
    let (dir, fs) = open();
    let data = transcript(&fs, "agent:a:current", 400 * P);
    let path = dir.path().join("filestore.db");
    let other = FileStore::open_global_transcripts(&path).unwrap();
    fs.lock_conn().busy_timeout(std::time::Duration::from_millis(20)).unwrap();
    let now = agentmux_common::time::now_ms();
    // The other srv holds the write lock for as long as the test says: it signals
    // once it has the lock and keeps it until released, so no timing is assumed.
    let (locked_tx, locked_rx) = std::sync::mpsc::channel::<()>();
    let (release_tx, release_rx) = std::sync::mpsc::channel::<()>();
    let holder = std::thread::spawn({
        let path = path.clone();
        move || {
            let mut conn = rusqlite::Connection::open(&path).unwrap();
            let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate).unwrap();
            locked_tx.send(()).unwrap();
            release_rx.recv().unwrap();
            tx.commit().unwrap();
        }
    });
    locked_rx.recv().unwrap();
    let report = pass_with(&fs, &nobody_blocks, 100, &mut HashSet::new(), now);
    release_tx.send(()).unwrap();
    holder.join().unwrap();
    let report = report.unwrap();
    assert!(report.busy, "{report:?}");
    assert!(!report.done);
    assert_eq!(report.frames, 0);
    // Later passes finish the work, once, whoever runs them.
    assert_eq!(drain(&fs, now) + drain(&other, now), 24);
    assert_eq!(fs.frame_starts("agent:a:current", "output").unwrap().len(), 24);
    assert_eq!(fs.read_file("agent:a:current", "output").unwrap().unwrap(), data);
}

/// Two srvs framing at once, each waiting for the write lock only briefly (the
/// timeout is 5 s in production, and a frame's transaction takes long enough on a
/// loaded machine, in a debug build, for one srv to keep the lock that long).
#[test]
fn two_srvs_with_short_busy_timeouts_frame_each_part_once() {
    let (dir, fs) = open();
    let data = transcript(&fs, "agent:a:current", 400 * P);
    let path = dir.path().join("filestore.db");
    let other = FileStore::open_global_transcripts(&path).unwrap();
    for store in [&fs, &other] {
        store.lock_conn().busy_timeout(std::time::Duration::from_millis(1)).unwrap();
    }
    let now = agentmux_common::time::now_ms();
    let frames = std::thread::scope(|s| {
        let a = s.spawn(|| drain(&fs, now));
        let b = s.spawn(|| drain(&other, now));
        a.join().unwrap() + b.join().unwrap()
    });
    assert_eq!(frames, 24);
    assert_eq!(fs.frame_starts("agent:a:current", "output").unwrap().len(), 24);
    assert_eq!(other.read_file("agent:a:current", "output").unwrap().unwrap(), data);
}

#[test]
fn an_unset_setting_runs_the_framer_and_only_false_turns_it_off() {
    assert!(on_unless_false(None), "on by default (operator, 2026-10-25)");
    assert!(on_unless_false(Some(true)));
    assert!(!on_unless_false(Some(false)), "the opt-out");
}

// ---------------------------------------------------------------------------
// Multi-process stress (ignored; run by hand): several srv-like processes on one
// scratch shared store, appending, framing, reading and truncating the WAL, with
// random SIGKILLs and restarts, and an integrity check while it runs.
//   STRESS_DIR=/tmp/x STRESS_SECS=60 cargo test -p agentmux-srv-core --lib stress_parent -- --ignored --nocapture
// ---------------------------------------------------------------------------

fn stress_env(name: &str, default: u64) -> u64 {
    std::env::var(name).ok().and_then(|v| v.parse().ok()).unwrap_or(default)
}

fn stress_line(n: u64, tag: &str) -> Vec<u8> {
    let mut v = format!("{{\"type\":\"stream_event\",\"event\":{{\"type\":\"content_block_delta\",\"index\":0,\"delta\":{{\"type\":\"text_delta\",\"text\":\"{tag} word {n} \"}}}},\"session_id\":\"s\",\"parent_tool_use_id\":null,\"uuid\":\"{:08x}-0000-4000-8000-{:012x}\"}}\n", n as u32, n).into_bytes();
    if n % 40 == 39 {
        v.extend_from_slice(format!("{{\"type\":\"assistant\",\"n\":{n}}}\n").as_bytes());
    }
    v
}

#[test]
#[ignore]
fn stress_child() {
    let dir = std::path::PathBuf::from(std::env::var("STRESS_DIR").expect("STRESS_DIR"));
    let role = std::env::var("STRESS_ROLE").expect("STRESS_ROLE");
    let deadline = stress_env("STRESS_DEADLINE_MS", 0) as i64;
    let zones = stress_env("STRESS_ZONES", 6);
    let fs = FileStore::open_global_transcripts(&dir.join("filestore.db")).expect("open");
    mark_reader(&dir);
    let mut skip = HashSet::new();
    let mut n: u64 = std::process::id() as u64 * 1_000_000;
    let mut rng = n ^ 0x9E37_79B9_7F4A_7C15;
    let mut next = || {
        rng ^= rng << 13;
        rng ^= rng >> 7;
        rng ^= rng << 17;
        rng
    };
    let fail = |what: &str, e: &dyn std::fmt::Display| {
        println!("STRESS-ERROR role={role} pid={} {what}: {e}", std::process::id());
        std::process::exit(3);
    };
    while agentmux_common::time::now_ms() < deadline {
        match role.as_str() {
            "appender" => {
                let zone = format!("agent:z{}:current", next() % zones);
                let mut data = Vec::new();
                let target = 256 * 1024 + (next() % (768 * 1024)) as usize;
                while data.len() < target {
                    n += 1;
                    data.extend_from_slice(&stress_line(n, &zone));
                }
                if let Err(e) = fs.append_lines(&zone, "output", &data) {
                    fail("append", &e);
                }
                std::thread::sleep(std::time::Duration::from_millis(40 + next() % 120));
            }
            "framer" => {
                match pass_with(&fs, &nobody_blocks, 8, &mut skip, agentmux_common::time::now_ms() + 2 * MS_PER_DAY) {
                    Ok(r) => println!("STRESS-PASS pid={} frames={} busy={} done={}", std::process::id(), r.frames, r.busy, r.done),
                    Err(e) => fail("pass", &e),
                }
                std::thread::sleep(std::time::Duration::from_millis(200));
            }
            "reader" => {
                let zone = format!("agent:z{}:current", next() % zones);
                match fs.read_file(&zone, "output") {
                    Ok(_) => {}
                    Err(e) => fail("read", &e),
                }
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            "truncater" => {
                if let Err(e) = fs.checkpoint_truncate_apart() {
                    fail("truncate", &e);
                }
                std::thread::sleep(std::time::Duration::from_millis(1500));
            }
            other => panic!("unknown role {other}"),
        }
    }
}

#[test]
#[ignore]
fn stress_parent() {
    use std::process::{Child, Command, Stdio};
    let dir = std::path::PathBuf::from(std::env::var("STRESS_DIR").expect("STRESS_DIR"));
    std::fs::create_dir_all(&dir).unwrap();
    let secs = stress_env("STRESS_SECS", 60);
    let zones = stress_env("STRESS_ZONES", 6);
    let seed_mib = stress_env("STRESS_SEED_MIB", 30) as i64;
    let kill = stress_env("STRESS_KILL", 1) == 1;
    // roles: appender,appender,framer,framer,reader,truncater by default
    let roles: Vec<String> = std::env::var("STRESS_ROLES")
        .unwrap_or_else(|_| "appender,appender,framer,framer,reader,truncater".into())
        .split(',')
        .map(str::to_string)
        .collect();
    if std::env::var("STRESS_AUTOVAC").as_deref() == Ok("none") {
        // Like the live store: a file that already holds a page is left in the default (no auto-vacuum) mode.
        let conn = rusqlite::Connection::open(dir.join("filestore.db")).unwrap();
        conn.execute_batch("PRAGMA auto_vacuum=NONE; CREATE TABLE _seed(x); DROP TABLE _seed;").unwrap();
    }
    {
        let fs = FileStore::open_global_transcripts(&dir.join("filestore.db")).unwrap();
        for z in 0..zones {
            transcript(&fs, &format!("agent:z{z}:current"), seed_mib << 20);
        }
    }
    let started = agentmux_common::time::now_ms();
    let deadline = started + (secs as i64) * 1000;
    let exe = std::env::current_exe().unwrap();
    let spawn = |role: &str| -> Child {
        Command::new(&exe)
            .args(["--exact", "backend::transcript::framer::tests::stress_child", "--ignored", "--nocapture", "--test-threads=1"])
            .env("STRESS_DIR", &dir)
            .env("STRESS_ROLE", role)
            .env("STRESS_DEADLINE_MS", deadline.to_string())
            .env("STRESS_ZONES", zones.to_string())
            .stdout(Stdio::inherit())
            .stderr(Stdio::null())
            .spawn()
            .unwrap()
    };
    let mut kids: Vec<(String, Child)> = roles.iter().map(|r| (r.clone(), spawn(r))).collect();
    let mut rng = 0x2545_F491_4F6C_DD1Du64 ^ deadline as u64;
    let (mut kills, mut bad_exits, mut checks) = (0, 0, 0);
    let mut next_check = agentmux_common::time::now_ms();
    let mut next_kill = agentmux_common::time::now_ms() + 3000;
    let mut verdict: Option<String> = None;
    while agentmux_common::time::now_ms() < deadline && verdict.is_none() {
        std::thread::sleep(std::time::Duration::from_millis(250));
        let now = agentmux_common::time::now_ms();
        for (role, kid) in kids.iter_mut() {
            if let Ok(Some(status)) = kid.try_wait() {
                if !status.success() && status.code().is_some() {
                    bad_exits += 1;
                    println!("STRESS-CHILD-EXIT role={role} status={status}");
                }
                if now < deadline {
                    *kid = spawn(role);
                }
            }
        }
        if kill && now >= next_kill {
            rng ^= rng << 13;
            rng ^= rng >> 7;
            rng ^= rng << 17;
            let i = (rng % kids.len() as u64) as usize;
            let role = kids[i].0.clone();
            let _ = kids[i].1.kill();
            let _ = kids[i].1.wait();
            kills += 1;
            println!("STRESS-KILL role={role}");
            kids[i].1 = spawn(&role);
            next_kill = now + 2000 + ((rng >> 8) % 5000) as i64;
        }
        if now >= next_check {
            next_check = now + 5000;
            checks += 1;
            let conn = rusqlite::Connection::open(dir.join("filestore.db")).unwrap();
            conn.execute_batch("PRAGMA busy_timeout=20000;").unwrap();
            let rows: Vec<String> = conn
                .prepare("PRAGMA integrity_check(20)")
                .unwrap()
                .query_map([], |r| r.get::<_, String>(0))
                .unwrap()
                .filter_map(Result::ok)
                .collect();
            if rows != ["ok"] {
                verdict = Some(format!("integrity_check at check #{checks} (t={}s, kills so far {kills}): {:?}", (now - started) / 1000, rows.iter().map(|r| r.lines().nth(1).unwrap_or("").to_string()).collect::<Vec<_>>()));
            }
        }
    }
    for (_, kid) in kids.iter_mut() {
        let _ = kid.wait();
    }
    let conn = rusqlite::Connection::open(dir.join("filestore.db")).unwrap();
    let rows: Vec<String> = conn
        .prepare("PRAGMA integrity_check(20)")
        .unwrap()
        .query_map([], |r| r.get::<_, String>(0))
        .unwrap()
        .filter_map(Result::ok)
        .collect();
    let frames: i64 = conn.query_row("select count(*) from db_file_frame", [], |r| r.get(0)).unwrap();
    println!("STRESS-SUMMARY secs={secs} kills={kills} bad_exits={bad_exits} checks={checks} frames={frames} final_integrity_first_lines={:?} mid_run={verdict:?}", rows.iter().map(|r| r.lines().take(3).collect::<Vec<_>>().join(" | ")).collect::<Vec<_>>());
    assert!(verdict.is_none() && rows == ["ok"], "store damaged: {verdict:?} {rows:?}");
}

/// A pass that finds the store corrupt is an incident, not a log line: it is the only reader that walks every
/// part, so it is the one that finds damage on a machine nobody reads the logs of.
#[test]
fn a_pass_that_finds_the_store_corrupt_marks_the_frames_damaged() {
    use crate::backend::transcript::damage;
    // Its own zone name: the frames' is shared with every other test in the process.
    let zone = "test:framer-pass";
    note_pass_failed_in(zone, &StoreError::NotFound);
    assert!(!damage::is_damaged(zone), "another failure is only logged");
    note_pass_failed_in(zone, &damage::test_support::corrupt_error());
    assert!(damage::is_damaged(zone));
}

/// A hand-run check on a copy of a real store (`AB_STORE=<path to a copy of filestore.db>`): the framer's passes run until
/// they finish, and the bytes still raw, the bytes stored and the time are printed. A sample of files is read before and
/// after and compared by hash. Never run it on a live store.
#[test]
#[ignore]
fn ab_on_a_copy_of_a_real_store() {
    use sha2::{Digest, Sha256};
    let path = std::path::PathBuf::from(std::env::var("AB_STORE").expect("AB_STORE"));
    let fs = FileStore::open_global_transcripts(&path).expect("open the copy");
    let sample: Vec<(String, String)> = {
        let mut files = Vec::new();
        for z in fs.zone_ids_with_prefix("agent").unwrap() {
            for f in fs.list_files(&z).unwrap() {
                if kind_of(&f.name).is_some() {
                    files.push((f.size, z.clone(), f.name.clone()));
                }
            }
        }
        files.sort();
        files.iter().rev().step_by(15).take(40).map(|(_, z, n)| (z.clone(), n.clone())).collect()
    };
    let digest = |fs: &FileStore| -> Vec<[u8; 32]> {
        sample.iter().map(|(z, n)| Sha256::digest(fs.read_file(z, n).unwrap().unwrap_or_default()).into()).collect()
    };
    let before = digest(&fs);
    let started = std::time::Instant::now();
    let (mut skip, mut frames, mut raw, mut stored, mut passes) = (HashSet::new(), 0usize, 0u64, 0u64, 0usize);
    // The real time, as the store is in use: a conversation with a recent line is live and keeps its byte tail, a quiet one
    // keeps only its last part.
    let now = agentmux_common::time::now_ms();
    loop {
        let r = pass_with(&fs, &nobody_blocks, 100, &mut skip, now).unwrap();
        passes += 1;
        frames += r.frames;
        raw += r.raw_bytes;
        stored += r.stored_bytes;
        if r.done || passes > 5000 {
            break;
        }
    }
    println!("AB passes={passes} frames={frames} raw_in={raw} stored_out={stored} secs={}", started.elapsed().as_secs());
    assert_eq!(before, digest(&fs), "a sampled file reads differently after framing");
}

/// A history read, a tail read and an append that cross the line between the frames and the live tail return what was
/// written, and an append after framing lands behind what was there (a pane open and a resume read the same bytes).
#[test]
fn reads_and_appends_across_the_boundary_see_the_same_bytes_after_framing() {
    let (_dir, fs) = open();
    let zone = "agent:a:current";
    let mut data = transcript(&fs, zone, 60 * P);
    let mut skip = HashSet::new();
    let now = agentmux_common::time::now_ms();
    assert_eq!(pass_with(&fs, &nobody_blocks, 100, &mut skip, now).unwrap().frames, 2, "44 parts behind the tail: two groups");
    let boundary = 32 * P;
    for (off, len) in [(0, 100), (boundary - 50, 100), (boundary - 1, 2), (data.len() as i64 - 5000, 5000), (10 * P, 20 * P)] {
        let (at, got) = fs.read_at(zone, "output", off, len).unwrap();
        assert_eq!(at, off);
        assert_eq!(got, data[off as usize..(off + len) as usize], "{off}+{len}");
    }
    // Enough to push a second whole group behind the tail (about five more parts).
    let more = transcript_more(7);
    fs.append_lines(zone, "output", &more).unwrap();
    data.extend_from_slice(&more);
    assert_eq!(fs.read_file(zone, "output").unwrap().unwrap(), data);
    // The next pass takes the group the append pushed behind the tail, and nothing reads differently.
    assert_eq!(pass_with(&fs, &nobody_blocks, 100, &mut skip, now).unwrap().frames, 1, "the second whole group is framed");
    assert_eq!(fs.read_file(zone, "output").unwrap().unwrap(), data);
}

fn transcript_more(n: u64) -> Vec<u8> {
    let mut out = Vec::new();
    for i in 0..(5 * P as u64 / 80) {
        out.extend_from_slice(format!("{{\"type\":\"assistant\",\"n\":{},\"pad\":\"{}\"}}\n", n * 1000 + i, "x".repeat(40)).as_bytes());
    }
    out
}


fn env(pairs: &[(&str, &str)]) -> Vec<std::ffi::OsString> {
    pairs.iter().map(|(k, v)| std::ffi::OsString::from(format!("{k}={v}"))).collect()
}

#[test]
fn a_srv_with_its_own_home_names_its_own_store_and_one_without_names_none() {
    let home = env(&[("PATH", "x"), ("AGENTMUX_HOME_OVERRIDE", "/tmp/lab-home")]);
    assert_eq!(store_dir_named_by(&home), Some(std::path::PathBuf::from("/tmp/lab-home/shared/agents/transcripts")));
    let shared = env(&[("AGENTMUX_SHARED_DIR", "/tmp/lab-shared")]);
    assert_eq!(store_dir_named_by(&shared), Some(std::path::PathBuf::from("/tmp/lab-shared/agents/transcripts")));
    let both = env(&[("AGENTMUX_SHARED_DIR", "/tmp/lab-shared"), ("AGENTMUX_HOME_OVERRIDE", "/tmp/lab-home")]);
    assert_eq!(store_dir_named_by(&both), store_dir_named_by(&home), "the home override wins, as the srv itself resolves it");
    assert_eq!(store_dir_named_by(&env(&[("PATH", "x")])), None, "no override: the machine's own store");
    assert_eq!(store_dir_named_by(&env(&[("AGENTMUX_HOME_OVERRIDE", "")])), None, "an empty override is no override");
    assert_eq!(store_dir_named_by(&[]), None, "an environment that couldn't be read names nothing");
}

#[test]
fn two_names_for_one_folder_are_one_folder() {
    let dir = tempfile::tempdir().unwrap();
    let a = dir.path().join("agents").join("transcripts");
    std::fs::create_dir_all(&a).unwrap();
    assert!(same_folder(&a, &a));
    assert!(same_folder(&a, &dir.path().join("agents").join("..").join("agents").join("transcripts")));
    assert!(!same_folder(&a, &dir.path().join("agents")));
    assert!(!same_folder(&a, &dir.path().join("other").join("agents").join("transcripts")));
}

#[test]
fn the_blocker_is_named_with_its_pid_its_start_and_where_it_runs_from() {
    let when = 1_795_000_000;
    let said = blocker_sentence("agentmux-srv.exe", 41372, when, Some(Path::new("/opt/headless/bin/agentmux-srv")));
    assert!(said.contains("pid 41372"), "{said}");
    assert!(said.contains("running since 2026-"), "{said}");
    assert!(said.contains("/opt/headless/bin/agentmux-srv"), "{said}");
    assert!(said.ends_with("can't read compressed history; compression waits until it exits"), "{said}");
    let bare = blocker_sentence("agentmux-srv", 7, 0, None);
    assert_eq!(bare, "agentmux-srv (pid 7) can't read compressed history; compression waits until it exits", "no start and no path when unknown");
}

#[test]
fn the_process_scan_knows_where_a_process_runs_from() {
    let sys = scan_processes();
    let me = sys.process(sysinfo::Pid::from_u32(std::process::id())).expect("this process is in the scan");
    assert!(me.exe().is_some(), "the scan asks for each process's path, so a blocker's sentence can name it");
}

/// Run by `lingering_process` as a process of its own that only waits.
#[test]
#[ignore]
fn lingering_child() {
    if std::env::var_os("FRAMER_TEST_LINGER").is_some() {
        std::thread::sleep(std::time::Duration::from_secs(30));
    }
}

/// A process that runs for a few seconds with `home` as its home override (or none), for the check that reads another
/// process's environment.
fn lingering_process(home: Option<&Path>) -> std::process::Child {
    let mut cmd = if cfg!(windows) {
        let mut c = std::process::Command::new("ping");
        c.args(["-n", "30", "127.0.0.1"]);
        c
    } else {
        let mut c = std::process::Command::new(std::env::current_exe().expect("this test's program"));
        c.args(["--ignored", "--exact", "backend::transcript::framer::tests::lingering_child"]).env("FRAMER_TEST_LINGER", "1");
        c
    };
    cmd.env_remove("AGENTMUX_HOME_OVERRIDE").env_remove("AGENTMUX_SHARED_DIR").stdout(std::process::Stdio::null());
    if let Some(home) = home {
        cmd.env("AGENTMUX_HOME_OVERRIDE", home);
    }
    cmd.spawn().expect("start a process that lingers")
}

#[test]
fn a_srv_on_a_home_of_its_own_does_not_block_this_store_but_one_on_it_or_on_no_home_does() {
    let ours = tempfile::tempdir().unwrap();
    let store_dir = ours.path().join("shared").join("agents").join("transcripts");
    std::fs::create_dir_all(&store_dir).unwrap();
    let elsewhere = tempfile::tempdir().unwrap();

    let mut lab = lingering_process(Some(elsewhere.path()));
    let mut same = lingering_process(Some(ours.path()));
    let mut plain = lingering_process(None);
    std::thread::sleep(std::time::Duration::from_millis(600));
    let (lab_id, same_id, plain_id) = (lab.id(), same.id(), plain.id());
    let (lab_own, same_own, plain_own) = (
        keeps_its_own_store(lab_id, &store_dir),
        keeps_its_own_store(same_id, &store_dir),
        keeps_its_own_store(plain_id, &store_dir),
    );
    for c in [&mut lab, &mut same, &mut plain] {
        let _ = c.kill();
        let _ = c.wait();
    }
    assert!(lab_own, "a srv on another home never opens this store, so it cannot block it");
    assert!(!same_own, "a srv on this very home does use it");
    assert!(!plain_own, "a srv with no override is taken to use the machine's own store, as before");
    assert!(!keeps_its_own_store(u32::MAX - 1, &store_dir), "a process that is gone is not excused");
}

#[test]
fn an_append_crosses_the_boundary_when_a_whole_group_lies_behind_the_tail() {
    let z = "agent:a:current";
    // 16 parts of tail plus 16 parts of group: the first group is behind the tail at 32 parts.
    assert!(!crosses_the_boundary(z, "output", 0, 31 * P));
    assert!(crosses_the_boundary(z, "output", 31 * P, 32 * P));
    assert!(!crosses_the_boundary(z, "output", 32 * P, 33 * P), "inside the same group");
    assert!(crosses_the_boundary(z, "output", 40 * P, 48 * P), "the next group");
    assert!(crosses_the_boundary(z, "output", 0, 100 * P), "an append that spans several");
    assert!(crosses_the_boundary("agent-uid:u:provider", "import/s/f.jsonl", 0, 40 * P));
    assert!(!crosses_the_boundary("blk-1", "output", 0, 100 * P), "not an agent zone");
    assert!(!crosses_the_boundary(z, "log.jsonl", 0, 100 * P), "not a stream the framer takes");
}

#[tokio::test]
async fn an_append_that_puts_a_group_behind_the_tail_wakes_the_framer() {
    let (_dir, fs) = open();
    let zone = "agent:wake:current";
    fs.make_file(zone, "output", FileMeta::new(), FileOpts::default()).unwrap();
    let line = format!("{{\"type\":\"assistant\",\"pad\":\"{}\"}}\n", "x".repeat(900));
    let data = line.repeat((33 * P as usize) / line.len() + 1);
    fs.append_lines(zone, "output", data.as_bytes()).unwrap();
    tokio::time::timeout(std::time::Duration::from_secs(5), woken()).await.expect("the append woke the framer");
    // And the pass that follows takes the group at once.
    let report = pass_with(&fs, &nobody_blocks, PASS_FRAMES, &mut HashSet::new(), agentmux_common::time::now_ms()).unwrap();
    assert_eq!(report.frames, 1);
}

#[test]
fn a_child_of_this_srv_is_not_a_second_srv() {
    let me = (100, 5_000);
    let other = |pid, parent, name, monitor| super::is_another_srv(pid, Some(parent), 5_001, me, name, monitor);
    assert!(other(200, 1, "agentmux-srv", false));
    assert!(!other(200, 100, "agentmux-srv", false), "srv starting git, caught before git took its place");
    assert!(!other(100, 1, "agentmux-srv", false));
    assert!(!other(200, 1, "agentmux-srv", true));
    assert!(!other(200, 1, "git", false));
}

#[test]
fn our_pid_as_a_parent_does_not_alone_make_a_srv_our_child() {
    let other = |started_s, my_start_s| {
        super::is_another_srv(200, Some(100), started_s, (100, my_start_s), "agentmux-srv", false)
    };
    assert!(other(4_000, 5_000), "its parent had our pid before we did");
    assert!(!other(5_001, 5_000), "started after us: ours");
    assert!(other(5_000, 5_000), "an equal second proves nothing");
    assert!(other(0, 5_000), "its start time unread");
    assert!(other(5_001, 0), "ours unread");
}
