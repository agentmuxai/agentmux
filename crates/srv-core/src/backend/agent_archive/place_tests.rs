// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use serde_json::{json, Value};

use super::place::*;
use crate::backend::agent_session::OUTPUT_FILE;
use crate::backend::storage::filestore::FileStore;
use crate::backend::storage::store::Store;

#[test]
fn a_session_part_names_its_zone_and_nothing_else_does() {
    assert_eq!(session_zone("a1", "history/current.jsonl").as_deref(), Some("agent:a1:current"));
    assert_eq!(session_zone("a1", "history/archive-1700000000000.jsonl").as_deref(), Some("agent:a1:archive:1700000000000"));
    for no in ["history/transcript.md", "history/archive-x.jsonl", "history/archive-1.jsonl.bak", "memory/a.md", "../history/current.jsonl", "agent.json"] {
        assert_eq!(session_zone("a1", no), None, "{no}");
    }
    assert_eq!(session_zone("a:b", "history/current.jsonl"), None, "an id that is not an id names no zone");
}

#[test]
fn the_mark_of_another_computer_is_taken_off_every_line_and_nothing_else_changes() {
    let signed = json!({ "type": "user", "message": { "content": "do it" }, "amx": { "origin": "human", "sig": "abc" } }).to_string();
    let plain = json!({ "type": "assistant", "message": { "content": [{ "type": "text", "text": "an \"amx\" word" }] } }).to_string();
    let not_json = "not json \"amx\" here";
    let input = format!("{signed}\n{plain}\n{not_json}\n{signed}");
    let out = String::from_utf8(strip_foreign_marks(input.as_bytes())).unwrap();
    let lines: Vec<&str> = out.split('\n').collect();
    assert_eq!(lines.len(), 4);
    for i in [0, 3] {
        let v: Value = serde_json::from_str(lines[i]).unwrap();
        assert!(v.get("amx").is_none() && v["message"]["content"] == "do it", "{}", lines[i]);
    }
    assert_eq!(lines[1], plain, "a line with no mark is byte for byte what it was, even if it names the word");
    assert_eq!(lines[2], not_json);
    assert!(!out.ends_with('\n'), "the last line's end is kept as it was");
}

#[test]
fn a_session_is_placed_once_and_never_into_a_conversation() {
    let fs = FileStore::open_in_memory().unwrap();
    let zone = "agent:a1:current";
    place_session(&fs, zone, b"{\"type\":\"user\"}\n").unwrap();
    assert_eq!(fs.stat(zone, OUTPUT_FILE).unwrap().unwrap().size, 16);
    let err = place_session(&fs, zone, b"{\"type\":\"user\"}\n").unwrap_err();
    assert!(err.contains("already holds a conversation"), "{err}");
    assert_eq!(fs.stat(zone, OUTPUT_FILE).unwrap().unwrap().size, 16, "the first is untouched");
    remove_session(&fs, zone);
    assert!(fs.stat(zone, OUTPUT_FILE).unwrap().is_none_or(|f| f.size == 0));
    place_session(&fs, zone, b"{\"type\":\"user\"}\n").expect("after a take-back the zone is free again");
}

#[test]
fn the_running_summary_is_placed_beside_the_conversation_and_taken_back_with_it() {
    use crate::backend::continuity_state::{latest_state, STATE_FILE};
    let fs = FileStore::open_in_memory().unwrap();
    let zone = "agent:a1:current";
    place_session(&fs, zone, b"{\"type\":\"user\"}\n").unwrap();
    // It covered far more than the placed conversation holds.
    let text = "## Current goal\nship it\n## Last user request\n\"ship it\" ANSWERED";
    let raw = json!({ "version": 4, "created_at_ms": 9, "based_on": 5_000_000, "sha256": "x", "text": text }).to_string();
    assert!(place_summary(&fs, zone, raw.as_bytes()).unwrap());
    let kept = latest_state(&fs, zone).expect("the agent goes on from its summary");
    assert_eq!((kept.version, kept.text.as_str()), (4, text));

    remove_session(&fs, zone);
    assert!(fs.stat(zone, STATE_FILE).unwrap().is_none());
    assert!(!place_summary(&fs, zone, b"not a summary").unwrap());
}

