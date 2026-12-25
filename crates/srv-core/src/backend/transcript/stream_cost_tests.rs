// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What a streamed reply costs the page and the store, with the live file (`stamp_tsidx` true, the
//! agent path) and without it (false: the lines are appended whole, as every line was before the live
//! file). The same reply is written both ways to file-backed stores and counted. Run with
//! `--nocapture` to read the numbers.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use base64::Engine as _;
use serde_json::{json, Value};

use crate::backend::mps;
use crate::backend::storage::filestore::FileStore;
use crate::backend::transcript::append::append_transcript;

struct Recorder(Mutex<Vec<mps::WSFileEventData>>);

impl mps::WpsClient for Arc<Recorder> {
    fn send_event(&self, _route_id: &str, event: mps::MuxEvent) {
        self.0.lock().unwrap().push(serde_json::from_value(event.data.unwrap()).unwrap());
    }
}

fn ev(event: Value) -> String {
    json!({ "type": "stream_event", "session_id": "s", "parent_tool_use_id": null, "event": event }).to_string()
}

/// A reply of `deltas` text fragments, as the CLI writes it with partial messages on, one line each.
fn reply(id: &str, deltas: usize) -> Vec<String> {
    let mut lines = vec![
        json!({ "type": "user", "session_id": "s", "message": { "role": "user", "content": "go" } }).to_string(),
        ev(json!({ "type": "message_start", "message": { "id": id, "role": "assistant", "content": [] } })),
        ev(json!({ "type": "content_block_start", "index": 0, "content_block": { "type": "text", "text": "" } })),
    ];
    let mut text = String::new();
    for n in 0..deltas {
        let piece = format!("word{n} ");
        text.push_str(&piece);
        lines.push(ev(json!({ "type": "content_block_delta", "index": 0, "delta": { "type": "text_delta", "text": piece } })));
    }
    lines.push(ev(json!({ "type": "content_block_stop", "index": 0 })));
    lines.push(json!({ "type": "assistant", "session_id": "s", "message": { "id": id, "role": "assistant", "content": [{ "type": "text", "text": text }] } }).to_string());
    lines.push(ev(json!({ "type": "message_stop" })));
    lines.push(json!({ "type": "result", "session_id": "s", "subtype": "success" }).to_string());
    lines
}

#[derive(Debug)]
struct Counts {
    events: usize,
    positioned: usize,
    bytes: usize,
    /// Lines carried by more than one event.
    twice: usize,
    /// What a pane opened after the reply reads: the size of `output`.
    output_bytes: usize,
    /// Fragment lines left in `output`.
    fragments_in_output: usize,
    micros_per_line: u128,
}

fn run(live: bool, lines: &[String], dir: &std::path::Path) -> Counts {
    let tag = if live { "live" } else { "whole" };
    let gfs = Arc::new(FileStore::open(&dir.join(format!("{tag}.db"))).unwrap());
    let block = format!("blk-cost-{tag}");
    let zone = format!("agent:def-cost-{tag}:current");
    let broker = mps::Broker::new();
    let rec = Arc::new(Recorder(Mutex::new(Vec::new())));
    broker.set_client(Box::new(Arc::clone(&rec)));
    broker.subscribe("route", mps::SubscriptionRequest { event: mps::EVENT_BLOCK_FILE.to_string(), scopes: vec![format!("block:{block}")], allscopes: false });
    let started = Instant::now();
    for l in lines {
        append_transcript(Some(&broker), &block, format!("{l}\n").as_bytes(), None, Some((&gfs, &zone)), live.then_some(zone.as_str()), None);
    }
    let micros_per_line = started.elapsed().as_micros() / lines.len() as u128;
    let seen = rec.0.lock().unwrap();
    let mut carried: HashMap<String, usize> = HashMap::new();
    let mut bytes = 0;
    for d in seen.iter() {
        let data = base64::engine::general_purpose::STANDARD.decode(&d.data64).unwrap();
        bytes += data.len();
        for line in String::from_utf8(data).unwrap().lines() {
            *carried.entry(line.to_string()).or_insert(0) += 1;
        }
    }
    let output = String::from_utf8(gfs.read_file(&zone, "output").unwrap().unwrap_or_default()).unwrap();
    Counts {
        events: seen.len(),
        positioned: seen.iter().filter(|d| !d.pos.is_empty()).count(),
        bytes,
        twice: carried.values().filter(|n| **n > 1).count(),
        output_bytes: output.len(),
        fragments_in_output: output.lines().filter(|l| l.contains("\"stream_event\"")).count(),
        micros_per_line,
    }
}

#[test]
fn a_streamed_reply_sends_the_page_no_more_than_it_did_and_leaves_a_smaller_output() {
    let dir = tempfile::tempdir().unwrap();
    let lines = reply("m1", 400);
    let whole = run(false, &lines, dir.path());
    let live = run(true, &lines, dir.path());
    println!("lines written:        {}", lines.len());
    println!("appended whole (before the live file): {whole:?}");
    println!("live file (now):                       {live:?}");
    assert_eq!(live.events, whole.events, "one event per line either way");
    assert_eq!(live.bytes, whole.bytes, "the same bytes reach the page");
    assert_eq!(live.twice, 0, "no line is sent twice");
    assert_eq!(whole.twice, 0);
    assert_eq!(live.fragments_in_output, 0);
    assert!(whole.fragments_in_output >= 400);
    assert!(live.output_bytes * 5 < whole.output_bytes, "a pane opened afterwards replays far less");
    assert_eq!(whole.positioned, whole.events, "before: every event carried its place in the stream");
    assert!(live.positioned < 10, "now only the complete lines do");
}
