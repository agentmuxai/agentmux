// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use std::sync::{Arc, Mutex};

use serde_json::{json, Value};

use super::*;
use crate::backend::mps;
use crate::backend::storage::filestore::FileStore;
use crate::backend::transcript::append::{append_note, append_transcript};

const ZONE: &str = "agent:def-live:current";

struct Env {
    block: String,
    fs: Arc<FileStore>,
    gfs: Arc<FileStore>,
}

fn env(block: &str) -> Env {
    Env { block: block.to_string(), fs: Arc::new(FileStore::open_in_memory().unwrap()), gfs: Arc::new(FileStore::open_in_memory().unwrap()) }
}

impl Env {
    /// Append `lines` as one call, as the stdout reader does for each line the CLI writes.
    fn write(&self, broker: Option<&mps::Broker>, lines: &[String]) {
        let data = lines.iter().map(|l| format!("{l}\n")).collect::<String>();
        append_transcript(broker, &self.block, data.as_bytes(), Some(&self.fs), Some((&self.gfs, ZONE)), Some(ZONE), None);
    }

    fn text(&self, fs: &FileStore, zone: &str, name: &str) -> Option<String> {
        fs.read_file(zone, name).unwrap().map(|b| String::from_utf8(b).unwrap())
    }

    fn output(&self) -> String {
        self.text(&self.gfs, ZONE, "output").unwrap_or_default()
    }

    fn live(&self) -> String {
        self.text(&self.gfs, ZONE, LIVE_FILE).unwrap_or_default()
    }
}

fn line(v: Value) -> String {
    v.to_string()
}

fn ev(event: Value) -> String {
    line(json!({ "type": "stream_event", "session_id": "s", "parent_tool_use_id": null, "event": event }))
}

fn start(id: &str) -> String {
    ev(json!({ "type": "message_start", "message": { "id": id, "role": "assistant", "content": [] } }))
}

fn block(ix: u64, b: Value) -> String {
    ev(json!({ "type": "content_block_start", "index": ix, "content_block": b }))
}

fn text_delta(ix: u64, t: &str) -> String {
    ev(json!({ "type": "content_block_delta", "index": ix, "delta": { "type": "text_delta", "text": t } }))
}

fn stop_msg() -> String {
    ev(json!({ "type": "message_stop" }))
}

fn assistant(id: &str, text: &str) -> String {
    line(json!({ "type": "assistant", "session_id": "s", "message": { "id": id, "role": "assistant", "content": [{ "type": "text", "text": text }] } }))
}

fn user(t: &str) -> String {
    line(json!({ "type": "user", "session_id": "s", "message": { "role": "user", "content": t } }))
}

fn result() -> String {
    line(json!({ "type": "result", "session_id": "s", "subtype": "success" }))
}

fn init() -> String {
    line(json!({ "type": "system", "subtype": "init", "session_id": "s" }))
}

fn kinds(output: &str) -> Vec<String> {
    output.lines().map(|l| serde_json::from_str::<Value>(l).map(|v| v["type"].as_str().unwrap_or("").to_string()).unwrap_or_default()).collect()
}

/// Write a streamed reply one line at a time, as the CLI's stdout reader does.
fn stream_reply(e: &Env, id: &str, text: &str) {
    for l in [start(id), block(0, json!({ "type": "text", "text": "" })), text_delta(0, &text[..3]), text_delta(0, &text[3..]), assistant(id, text), stop_msg()] {
        e.write(None, &[l]);
    }
}

#[test]
fn a_streamed_reply_leaves_no_fragment_in_output_and_an_empty_live_file() {
    let e = env("blk-1");
    e.write(None, &[user("hello")]);
    stream_reply(&e, "m1", "marker-F-abc and the rest");
    e.write(None, &[result()]);
    assert_eq!(kinds(&e.output()), vec!["user", "assistant", "result"]);
    assert!(!e.output().contains("stream_event"));
    assert_eq!(e.live(), "", "the fragments left the live file once the message stopped");
    assert!(e.text(&e.fs, "blk-1", LIVE_FILE).is_none() && e.text(&e.fs, "blk-1", "output").is_none(), "the block has no copy of its own");
}

