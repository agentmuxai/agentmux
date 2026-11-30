// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::backend::agent_session::agent_current_zone;
use crate::backend::storage::filestore::{FileMeta, FileOpts};

fn write(path: &Path, bytes: usize) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, vec![b'x'; bytes]).unwrap();
}

fn roots(base: &Path) -> Roots {
    Roots { transcripts_db: base.join("shared").join("agents").join("transcripts").join("filestore.db") }
}

#[test]
fn the_total_is_the_stores_data_in_use_and_nothing_around_it_is_in_it() {
    let dir = tempfile::tempdir().unwrap();
    let r = roots(dir.path());
    // Files of other kinds beside the store (session files, old copies, the audit trail) are not read at all.
    write(&dir.path().join("shared/identities/id-a/claude/projects/p1/s1.jsonl"), 9000);
    write(&dir.path().join("shared/audit/jekt-audit.jsonl"), 70);
    write(&r.transcripts_db, 4000);
    write(Path::new(&format!("{}-wal", r.transcripts_db.display())), 300);

    let u = compute(&r, None, |_| None, 42);
    assert_eq!(u.total_bytes, 4300, "the store and its WAL, without a store open");
    assert_eq!(u.computed_at_ms, 42);
    assert!(u.kinds.is_empty());
}

#[test]
fn a_missing_store_counts_as_empty() {
    let dir = tempfile::tempdir().unwrap();
    let u = compute(&roots(dir.path()), None, |_| None, 1);
    assert_eq!(u.total_bytes, 0);
    assert!(u.agents.is_empty());
    assert!(u.kinds.is_empty());
}

