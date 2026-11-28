// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What an export carries of an agent's conversation: the history store's compact form, one file per session
//! (SPEC_HISTORY_COMPACT_FORM_ONLY section 3, the bundle export row). The export reads the store only. It never reads a
//! provider's own session file: that file is a second, raw copy of the conversation that AgentMux removes by session id
//! when a session ends, so an export that copied it would put a copy back that the history guarantee takes away.
//!
//! A session is a zone of the global transcript store: the agent's current one, and each archive an ended session left
//! (`agent:<id>:archive:<ms>`). Each is rendered as newline-delimited JSON, one line per message: the fragments of a
//! streamed reply are dropped where the complete line proves them redundant, and a reply that was cut off is one
//! `interrupted` line. A value srv holds secret is replaced by the withhold mark.

use crate::backend::agent_session::{agent_current_zone, is_valid_definition_id, OUTPUT_FILE};
use crate::backend::storage::error::StoreError;
use crate::backend::storage::filestore::FileStore;
use crate::backend::transcript::compact::{compact_lines, WindowEnd};
use crate::backend::transcript::live::LIVE_FILE;
use crate::backend::transcript::withhold;

/// One session an export can carry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Conversation {
    /// Where it goes in the archive.
    pub path: String,
    /// Its zone in the store.
    pub zone: String,
    /// The size of its `output` file in the store, which is the most its compact form can be.
    pub size: i64,
}

/// The sessions of an agent that have content, newest first: the current one, then the archives by their time.
pub fn conversations(store: &FileStore, definition_id: &str) -> Result<Vec<Conversation>, StoreError> {
    if !is_valid_definition_id(definition_id) {
        return Ok(Vec::new());
    }
    let mut found = Vec::new();
    let current = agent_current_zone(definition_id);
    if let Some(file) = store.stat(&current, OUTPUT_FILE)?.filter(|f| f.size > 0) {
        found.push(Conversation { path: "history/current.jsonl".to_string(), zone: current, size: file.size });
    }
    let prefix = format!("agent:{definition_id}:archive:");
    let mut archives: Vec<(u64, String)> = store
        .zone_ids_with_prefix(&prefix)?
        .into_iter()
        .filter_map(|zone| zone.strip_prefix(&prefix).and_then(|at| at.parse::<u64>().ok()).map(|at| (at, zone)))
        .collect();
    archives.sort_by_key(|(at, _)| std::cmp::Reverse(*at));
    for (at, zone) in archives {
        if let Some(file) = store.stat(&zone, OUTPUT_FILE)?.filter(|f| f.size > 0) {
            found.push(Conversation { path: format!("history/archive-{at}.jsonl"), zone, size: file.size });
        }
    }
    Ok(found)
}

/// The compact form of one session, as newline-delimited JSON. `output` and `output.live` are read together, so a reply in
/// progress is not lost.
pub fn render(store: &FileStore, zone: &str) -> Result<String, StoreError> {
    let mut files = store.read_files_consistent(zone, &[OUTPUT_FILE, LIVE_FILE])?.into_iter();
    let output = files.next().flatten().unwrap_or_default();
    let live = files.next().flatten().unwrap_or_default();
    Ok(compact_ndjson(&output, &live))
}

