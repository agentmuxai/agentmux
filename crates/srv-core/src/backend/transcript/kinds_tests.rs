// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What a conversation's history is made of: how a line is told, and how a file is counted once and
//! then only as it grows.

use super::*;
use crate::backend::storage::filestore::{FileMeta, FileOpts};

fn open() -> (tempfile::TempDir, FileStore) {
    let dir = tempfile::tempdir().unwrap();
    let fs = FileStore::open_global_transcripts(&dir.path().join("filestore.db")).unwrap();
    (dir, fs)
}

fn user(text: &str) -> String {
    format!("{{\"type\":\"user\",\"message\":{{\"role\":\"user\",\"content\":\"{text}\"}}}}\n")
}

fn jekt() -> String {
    "{\"type\":\"user\",\"message\":{\"role\":\"user\",\"content\":\"hello\"},\"amx\":{\"v\":1,\"origin\":{\"kind\":\"agent\",\"from\":\"a\"}}}\n".to_string()
}

fn assistant(block: &str) -> String {
    format!("{{\"type\":\"assistant\",\"message\":{{\"role\":\"assistant\",\"content\":[{block}]}}}}\n")
}

fn tool_result() -> String {
    "{\"type\":\"user\",\"message\":{\"role\":\"user\",\"content\":[{\"type\":\"tool_result\",\"tool_use_id\":\"t\",\"content\":\"ok\"}]}}\n".to_string()
}

fn put(fs: &FileStore, zone: &str, name: &str, data: &str) {
    if fs.stat(zone, name).unwrap().is_none() {
        fs.make_file(zone, name, FileMeta::new(), FileOpts::default()).unwrap();
    }
    fs.append_lines(zone, name, data.as_bytes()).unwrap();
}

#[test]
fn a_line_is_told_by_what_it_holds() {
    let kind = |l: String| classify(l.trim_end().as_bytes());
    assert_eq!(kind(user("hi")), Kind::Messages);
    assert_eq!(kind("{\"type\":\"user\",\"message\":{\"content\":[{\"type\":\"text\",\"text\":\"hi\"}]},\"amx\":{\"origin\":{\"kind\":\"user\"}}}".into()), Kind::Messages);
    assert_eq!(kind("{\"type\":\"user\",\"message\":{\"content\":\"x\"},\"amx\":{\"origin\":{\"kind\":\"broadcast\"}}}".into()), Kind::Messages, "the person's broadcast is theirs");
    assert_eq!(kind(jekt()), Kind::Jekts);
    assert_eq!(kind(user("[JEKT:FROM=a TO=b] hi")), Kind::Jekts, "a record from before origins were kept shows its marker");
    assert_eq!(kind(tool_result()), Kind::ToolResults);
    assert_eq!(kind(assistant("{\"type\":\"text\",\"text\":\"ok\"}")), Kind::Messages);
    assert_eq!(kind(assistant("{\"type\":\"thinking\",\"thinking\":\"hm\"}")), Kind::Thinking);
    assert_eq!(kind(assistant("{\"type\":\"tool_use\",\"id\":\"t\",\"name\":\"Bash\",\"input\":{}}")), Kind::ToolCalls);
    assert_eq!(kind("{\"type\":\"system\",\"subtype\":\"init\"}".into()), Kind::Other);
    assert_eq!(kind("{\"type\":\"result\",\"message\":\"done\"}".into()), Kind::Other, "a message that is not an object does not break a line");
    assert_eq!(kind("not json".into()), Kind::Other);
    assert_eq!(kind(String::new()), Kind::Other);
}

fn conversation() -> String {
    [user("hi"), assistant("{\"type\":\"thinking\",\"thinking\":\"hm\"}"), assistant("{\"type\":\"tool_use\",\"id\":\"t\",\"name\":\"Bash\",\"input\":{}}"), tool_result(), jekt(), "{\"type\":\"system\"}\n".to_string()].concat()
}

#[test]
fn every_counted_file_is_counted_once_and_the_kinds_add_up_to_its_bytes() {
    let (_dir, fs) = open();
    let text = conversation();
    put(&fs, "agent:a:current", "output", &text);
    put(&fs, "agent:a:current", "output.idx", "not conversation\n");
    put(&fs, "agent-uid:u:provider", "import/s1/s1.jsonl", &text);
    put(&fs, "agent-uid:u:provider", "import/s1/notes.txt", "not counted\n");

    let report = step(&fs, STEP_BYTES);
    assert!(report.done);
    let got = totals(&fs);
    assert_eq!(got.sum() as usize, text.len() * 2, "the transcript and the imported session, nothing else");
    assert_eq!((got.messages, got.jekts, got.thinking, got.tool_calls, got.tool_results), (user("hi").len() as u64 * 2, jekt().len() as u64 * 2, assistant("{\"type\":\"thinking\",\"thinking\":\"hm\"}").len() as u64 * 2, assistant("{\"type\":\"tool_use\",\"id\":\"t\",\"name\":\"Bash\",\"input\":{}}").len() as u64 * 2, tool_result().len() as u64 * 2));

    // Counted: a second step reads nothing.
    assert_eq!(step(&fs, STEP_BYTES).read, 0);
}