#[test]
fn the_total_counts_pages_in_use_not_the_file_around_them() {
    let dir = tempfile::tempdir().unwrap();
    let r = roots(dir.path());
    std::fs::create_dir_all(r.transcripts_db.parent().unwrap()).unwrap();
    // A store from before new ones were made incremental, so its free pages stay in the file.
    rusqlite::Connection::open(&r.transcripts_db).unwrap().execute_batch("CREATE TABLE seed(x); DROP TABLE seed;").unwrap();
    let fs = FileStore::open_global_transcripts(&r.transcripts_db).unwrap();
    let mut x = 7u64;
    for zone in ["agent:keep:current", "agent:gone:current"] {
        fs.make_file(zone, "output", FileMeta::new(), FileOpts::default()).unwrap();
        let mut data = Vec::new();
        while data.len() < 2_000_000 {
            x = x.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            data.extend_from_slice(format!("{{\"n\":{x}}}
").as_bytes());
        }
        fs.append_lines(zone, "output", &data).unwrap();
    }
    fs.delete_zone("agent:gone:current").unwrap();
    fs.checkpoint_truncate_apart().unwrap();
    let file_len = std::fs::metadata(&r.transcripts_db).unwrap().len();

    let u = compute(&r, Some(&fs), |_| None, 1);
    let (page_size, _, free_pages, _) = fs.page_stats().unwrap();
    assert!(free_pages as u64 * page_size as u64 > 500_000, "the delete left free pages");
    assert_eq!(u.total_bytes + free_pages as u64 * page_size as u64, file_len, "data in use plus free pages is the file");
    assert!(u.total_bytes < file_len);
}

#[test]
fn the_largest_agents_are_named_and_sorted() {
    let fs = FileStore::open_in_memory().unwrap();
    for (id, n) in [("def-small", 10usize), ("def-big", 5000), ("def-mid", 300), ("def-empty", 0)] {
        let zone = agent_current_zone(id);
        fs.make_file(&zone, "output", FileMeta::new(), FileOpts::default()).unwrap();
        if n > 0 {
            fs.append_lines(&zone, "output", format!("{}\n", "x".repeat(n - 1)).as_bytes()).unwrap();
        }
    }
    // Zones of other kinds are not agents' pane history.
    fs.make_file("agent:def-big:archive:1", "output", FileMeta::new(), FileOpts::default()).unwrap();
    fs.append_lines("agent:def-big:archive:1", "output", b"zzzz\n").unwrap();

    let dir = tempfile::tempdir().unwrap();
    let names = |id: &str| (id == "def-big").then(|| "Lark".to_string());
    let u = compute(&roots(dir.path()), Some(&fs), names, 1);

    let got: Vec<(&str, u64)> = u.agents.iter().map(|a| (a.name.as_str(), a.bytes)).collect();
    assert_eq!(got, vec![("Lark", 5000), ("def-mid", 300), ("def-small", 10)], "no empty zone, no archive zone");
}

#[test]
fn the_largest_agents_leave_out_a_zone_found_corrupt() {
    use crate::backend::transcript::damage::{self, test_support};
    let fs = FileStore::open_in_memory().unwrap();
    for (id, bytes) in [("usage-damage-a", 900usize), ("usage-damage-b", 100)] {
        let zone = agent_current_zone(id);
        fs.make_file(&zone, crate::backend::agent_session::OUTPUT_FILE, FileMeta::default(), FileOpts::default()).unwrap();
        fs.append_data(&zone, crate::backend::agent_session::OUTPUT_FILE, &vec![b'x'; bytes]).unwrap();
    }
    assert_eq!(largest_agents(Some(&fs), |_| None).len(), 2);
    damage::note_corrupt(&agent_current_zone("usage-damage-a"), "append", &test_support::corrupt_error());
    let rows = largest_agents(Some(&fs), |_| None);
    assert_eq!(rows.iter().map(|r| r.definition_id.as_str()).collect::<Vec<_>>(), ["usage-damage-b"]);
}

#[test]
fn the_total_is_broken_into_kinds_that_add_up_to_it() {
    use crate::backend::transcript::kinds;
    let dir = tempfile::tempdir().unwrap();
    let r = roots(dir.path());
    std::fs::create_dir_all(r.transcripts_db.parent().unwrap()).unwrap();
    let fs = FileStore::open_global_transcripts(&r.transcripts_db).unwrap();
    let user = "{\"type\":\"user\",\"message\":{\"role\":\"user\",\"content\":\"hello there\"}}\n";
    let result = "{\"type\":\"user\",\"message\":{\"content\":[{\"type\":\"tool_result\",\"content\":\"ok\"}]}}\n";
    let text = format!("{}{}", user.repeat(100), result.repeat(300));
    fs.make_file("agent:a:current", "output", FileMeta::new(), FileOpts::default()).unwrap();
    fs.append_lines("agent:a:current", "output", text.as_bytes()).unwrap();
    // An index beside it is not conversation: it is in `other`.
    fs.make_file("agent:a:current", "output.idx", FileMeta::new(), FileOpts::default()).unwrap();
    fs.append_data("agent:a:current", "output.idx", &vec![b'x'; 5000]).unwrap();

    // Before anything is counted, everything is `other` and the total is still whole.
    let u = compute(&r, Some(&fs), |_| None, 1);
    assert_eq!(u.kinds.iter().map(|k| k.bytes).sum::<u64>(), u.total_bytes);
    assert_eq!(u.kinds.iter().find(|k| k.key == "other").unwrap().bytes, u.total_bytes);

    kinds::step(&fs, kinds::STEP_BYTES);
    let u = compute(&r, Some(&fs), |_| None, 2);
    let keys: Vec<&str> = u.kinds.iter().map(|k| k.key.as_str()).collect();
    assert_eq!(keys, ["messages", "jekts", "thinking", "tool_calls", "tool_results", "other"]);
    assert_eq!(u.kinds.iter().map(|k| k.bytes).sum::<u64>(), u.total_bytes, "the parts are the whole");
    let by = |k: &str| u.kinds.iter().find(|x| x.key == k).unwrap().bytes;
    assert!(by("tool_results") > by("messages") * 2, "300 results against 100 messages");
    assert!(by("messages") > 0 && by("other") > 0);
    assert_eq!((by("jekts"), by("thinking"), by("tool_calls")), (0, 0, 0));
    assert!(u.problem.as_ref().is_none_or(|p| p.key == "compression_waiting"), "a running build may be named, nothing else is wrong: {:?}", u.problem);
}

#[test]
fn without_the_store_there_are_no_kinds() {
    let dir = tempfile::tempdir().unwrap();
    let u = compute(&roots(dir.path()), None, |_| None, 1);
    assert!(u.kinds.is_empty());
}

#[test]
fn the_total_is_broken_into_kinds_that_add_up_to_it() {
    use crate::backend::transcript::kinds;
    let dir = tempfile::tempdir().unwrap();
    let r = roots(dir.path());
    std::fs::create_dir_all(r.transcripts_db.parent().unwrap()).unwrap();
    let fs = FileStore::open_global_transcripts(&r.transcripts_db).unwrap();
    let user = "{\"type\":\"user\",\"message\":{\"role\":\"user\",\"content\":\"hello there\"}}\n";
    let result = "{\"type\":\"user\",\"message\":{\"content\":[{\"type\":\"tool_result\",\"content\":\"ok\"}]}}\n";
    let text = format!("{}{}", user.repeat(100), result.repeat(300));
    fs.make_file("agent:a:current", "output", FileMeta::new(), FileOpts::default()).unwrap();
    fs.append_lines("agent:a:current", "output", text.as_bytes()).unwrap();
    // An index beside it is not conversation: it is in `other`.
    fs.make_file("agent:a:current", "output.idx", FileMeta::new(), FileOpts::default()).unwrap();
    fs.append_data("agent:a:current", "output.idx", &vec![b'x'; 5000]).unwrap();

    // Before anything is counted, everything is `other` and the total is still whole.
    let u = compute(&r, Some(&fs), |_| None, 1);
    assert_eq!(u.kinds.iter().map(|k| k.bytes).sum::<u64>(), u.total_bytes);
    assert_eq!(u.kinds.iter().find(|k| k.key == "other").unwrap().bytes, u.total_bytes);

    kinds::step(&fs, kinds::STEP_BYTES);
    let u = compute(&r, Some(&fs), |_| None, 2);
    let keys: Vec<&str> = u.kinds.iter().map(|k| k.key.as_str()).collect();
    assert_eq!(keys, ["messages", "jekts", "thinking", "tool_calls", "tool_results", "other"]);
    assert_eq!(u.kinds.iter().map(|k| k.bytes).sum::<u64>(), u.total_bytes, "the parts are the whole");
    let by = |k: &str| u.kinds.iter().find(|x| x.key == k).unwrap().bytes;
    assert!(by("tool_results") > by("messages") * 2, "300 results against 100 messages");
    assert!(by("messages") > 0 && by("other") > 0);
    assert_eq!((by("jekts"), by("thinking"), by("tool_calls")), (0, 0, 0));
    assert!(u.problem.as_ref().is_none_or(|p| p.key == "compression_waiting"), "a running build may be named, nothing else is wrong: {:?}", u.problem);
}

#[test]
fn without_the_store_there_are_no_kinds() {
    let dir = tempfile::tempdir().unwrap();
    let u = compute(&roots(dir.path()), None, |_| None, 1);
    assert!(u.kinds.is_empty());
}