#[test]
fn memory_files_go_into_the_record_and_a_bad_one_is_skipped_and_said() {
    use crate::backend::memory::record::heads;
    let fs = FileStore::open_in_memory().unwrap();
    let big = vec![b'a'; MAX_MEMORY_FILE_BYTES + 1];
    let files = vec![
        ("notes.md".to_string(), b"remember".to_vec()),
        ("../evil.md".to_string(), b"x".to_vec()),
        ("no_extension".to_string(), b"x".to_vec()),
        ("binary.md".to_string(), vec![0xff, 0xfe, 0x00]),
        ("big.md".to_string(), big),
    ];
    let done = place_memory(&fs, "a1", &files);
    assert_eq!(done.placed, ["notes.md"]);
    assert_eq!(done.skipped.len(), 4, "{:?}", done.skipped);
    assert!(done.skipped.iter().any(|s| s.starts_with("binary.md") && s.contains("not text")));
    // The record's head is what the launch reconciliation restores the agent's folder from.
    let h = heads(&fs, "a1").unwrap();
    let head = h.files.get("notes.md").expect("the file is in the record");
    assert_eq!(head.sha256.as_deref(), Some(crate::backend::memory::record::sha256_hex(b"remember").as_str()));
    assert!(!h.files.contains_key("big.md"));
    // A second import of the same name does not replace it.
    let again = place_memory(&fs, "a1", &[("notes.md".to_string(), b"other".to_vec())]);
    assert!(again.placed.is_empty() && again.skipped.len() == 1, "{:?}", again.skipped);
    // Taking it back records a deletion on top, so the file is no longer live.
    remove_memory(&fs, "a1", &done.placed);
    let h = heads(&fs, "a1").unwrap();
    assert!(h.live().all(|(n, _)| n != "notes.md"));
}

/// A failed import takes its memory back (a tombstone head); a retry of the same
/// move must place the file live again rather than skip it as stale (#48905).
#[test]
fn a_retry_after_a_take_back_places_the_memory_again() {
    use crate::backend::memory::record::heads;
    let fs = FileStore::open_in_memory().unwrap();
    let done = place_memory(&fs, "a1", &[("notes.md".to_string(), b"first".to_vec())]);
    assert_eq!(done.placed, ["notes.md"]);
    remove_memory(&fs, "a1", &done.placed);

    let retry = place_memory(&fs, "a1", &[("notes.md".to_string(), b"second".to_vec())]);
    assert_eq!(retry.placed, ["notes.md"], "{:?}", retry.skipped);
    let h = heads(&fs, "a1").unwrap();
    let head = h.files.get("notes.md").expect("live again");
    assert_eq!(head.sha256.as_deref(), Some(crate::backend::memory::record::sha256_hex(b"second").as_str()));
}

#[test]
fn the_parts_of_a_long_conversation_name_their_zone_and_are_placed_in_order_into_one() {
    assert_eq!(session_zone("a1", "history/current.part-0001.jsonl").as_deref(), Some("agent:a1:current"));
    assert_eq!(session_zone("a1", "history/archive-1700000000000.part-0012.jsonl").as_deref(), Some("agent:a1:archive:1700000000000"));
    for no in ["history/current.part-1.jsonl", "history/current.part-00a1.jsonl", "history/archive-x.part-0001.jsonl", "history/other.part-0001.jsonl"] {
        assert_eq!(session_zone("a1", no), None, "{no}");
    }
    assert_eq!(whole_name("history/current.part-0003.jsonl").as_deref(), Some("history/current.jsonl"));
    assert_eq!(whole_name("history/current.jsonl").as_deref(), Some("history/current.jsonl"));

    let fs = FileStore::open_in_memory().unwrap();
    let zone = "agent:a1:current";
    place_session(&fs, zone, b"{\"n\":1}\n{\"n\":2}\n").unwrap();
    append_session(&fs, zone, b"{\"n\":3}\n").unwrap();
    append_session(&fs, zone, b"{\"n\":4}\n{\"n\":5}\n").unwrap();
    let all = fs.read_file(zone, OUTPUT_FILE).unwrap().unwrap();
    assert_eq!(String::from_utf8(all).unwrap(), "{\"n\":1}\n{\"n\":2}\n{\"n\":3}\n{\"n\":4}\n{\"n\":5}\n");
}