/// The compact form of `output` followed by the fragments in `live`, with every value srv holds secret withheld.
pub fn compact_ndjson(output: &[u8], live: &[u8]) -> String {
    let text = String::from_utf8_lossy(output);
    let live_text = String::from_utf8_lossy(live);
    let lines: Vec<&str> = text.split('\n').chain(live_text.split('\n')).map(|l| l.trim_end_matches('\r')).filter(|l| !l.is_empty()).collect();
    let (compact, _) = compact_lines(&lines, WindowEnd::Final);
    let mut out = String::with_capacity(compact.iter().map(|l| l.len() + 1).sum());
    for line in &compact {
        out.push_str(line);
        out.push('\n');
    }
    withhold::text(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::storage::filestore::{FileMeta, FileOpts};
    use serde_json::json;
    use std::collections::HashMap;

    fn put(fs: &FileStore, zone: &str, name: &str, body: &str) {
        let meta: FileMeta = HashMap::new();
        fs.make_file(zone, name, meta, FileOpts::default()).unwrap();
        fs.write_file(zone, name, body.as_bytes()).unwrap();
    }

    fn user(text: &str) -> String {
        json!({ "type": "user", "session_id": "s", "message": { "role": "user", "content": text } }).to_string()
    }

    fn fragment(text: &str) -> String {
        let event = json!({ "type": "content_block_delta", "index": 0, "delta": { "type": "text_delta", "text": text } });
        json!({ "type": "stream_event", "session_id": "s", "parent_tool_use_id": null, "event": event }).to_string()
    }

    fn start(id: &str) -> String {
        let event = json!({ "type": "message_start", "message": { "id": id, "role": "assistant", "content": [] } });
        json!({ "type": "stream_event", "session_id": "s", "parent_tool_use_id": null, "event": event }).to_string()
    }

    fn block_start() -> String {
        let event = json!({ "type": "content_block_start", "index": 0, "content_block": { "type": "text", "text": "" } });
        json!({ "type": "stream_event", "session_id": "s", "parent_tool_use_id": null, "event": event }).to_string()
    }

    fn assistant(id: &str, text: &str) -> String {
        json!({ "type": "assistant", "session_id": "s", "message": { "id": id, "role": "assistant", "content": [{ "type": "text", "text": text }] } }).to_string()
    }

    #[test]
    fn a_session_with_no_fragments_is_exported_as_it_is() {
        let body = format!("{}\n{}\n", user("hello"), assistant("m1", "hi"));
        assert_eq!(compact_ndjson(body.as_bytes(), b""), body);
    }

    #[test]
    fn the_fragments_of_a_finished_reply_are_not_exported() {
        let body = [user("hello"), start("m1"), block_start(), fragment("h"), fragment("i"), assistant("m1", "hi")].join("\n") + "\n";
        let out = compact_ndjson(body.as_bytes(), b"");
        assert!(!out.contains("stream_event"), "{out}");
        assert_eq!(out.lines().count(), 2, "{out}");
        assert!(out.contains("\"hi\""), "{out}");
    }

    #[test]
    fn a_reply_in_the_live_file_becomes_one_interrupted_line() {
        let output = format!("{}\n", user("hello"));
        let live = [start("m2"), block_start(), fragment("par")].join("\n") + "\n";
        let out = compact_ndjson(output.as_bytes(), live.as_bytes());
        assert!(!out.contains("stream_event"), "{out}");
        assert_eq!(out.lines().count(), 2, "{out}");
        assert!(out.contains("par"), "what streamed so far is kept: {out}");
    }

    #[test]
    fn a_value_srv_holds_secret_is_not_exported() {
        let value = "canary-conversation-4471-ZxCv";
        crate::backend::transcript::withhold::register(value);
        let body = format!("{}\n", user(&format!("the key is {value}")));
        let out = compact_ndjson(body.as_bytes(), b"");
        assert!(!out.contains(value), "{out}");
        assert!(out.contains(crate::backend::transcript::withhold::MARK), "{out}");
    }

    #[test]
    fn the_current_session_and_each_archive_are_listed_newest_first_and_empty_ones_are_not() {
        let fs = FileStore::open_in_memory().unwrap();
        put(&fs, "agent:agent-1:current", OUTPUT_FILE, &format!("{}\n", user("now")));
        put(&fs, "agent:agent-1:archive:100", OUTPUT_FILE, &format!("{}\n", user("old")));
        put(&fs, "agent:agent-1:archive:300", OUTPUT_FILE, &format!("{}\n", user("newer")));
        put(&fs, "agent:agent-1:archive:200", OUTPUT_FILE, "");
        put(&fs, "agent:agent-2:current", OUTPUT_FILE, &format!("{}\n", user("someone else")));
        let found = conversations(&fs, "agent-1").unwrap();
        let paths: Vec<&str> = found.iter().map(|c| c.path.as_str()).collect();
        assert_eq!(paths, ["history/current.jsonl", "history/archive-300.jsonl", "history/archive-100.jsonl"]);
        assert!(found.iter().all(|c| c.zone.starts_with("agent:agent-1:") && c.size > 0));
    }

    #[test]
    fn a_session_is_rendered_from_the_store_and_a_name_that_is_not_an_id_finds_nothing() {
        let fs = FileStore::open_in_memory().unwrap();
        let body = format!("{}\n", user("hello"));
        put(&fs, "agent:agent-1:current", OUTPUT_FILE, &body);
        assert_eq!(render(&fs, "agent:agent-1:current").unwrap(), body);
        assert!(conversations(&fs, "agent:other").unwrap().is_empty());
        assert!(conversations(&fs, "").unwrap().is_empty());
        assert_eq!(render(&fs, "agent:nobody:current").unwrap(), "");
    }

    #[test]
    fn the_live_file_is_read_with_the_output() {
        let fs = FileStore::open_in_memory().unwrap();
        put(&fs, "agent:agent-1:current", OUTPUT_FILE, &format!("{}\n", user("hello")));
        put(&fs, "agent:agent-1:current", LIVE_FILE, &([start("m3"), block_start(), fragment("so far")].join("\n") + "\n"));
        let out = render(&fs, "agent:agent-1:current").unwrap();
        assert!(out.contains("so far") && !out.contains("stream_event"), "{out}");
    }
}