#[test]
fn fragments_of_a_reply_in_progress_are_in_the_live_file_only() {
    let e = env("blk-2");
    for l in [start("m1"), block(0, json!({ "type": "text", "text": "" })), text_delta(0, "so far")] {
        e.write(None, &[l]);
    }
    assert_eq!(e.output(), "");
    assert_eq!(e.live().lines().count(), 3);
    assert!(e.live().contains("so far"));
    assert!(e.text(&e.fs, "blk-2", LIVE_FILE).is_none(), "and none in the block, which has no copy of its own");
}

#[test]
fn a_reply_cut_off_at_the_turn_end_becomes_an_interrupted_line_before_the_boundary() {
    let e = env("blk-3");
    for l in [user("go"), start("m1"), block(0, json!({ "type": "text", "text": "" })), text_delta(0, "half an answer")] {
        e.write(None, &[l]);
    }
    e.write(None, &[result()]);
    assert_eq!(kinds(&e.output()), vec!["user", "assistant", "result"]);
    let v: Value = serde_json::from_str(e.output().lines().nth(1).unwrap()).unwrap();
    assert_eq!(v["interrupted"], true);
    assert_eq!(v["message"]["content"][0]["text"], "half an answer");
    assert_eq!(e.live(), "");
}

#[test]
fn a_fragment_that_cannot_be_proven_is_kept_in_output_at_the_turn_end() {
    let e = env("blk-4");
    let unknown = block(0, json!({ "type": "server_tool_use", "id": "srv_1", "name": "web_search", "input": {} }));
    for l in [start("m1"), unknown.clone(), stop_msg()] {
        e.write(None, &[l]);
    }
    e.write(None, &[result()]);
    let kept = e.output();
    assert!(kept.contains("server_tool_use"), "nothing is lost for want of a proof");
    assert_eq!(kinds(&kept), vec!["stream_event", "stream_event", "stream_event", "result"]);
    assert_eq!(e.live(), "");
}

/// A second pane, or another AgentMux, that does not run the agent writes its refusal while the reply is streaming.
#[test]
fn a_note_from_a_pane_that_does_not_run_the_agent_leaves_the_reply_in_progress_alone() {
    let e = env("blk-note-a");
    e.write(None, &[user("hello")]);
    e.write(None, &[start("m1"), block(0, json!({ "type": "text", "text": "" })), text_delta(0, "half a ")]);
    let live = e.live();
    assert!(live.contains("half a "));

    let other = env("blk-note-b");
    let refusal = line(json!({ "type": "result", "is_error": true, "subtype": "error_during_execution" }));
    let data = format!("{refusal}\n");
    append_note(None, &other.block, data.as_bytes(), Some(&other.fs), Some((&e.gfs, ZONE)), Some(ZONE));

    assert_eq!(kinds(&e.output()), ["user", "result"]);
    assert_eq!(e.live(), live);
}

#[test]
fn a_kill_leaves_the_live_file_and_the_next_start_reassembles_it() {
    let e = env("blk-5");
    for l in [user("go"), start("m1"), block(0, json!({ "type": "text", "text": "" })), text_delta(0, "received before the kill")] {
        e.write(None, &[l]);
    }
    assert!(!e.live().is_empty());
    forget("blk-5"); // a new process: nothing in memory
    e.write(None, &[init()]);
    assert_eq!(kinds(&e.output()), vec!["user", "assistant", "system"]);
    assert!(e.output().contains("received before the kill"));
    assert_eq!(e.live(), "");
    assert!(e.text(&e.fs, "blk-5", LIVE_FILE).is_none());
}

#[test]
fn a_leftover_whose_complete_line_is_already_stored_is_dropped_without_a_copy() {
    let e = env("blk-6");
    for l in [start("m1"), block(0, json!({ "type": "text", "text": "" })), text_delta(0, "done text"), assistant("m1", "done text")] {
        e.write(None, &[l]);
    }
    // The message had not stopped: the fragments are still in the live file, the complete line in output.
    assert!(!e.live().is_empty());
    forget("blk-6");
    e.write(None, &[init()]);
    assert_eq!(kinds(&e.output()), vec!["assistant", "system"], "no interrupted line for a block that is stored whole");
    assert_eq!(e.live(), "");
}