#[test]
fn only_what_was_appended_is_read_the_next_time() {
    let (_dir, fs) = open();
    put(&fs, "agent:a:current", "output", &conversation());
    step(&fs, STEP_BYTES);
    let more = user("one more");
    put(&fs, "agent:a:current", "output", &more);
    let report = step(&fs, STEP_BYTES);
    assert_eq!(report.read, more.len() as i64, "the new line alone");
    assert_eq!(totals(&fs).messages, (user("hi").len() + more.len()) as u64);
}

#[test]
fn an_unfinished_last_line_waits_for_its_newline() {
    let (_dir, fs) = open();
    fs.make_file("agent:a:current", "output", FileMeta::new(), FileOpts::default()).unwrap();
    fs.append_data("agent:a:current", "output", user("hi").as_bytes()).unwrap();
    fs.append_data("agent:a:current", "output", b"{\"type\":\"assis").unwrap();
    step(&fs, STEP_BYTES);
    assert_eq!(totals(&fs).sum() as usize, user("hi").len());
    fs.append_data("agent:a:current", "output", b"tant\"}\n").unwrap();
    step(&fs, STEP_BYTES);
    assert_eq!(totals(&fs).sum() as usize, user("hi").len() + "{\"type\":\"assistant\"}\n".len());
}

#[test]
fn a_file_that_was_rewritten_is_counted_again_from_its_start() {
    let (_dir, fs) = open();
    put(&fs, "agent:a:current", "output", &conversation());
    step(&fs, STEP_BYTES);
    // The compact form replaces the content: same zone, same name, other bytes (and longer than the old offset).
    let new = [user("hello again"), user("and again"), user("and once more"), tool_result(), tool_result(), tool_result()].concat();
    fs.replace_file("agent:a:current", "output", new.as_bytes(), &[]).unwrap();
    step(&fs, STEP_BYTES);
    let got = totals(&fs);
    assert_eq!(got.sum() as usize, new.len());
    assert_eq!(got.jekts, 0);
    assert_eq!(got.thinking, 0);

    // A shorter one too.
    fs.replace_file("agent:a:current", "output", user("x").as_bytes(), &[]).unwrap();
    step(&fs, STEP_BYTES);
    assert_eq!(totals(&fs).sum() as usize, user("x").len());
}

#[test]
fn a_budget_stops_a_step_and_the_next_one_goes_on() {
    let (_dir, fs) = open();
    let text = conversation().repeat(6000);
    put(&fs, "agent:a:current", "output", &text);
    let first = step(&fs, WINDOW);
    assert!(!first.done, "more than a window is left");
    let mut steps = 1;
    while !step(&fs, WINDOW).done && steps < 100 {
        steps += 1;
    }
    assert_eq!(totals(&fs).sum() as usize, text.len());
}

#[test]
fn counted_files_that_are_gone_leave_the_counts() {
    let (_dir, fs) = open();
    put(&fs, "agent:a:current", "output", &conversation());
    put(&fs, "agent:a:current", "output.provider", &conversation());
    step(&fs, STEP_BYTES);
    let before = totals(&fs).sum();
    fs.delete_file("agent:a:current", "output.provider").unwrap();
    put(&fs, "agent:a:current", "output", &user("x"));
    step(&fs, STEP_BYTES);
    assert!(totals(&fs).sum() < before);
    assert_eq!(totals(&fs).sum() as usize, conversation().len() + user("x").len());
}

#[test]
fn a_zone_with_nothing_counted_left_loses_its_counts() {
    let (_dir, fs) = open();
    put(&fs, "agent:a:current", "output", &conversation());
    put(&fs, "agent:b:current", "output", &conversation());
    step(&fs, STEP_BYTES);
    assert_eq!(totals(&fs).sum() as usize, conversation().len() * 2);
    // The conversation is archived: `output` leaves the zone, the sidecar was not told.
    fs.delete_files("agent:a:current", &["output"]).unwrap();
    step(&fs, STEP_BYTES);
    assert_eq!(totals(&fs).sum() as usize, conversation().len(), "the archived copy is not counted twice");
    assert!(fs.stat("agent:a:current", SIDECAR).unwrap().is_none());
}

/// Hand-run on a COPY of a real store (never the live one): `KINDS_STORE=<copy of filestore.db>
/// cargo test -p agentmux-srv-core --lib counting_a_copy -- --ignored --nocapture`.
#[test]
#[ignore]
fn counting_a_copy_of_a_real_store() {
    let path = std::env::var("KINDS_STORE").expect("KINDS_STORE=<a copy of filestore.db>");
    let fs = FileStore::open_global_transcripts(std::path::Path::new(&path)).unwrap();
    let started = std::time::Instant::now();
    let (mut steps, mut read) = (0, 0i64);
    loop {
        let report = step(&fs, STEP_BYTES);
        steps += 1;
        read += report.read;
        if report.done || steps > 5000 {
            break;
        }
    }
    let got = totals(&fs);
    let logical = fs.logical_bytes().unwrap() as f64;
    println!("steps {steps}, read {:.1} MB, {:.1}s", read as f64 / 1e6, started.elapsed().as_secs_f64());
    for (k, name) in KINDS {
        println!("{name:14} {:8.1} MB  {:5.1}% of the store's logical bytes", got.get(k) as f64 / 1e6, got.get(k) as f64 / logical * 100.0);
    }
    println!("counted {:.1} MB of {:.1} MB", got.sum() as f64 / 1e6, logical / 1e6);
    let again = step(&fs, STEP_BYTES);
    println!("a second step reads {} bytes", again.read);
}