#[test]
fn a_marker_carried_only_by_fragments_is_in_no_file_after_the_reply() {
    let e = env("blk-7");
    stream_reply(&e, "m1", "plain text");
    // F is in a delta that the complete line does not repeat; the reply completes by the next boundary.
    for l in [start("m2"), block(0, json!({ "type": "text", "text": "" })), text_delta(0, "MARKER-F-ONLY-IN-FRAGMENTS"), assistant("m2", "MARKER-F-ONLY-IN-FRAGMENTS"), stop_msg(), result()] {
        e.write(None, &[l]);
    }
    for (fs, zone) in [(&e.gfs, ZONE), (&e.fs, "blk-7")] {
        for f in fs.list_files(zone).unwrap() {
            let bytes = fs.read_file(zone, &f.name).unwrap().unwrap_or_default();
            let text = String::from_utf8_lossy(&bytes);
            assert!(!text.contains("stream_event"), "{} holds a fragment", f.name);
        }
    }
}

struct Recorder(Mutex<Vec<mps::WSFileEventData>>);

impl mps::WpsClient for Arc<Recorder> {
    fn send_event(&self, _route_id: &str, event: mps::MuxEvent) {
        self.0.lock().unwrap().push(serde_json::from_value(event.data.unwrap()).unwrap());
    }
}

#[test]
fn fragments_are_announced_with_no_position_and_complete_lines_with_one() {
    let e = env("blk-8");
    let broker = mps::Broker::new();
    let rec = Arc::new(Recorder(Mutex::new(Vec::new())));
    broker.set_client(Box::new(Arc::clone(&rec)));
    broker.subscribe("route", mps::SubscriptionRequest { event: mps::EVENT_BLOCK_FILE.to_string(), scopes: vec!["block:blk-8".to_string()], allscopes: false });
    for l in [start("m1"), block(0, json!({ "type": "text", "text": "" })), text_delta(0, "abcdef"), assistant("m1", "abcdef"), stop_msg()] {
        e.write(Some(&broker), &[l]);
    }
    let seen = rec.0.lock().unwrap();
    assert_eq!(seen.len(), 5);
    let with_pos = seen.iter().filter(|d| !d.pos.is_empty()).count();
    assert_eq!(with_pos, 1, "only the complete line is positioned");
    assert!(seen.iter().filter(|d| d.pos.is_empty()).all(|d| d.offset.is_none()));
}

#[test]
fn archiving_after_a_kill_keeps_the_leftover_with_its_own_conversation() {
    let e = env("blk-9");
    for l in [user("go"), start("m1"), block(0, json!({ "type": "text", "text": "" })), text_delta(0, "cut before the archive")] {
        e.write(None, &[l]);
    }
    forget("blk-9"); // the process was killed; nothing recovered the live file yet
    let archived = crate::backend::agent_session::archive::archive_session_in(&e.fs, Some(&e.gfs), "def-live").unwrap().unwrap();
    let held = e.text(&e.gfs, &archived.0, "output").unwrap();
    assert!(held.contains("cut before the archive") && held.contains("interrupted"), "{held}");
    assert!(e.text(&e.gfs, ZONE, LIVE_FILE).is_none(), "no leftover for the next conversation");
    e.write(None, &[user("new conversation")]);
    assert_eq!(kinds(&e.output()), vec!["user"], "the new conversation starts clean");
}

#[test]
fn a_cut_off_reply_of_a_writer_with_only_the_blocks_own_copy_is_recovered_from_it() {
    // A writer fenced out of the agent's record passes no shared zone: the block's own files are all it has,
    // and a defined agent's other writes (one shared copy) leave no second copy to recover from.
    let e = env("blk-10");
    let write = |l: String| append_transcript(None, "blk-10", format!("{l}
").as_bytes(), Some(&e.fs), None, Some(ZONE), None);
    for l in [user("go"), start("m1"), block(0, json!({ "type": "text", "text": "" })), text_delta(0, "kept only in the block's copy")] {
        write(l);
    }
    forget("blk-10");
    write(init());
    let held = e.text(&e.fs, "blk-10", "output").unwrap_or_default();
    assert_eq!(kinds(&held), vec!["user", "assistant", "system"]);
    assert!(held.contains("kept only in the block's copy"));
    assert!(e.text(&e.gfs, ZONE, "output").is_none(), "nothing reached the shared zone");
}

#[test]
fn settling_a_zone_with_no_live_file_is_a_success() {
    let e = env("blk-11");
    assert!(settle(&e.gfs, ZONE));
}

#[test]
fn a_write_without_an_agent_stream_is_not_split() {
    let fs = Arc::new(FileStore::open_in_memory().unwrap());
    let frag = start("m1");
    append_transcript(None, "term-1", format!("{frag}\n").as_bytes(), Some(&fs), None, None, None);
    assert!(fs.read_file("term-1", LIVE_FILE).unwrap().is_none());
    assert!(String::from_utf8(fs.read_file("term-1", "output").unwrap().unwrap()).unwrap().contains("stream_event"));
}

/// Make every write to the store fail (not as damage: a refusal that goes away), and let them through again.
fn refuse_writes(fs: &FileStore, refuse: bool) {
    let on = if refuse { "ON" } else { "OFF" };
    fs.conn().lock().unwrap().execute_batch(&format!("PRAGMA query_only={on};")).unwrap();
}

#[test]
fn a_fragment_is_kept_once_while_the_shared_store_takes_it() {
    let e = env("blk-fb-1");
    for l in [user("go"), start("m1"), block(0, json!({ "type": "text", "text": "" })), text_delta(0, "one copy")] {
        e.write(None, &[l]);
    }
    assert!(e.live().contains("one copy"));
    assert!(e.text(&e.fs, "blk-fb-1", LIVE_FILE).is_none(), "a defined agent's fragment is not also written to the block's own copy");
}

#[test]
fn a_fragment_the_shared_store_refused_is_kept_in_the_blocks_own_live_file_and_recovered_after_a_kill() {
    let e = env("blk-fb-2");
    e.write(None, &[user("go")]);
    refuse_writes(&e.gfs, true);
    for l in [start("m1"), block(0, json!({ "type": "text", "text": "" })), text_delta(0, "streamed while the store refused")] {
        e.write(None, &[l]);
    }
    assert!(e.live().is_empty(), "the shared store took nothing");
    assert!(e.text(&e.fs, "blk-fb-2", LIVE_FILE).unwrap_or_default().contains("streamed while the store refused"), "the block's own copy has it");

    // The process is killed; the next one finds the shared store working again.
    forget("blk-fb-2");
    refuse_writes(&e.gfs, false);
    e.write(None, &[init()]);
    let out = e.output();
    assert!(out.contains("streamed while the store refused"), "recovered into the shared transcript: {out}");
    assert_eq!(kinds(&out), vec!["user", "assistant", "system"]);
    assert!(e.text(&e.fs, "blk-fb-2", LIVE_FILE).is_none(), "the block's live file is emptied once recovered");
}

#[test]
fn a_line_the_shared_store_refused_reaches_it_before_the_next_one_so_the_transcript_is_not_split() {
    let e = env("blk-fb-3");
    e.write(None, &[user("first")]);
    refuse_writes(&e.gfs, true);
    e.write(None, &[user("second")]);
    e.write(None, &[user("third")]);
    assert!(!e.output().contains("second"), "nothing reached the shared store yet");
    let own = e.text(&e.fs, "blk-fb-3", "output").unwrap_or_default();
    assert!(own.contains("second") && own.contains("third"), "the block's copy holds what the shared store refused: {own}");

    refuse_writes(&e.gfs, false);
    e.write(None, &[user("fourth")]);
    let out = e.output();
    let at = |w: &str| out.find(w).unwrap_or_else(|| panic!("{w} is missing from the shared transcript: {out}"));
    assert!(at("first") < at("second") && at("second") < at("third") && at("third") < at("fourth"), "in order: {out}");
    assert_eq!(out.matches("second").count(), 1, "each line once: {out}");

    // Caught up: the next line goes straight through and nothing is sent twice.
    e.write(None, &[user("fifth")]);
    assert_eq!(e.output().matches("second").count(), 1);
    assert!(e.output().contains("fifth"));
}

#[test]
fn a_line_still_refused_after_a_catch_up_stays_held_and_arrives_in_order() {
    let e = env("blk-fb-4");
    refuse_writes(&e.gfs, true);
    e.write(None, &[user("a")]);
    e.write(None, &[user("b")]);
    refuse_writes(&e.gfs, false);
    e.write(None, &[user("c")]);
    refuse_writes(&e.gfs, true);
    e.write(None, &[user("d")]);
    refuse_writes(&e.gfs, false);
    e.write(None, &[user("e")]);
    let out = e.output();
    let order: Vec<usize> = ["\"a\"", "\"b\"", "\"c\"", "\"d\"", "\"e\""].iter().map(|w| out.find(w).unwrap_or_else(|| panic!("{w} missing: {out}"))).collect();
    assert!(order.windows(2).all(|w| w[0] < w[1]), "in order: {out}");
    assert_eq!(out.lines().count(), 5, "each line once: {out}");
}

#[test]
fn lines_held_for_a_zone_go_to_it_before_its_archive_and_never_into_the_next_conversation() {
    let e = env("blk-fb-5");
    e.write(None, &[user("first")]);
    refuse_writes(&e.gfs, true);
    e.write(None, &[user("refused")]);
    refuse_writes(&e.gfs, false);
    assert!(!e.output().contains("refused"));

    // The conversation is archived before another append: what was held belongs to it.
    assert!(settle(&e.gfs, ZONE));
    assert_eq!(e.output().matches("refused").count(), 1, "the archive has the line: {}", e.output());
    // The next conversation starts empty, and its first append does not bring the old line again.
    e.gfs.delete_file(ZONE, "output").unwrap();
    e.write(None, &[user("fresh")]);
    let out = e.output();
    assert!(out.contains("fresh") && !out.contains("refused") && !out.contains("first"), "{out}");
}

#[test]
fn fragments_the_shared_store_refused_are_sent_to_it_ahead_of_the_next_ones_and_the_own_file_is_emptied() {
    let e = env("blk-fb-6");
    e.write(None, &[user("go"), start("m1"), block(0, json!({ "type": "text", "text": "" }))]);
    refuse_writes(&e.gfs, true);
    e.write(None, &[text_delta(0, "early ")]);
    assert!(e.text(&e.fs, "blk-fb-6", LIVE_FILE).unwrap_or_default().contains("early "));
    refuse_writes(&e.gfs, false);
    e.write(None, &[text_delta(0, "late")]);
    let live = e.live();
    assert!(live.find("early ").unwrap_or(usize::MAX) < live.find("late").unwrap_or(0), "in order in the shared live file: {live}");
    assert!(e.text(&e.fs, "blk-fb-6", LIVE_FILE).is_none(), "the block's own file is emptied once the shared one has them");

    // A kill now loses nothing: the shared live file alone holds the whole reply.
    forget("blk-fb-6");
    e.write(None, &[init()]);
    assert!(e.output().contains("early late"), "{}", e.output());
}

#[test]
fn fragments_kept_only_in_the_blocks_file_are_added_to_the_ones_the_shared_file_has_when_the_process_is_killed() {
    let e = env("blk-fb-7");
    e.write(None, &[user("go"), start("m1"), block(0, json!({ "type": "text", "text": "" })), text_delta(0, "first part, ")]);
    refuse_writes(&e.gfs, true);
    e.write(None, &[text_delta(0, "second part")]);
    forget("blk-fb-7"); // killed during the outage
    refuse_writes(&e.gfs, false);
    e.write(None, &[init()]);
    let out = e.output();
    assert!(out.contains("first part, second part"), "both parts, in order, in one reply: {out}");
    assert_eq!(kinds(&out), vec!["user", "assistant", "system"]);
    assert!(e.text(&e.fs, "blk-fb-7", LIVE_FILE).is_none() && e.live().is_empty());
}

#[test]
fn an_archive_keeps_the_fragments_of_an_unfinished_reply_the_shared_store_refused() {
    let e = env("blk-fb-8");
    e.write(None, &[user("go"), start("m1"), block(0, json!({ "type": "text", "text": "" })), text_delta(0, "kept ")]);
    refuse_writes(&e.gfs, true);
    e.write(None, &[text_delta(0, "refused part")]);
    refuse_writes(&e.gfs, false);
    assert!(e.live().contains("kept ") && !e.live().contains("refused part"), "the shared live file lacks the refused part: {}", e.live());

    // The conversation is archived before another fragment arrives: the interrupted reply is whole.
    assert!(settle(&e.gfs, ZONE));
    let out = e.output();
    assert!(out.contains("kept refused part"), "{out}");
    assert_eq!(kinds(&out), vec!["user", "assistant"]);
    assert_eq!(e.live(), "");
    assert!(e.text(&e.fs, "blk-fb-8", LIVE_FILE).is_none(), "the block's own live file is gone");
}

#[test]
fn a_quick_launch_streams_block_copy_that_lacks_the_end_is_a_prefix_not_more_fragments() {
    // Both copies are written the same; the block's store refuses a later fragment while the shared one takes it.
    let (fs, gfs) = (Arc::new(FileStore::open_in_memory().unwrap()), Arc::new(FileStore::open_in_memory().unwrap()));
    let (block_id, zone) = ("blk-ql-1", "agent:claude:current");
    let w = |l: String| append_transcript(None, block_id, format!("{l}\n").as_bytes(), Some(&fs), Some((&gfs, zone)), Some(zone), None);
    for l in [user("go"), start("m1"), block(0, json!({ "type": "text", "text": "" })), text_delta(0, "early ")] {
        w(l);
    }
    refuse_writes(&fs, true);
    w(text_delta(0, "later text"));
    refuse_writes(&fs, false);
    let shared_live = String::from_utf8(gfs.read_file(zone, LIVE_FILE).unwrap().unwrap()).unwrap();
    assert!(shared_live.contains("early ") && shared_live.contains("later text"), "{shared_live}");

    forget(block_id);
    w(init());
    let out = String::from_utf8(gfs.read_file(zone, "output").unwrap().unwrap()).unwrap();
    assert!(out.contains("early later text"), "the later text is kept: {out}");
    assert_eq!(out.matches("early").count(), 1, "the prefix is not replayed over it: {out}");
}

#[test]
fn a_kill_between_the_catch_up_and_the_deletion_does_not_replay_the_held_fragments() {
    let e = env("blk-fb-9");
    e.write(None, &[user("go"), start("m1"), block(0, json!({ "type": "text", "text": "" })), text_delta(0, "early ")]);
    refuse_writes(&e.gfs, true);
    e.write(None, &[text_delta(0, "held part")]);
    refuse_writes(&e.gfs, false);
    // The catch-up appended the held fragments to the shared live file, and the process died before the block's own file was deleted.
    let own = e.fs.read_file("blk-fb-9", LIVE_FILE).unwrap().expect("the block's own live file holds the refused fragment");
    e.gfs.append_data(ZONE, LIVE_FILE, &own).unwrap();
    forget("blk-fb-9");
    e.write(None, &[init()]);
    let out = e.output();
    assert!(out.contains("early held part"), "{out}");
    assert_eq!(out.matches("held part").count(), 1, "each fragment once: {out}");
}

/// A block that goes to another conversation: its record holds only its own lines.
#[test]
fn a_reply_in_progress_stays_with_the_conversation_it_belongs_to() {
    const OTHER: &str = "agent:def-live-other:current";
    let e = env("blk-zone-1");
    e.write(None, &[user("go")]);
    e.write(None, &[start("m1"), block(0, json!({ "type": "text", "text": "" })), text_delta(0, "part of the first reply")]);

    let data = format!("{}\n", init());
    append_transcript(None, &e.block, data.as_bytes(), Some(&e.fs), Some((&e.gfs, OTHER)), Some(OTHER), None);

    let other = e.text(&e.gfs, OTHER, "output").unwrap_or_default();
    assert_eq!(kinds(&other), vec!["system"], "only the second conversation's own line: {other}");
    assert!(!other.contains("part of the first reply"));
    assert!(e.live().contains("part of the first reply"), "the first conversation's live file stays for its own recovery");
    forget(&e.block);
}

/// A reply cut off before an archive is in the archive only, not in the conversation that follows.
#[test]
fn an_archived_partial_reply_is_in_the_archive_only() {
    let e = env("blk-zone-2");
    for l in [user("go"), start("m1"), block(0, json!({ "type": "text", "text": "" })), text_delta(0, "cut before the archive")] {
        e.write(None, &[l]);
    }
    let archived = crate::backend::agent_session::archive::archive_session_in(&e.fs, Some(&e.gfs), "def-live").unwrap().unwrap();
    assert!(e.text(&e.gfs, &archived.0, "output").unwrap().contains("cut before the archive"));

    e.write(None, &[init()]);

    assert_eq!(kinds(&e.output()), vec!["system"], "{}", e.output());
    forget(&e.block);
}

#[test]
fn a_withheld_value_split_across_fragments_is_masked_in_a_cut_off_reply() {
    let secret = "s3cret-split-across-deltas-93d";
    crate::backend::transcript::withhold::hold("live-test", secret, None);
    let e = env("blk-withheld");
    for l in [user("go"), start("m1"), block(0, json!({ "type": "text", "text": "" })), text_delta(0, &secret[..9]), text_delta(0, &secret[9..]), init()] {
        e.write(None, &[l]);
    }
    let out = e.output();
    crate::backend::transcript::withhold::release("live-test");
    assert!(out.contains("interrupted") && !out.contains(secret), "{out}");
    forget(&e.block);
}
