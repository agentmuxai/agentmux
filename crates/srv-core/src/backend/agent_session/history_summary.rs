// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What an agent was last asked, read from its GLOBAL transcript zone.
//!
//! "My Agents" needs a preview, a last-activity time and an honest empty state
//! for every agent, whether or not it was launched in this channel and whether
//! or not a pane is open. The per-block `output.state.json` it used to read is
//! no longer written; the history lives under `agent:<defId>:current` (or, once
//! archived, `agent:<defId>:archive:<ms>`) in the shared transcript store, keyed
//! by agent id and written by every channel.
//!
//! The `output` file there is the provider's raw NDJSON stream and can be
//! gigabytes (most of it `stream_event` deltas), so it is never loaded whole:
//! the newest user prompt is found by reading backwards in fixed chunks, up to
//! a cap, and the result is remembered until the file changes.
//! Spec: SPEC_MY_AGENTS_TILES_AUTH_AND_HISTORY_2026_10_03.md §5.3.

use std::collections::HashMap;
use std::sync::Mutex;

use crate::backend::storage::error::StoreError;
use crate::backend::storage::filestore::FileStore;
use crate::backend::transcript::damage;

use super::archive::collapse_preview;
use super::session_io::OUTPUT_FILE;
use super::zone_naming::{agent_current_zone, is_valid_definition_id};

/// Bytes read per backwards step.
const CHUNK: i64 = 1024 * 1024;
/// The most of a transcript's tail one lookup reads. Real transcripts put the
/// newest user prompt well inside the last two chunks; past this the answer is
/// "none recent", not a longer read.
const MAX_SCAN: i64 = 4 * CHUNK;
/// A single line longer than this is skipped rather than carried across chunks.
const MAX_LINE: usize = 2 * 1024 * 1024;
/// Remembered results kept before the memo is reset.
const MEMO_CAP: usize = 512;

/// What the transcript store knows about one agent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HistoryRead {
    /// No transcript for this agent: it has never run, or left nothing behind.
    NoTranscript,
    /// A transcript exists.
    Transcript(AgentHistory),
    /// The store could not be read; the real state is unknown.
    Failed,
    /// The agent's zone in the shared store is corrupt (`transcript::damage`):
    /// the caller reads the block's own copy instead ([`read_block_history`]).
    Damaged,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentHistory {
    /// The newest real user prompt in the scanned tail, collapsed to one line.
    /// Empty when the tail holds none (a long run of tool work).
    pub last_user_message: String,
    /// When the transcript last changed, in the store's own unit (ms).
    pub last_activity_ms: i64,
}

/// The store to read: the process-global transcript store, or in tests the one
/// the current thread installed.
fn history_store() -> Option<std::sync::Arc<FileStore>> {
    #[cfg(any(test, feature = "test-support"))]
    {
        if let Some(s) = TEST_STORE.with(|t| t.borrow().clone()) {
            return Some(s);
        }
    }
    super::global_store::global_transcript_store().cloned()
}

#[cfg(any(test, feature = "test-support"))]
thread_local! {
    static TEST_STORE: std::cell::RefCell<Option<std::sync::Arc<FileStore>>> =
        const { std::cell::RefCell::new(None) };
}

/// Install a transcript store for the current thread only (tests).
#[cfg(any(test, feature = "test-support"))]
pub fn set_test_store(store: Option<std::sync::Arc<FileStore>>) {
    TEST_STORE.with(|t| *t.borrow_mut() = store);
}

/// History for each distinct agent id, read on the blocking pool. Empty when no
/// transcript store is installed, which callers treat as "use the old source".
pub async fn read_histories(definition_ids: Vec<String>) -> HashMap<String, HistoryRead> {
    let Some(store) = history_store() else {
        return HashMap::new();
    };
    let mut ids = definition_ids;
    ids.sort();
    ids.dedup();
    tokio::task::spawn_blocking(move || {
        ids.into_iter()
            .map(|id| {
                let r = read_agent_history(&store, &id);
                (id, r)
            })
            .collect()
    })
    .await
    .unwrap_or_default()
}

type MemoKey = (usize, String);
type MemoVal = (i64, i64, AgentHistory);

fn memo() -> &'static Mutex<HashMap<MemoKey, MemoVal>> {
    static MEMO: std::sync::OnceLock<Mutex<HashMap<MemoKey, MemoVal>>> = std::sync::OnceLock::new();
    MEMO.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Read what `definition_id`'s transcript says, falling back to its newest
/// archive when the current zone is empty. A zone of the shared store that is
/// corrupt is [`HistoryRead::Damaged`], at once if it was found so before.
pub fn read_agent_history(store: &FileStore, definition_id: &str) -> HistoryRead {
    if !is_valid_definition_id(definition_id) {
        return HistoryRead::NoTranscript;
    }
    if damage::is_damaged(&agent_current_zone(definition_id)) {
        return HistoryRead::Damaged;
    }
    let zone = match newest_zone_with_output(store, definition_id) {
        Ok(Some(z)) => z,
        Ok(None) => return HistoryRead::NoTranscript,
        Err(e) => {
            if damage::note_corrupt(&agent_current_zone(definition_id), "tail read", &e) {
                return HistoryRead::Damaged;
            }
            tracing::warn!(error = %e, definition_id, "agent history: transcript lookup failed");
            return HistoryRead::Failed;
        }
    };
    let (zone, size, modts) = zone;
    if damage::is_damaged(&zone) {
        return HistoryRead::Damaged;
    }
    history_of(store, &zone, size, modts)
}

/// What the block's own copy of its transcript (zone = the block id, in the
/// block's store) says: the answer when the agent's zone in the shared store is
/// [`HistoryRead::Damaged`].
pub fn read_block_history(store: &FileStore, block_id: &str) -> HistoryRead {
    match store.stat(block_id, OUTPUT_FILE) {
        Ok(Some(f)) if f.size > 0 => history_of(store, block_id, f.size, f.modts),
        Ok(_) => HistoryRead::NoTranscript,
        Err(e) => {
            tracing::warn!(error = %e, block_id, "agent history: the block's own transcript lookup failed");
            HistoryRead::Failed
        }
    }
}

/// The history in `zone` of `store`, whose `output` is `size` bytes and was last
/// changed at `modts`; remembered until the file changes.
fn history_of(store: &FileStore, zone: &str, size: i64, modts: i64) -> HistoryRead {
    let key = (store as *const FileStore as usize, zone.to_string());
    if let Some((s, m, h)) = memo().lock().unwrap().get(&key) {
        if *s == size && *m == modts {
            return HistoryRead::Transcript(h.clone());
        }
    }
    let last_user_message = match scan_tail_for_prompt(store, zone, size) {
        Ok(m) => m,
        Err(e) => {
            if damage::note_if_shared(store, zone, "tail read", &e) {
                return HistoryRead::Damaged;
            }
            tracing::warn!(error = %e, zone = %zone, "agent history: transcript tail read failed");
            return HistoryRead::Failed;
        }
    };
    let history = AgentHistory { last_user_message, last_activity_ms: modts };
    let mut memo = memo().lock().unwrap();
    if memo.len() >= MEMO_CAP {
        memo.clear();
    }
    memo.insert(key, (size, modts, history.clone()));
    HistoryRead::Transcript(history)
}

/// `(zone, size, modts)` of the agent's current zone if it has output, else of
/// its newest archive that does.
fn newest_zone_with_output(
    store: &FileStore,
    definition_id: &str,
) -> Result<Option<(String, i64, i64)>, StoreError> {
    let current = agent_current_zone(definition_id);
    if let Some(f) = store.stat(&current, OUTPUT_FILE)? {
        if f.size > 0 {
            return Ok(Some((current, f.size, f.modts)));
        }
    }
    let prefix = format!("agent:{definition_id}:archive:");
    let mut archives: Vec<(u64, String)> = store
        .zone_ids_with_prefix(&prefix)?
        .into_iter()
        .filter_map(|z| z.strip_prefix(&prefix).and_then(|t| t.parse::<u64>().ok()).map(|ts| (ts, z)))
        .collect();
    archives.sort_by(|a, b| b.0.cmp(&a.0));
    for (_, zone) in archives {
        if let Some(f) = store.stat(&zone, OUTPUT_FILE)? {
            if f.size > 0 {
                return Ok(Some((zone, f.size, f.modts)));
            }
        }
    }
    Ok(None)
}

/// The newest real user prompt within the last [`MAX_SCAN`] bytes of `output`,
/// or an empty string if there is none.
fn scan_tail_for_prompt(store: &FileStore, zone: &str, size: i64) -> Result<String, StoreError> {
    let floor = (size - MAX_SCAN).max(0);
    let mut end = size;
    // The start of the line that straddles the boundary with the chunk after
    // this one; prepended to nothing, appended to this chunk's bytes.
    let mut carry: Vec<u8> = Vec::new();
    while end > floor {
        let start = (end - CHUNK).max(floor);
        let (_, mut buf) = store.read_at(zone, OUTPUT_FILE, start, end - start)?;
        buf.extend_from_slice(&carry);
        carry.clear();
        // Unless this chunk begins the file, its first line may be a fragment
        // of one that began in the chunk before; hold it back.
        let body_from = if start > 0 {
            match buf.iter().position(|b| *b == b'\n') {
                Some(i) => {
                    if i <= MAX_LINE {
                        carry = buf[..i].to_vec();
                    }
                    i + 1
                }
                None => {
                    if buf.len() <= MAX_LINE {
                        carry = std::mem::take(&mut buf);
                    }
                    buf.len()
                }
            }
        } else {
            0
        };
        for line in buf[body_from.min(buf.len())..].split(|b| *b == b'\n').rev() {
            if let Some(msg) = user_prompt_in_line(line) {
                return Ok(collapse_preview(&msg));
            }
        }
        end = start;
    }
    Ok(String::new())
}

/// The text of a real user prompt if `line` is one: a `user` record that is not
/// a tool result, not from a sub-agent, and not startup or injected scaffolding.
fn user_prompt_in_line(line: &[u8]) -> Option<String> {
    // Cheap reject before parsing: nearly every line is a stream_event.
    if !contains(line, br#""type":"user""#) {
        return None;
    }
    let v: serde_json::Value = serde_json::from_slice(line).ok()?;
    if v.get("type")?.as_str()? != "user" {
        return None;
    }
    if v.get("tool_use_result").is_some() {
        return None;
    }
    if v.get("parent_tool_use_id").map_or(false, |p| !p.is_null()) {
        return None;
    }
    // Text the CLI wrote into the user turn itself, such as its compaction
    // summary (SPEC_CONTEXT_DELIVERY_2026_09_30.md §9 C3).
    if v.get("isSynthetic").and_then(|s| s.as_bool()) == Some(true) {
        return None;
    }
    // Turns the CLI adds for itself (a skill's expansion, a hook's output) are flagged the same way.
    if v.get("isMeta").and_then(|s| s.as_bool()) == Some(true) {
        return None;
    }
    let content = v.get("message")?.get("content")?;
    let text = match content {
        serde_json::Value::String(s) => s.clone(),
        serde_json::Value::Array(blocks) => {
            if blocks.iter().any(|b| b.get("type").and_then(|t| t.as_str()) == Some("tool_result")) {
                return None;
            }
            blocks
                .iter()
                .filter_map(|b| b.get("text").and_then(|t| t.as_str()))
                .collect::<Vec<_>>()
                .join("\n")
        }
        _ => return None,
    };
    own_text(&text).map(str::to_string)
}

/// The tags the CLI and the harness wrap their own notes in, inside a user turn.
const WRAPPER_TAGS: &[&str] = &[
    "system-reminder",
    "command-name",
    "command-message",
    "command-args",
    "local-command-stdout",
    "local-command-stderr",
    "local-command-caveat",
    "task-notification",
    "bash-input",
    "bash-stdout",
    "bash-stderr",
    "user-prompt-submit-hook",
];

/// `text` with the wrapper blocks at its start taken off. `None` when a block opens and never closes.
fn after_wrapper_blocks(text: &str) -> Option<&str> {
    let mut rest = text.trim_start();
    loop {
        let opened = WRAPPER_TAGS
            .iter()
            .find(|tag| rest.strip_prefix('<').and_then(|r| r.strip_prefix(**tag)).is_some_and(|r| r.starts_with('>')));
        let Some(tag) = opened else {
            return Some(rest);
        };
        let close = format!("</{tag}>");
        let end = rest.find(&close)?;
        rest = rest[end + close.len()..].trim_start();
    }
}

/// What the person wrote in a user turn, or `None` when the turn is only scaffolding. A turn that starts with
/// wrapper blocks and goes on with the person's words (a quoted task notification, then a question) keeps the
/// words: only a turn that is nothing but wrapper blocks is the harness's own, as the agent pane reads it
/// (`frontend/app/agent-model/cli-wrappers.ts`).
fn own_text(text: &str) -> Option<&str> {
    let rest = crate::backend::reactive::sanitize::strip_user_mark(after_wrapper_blocks(text)?.trim()).trim();
    (!rest.is_empty() && !is_scaffolding(rest)).then_some(rest)
}

/// Text the harness puts in the user turn that the user did not type, known by how it starts. A tag here is one
/// `after_wrapper_blocks` left in place: a block that never closes, or a variant of a tag it does not know.
fn is_scaffolding(text: &str) -> bool {
    const PREFIXES: &[&str] = &[
        "# Session Context",
        "[JEKT:",
        "[BROADCAST:",
        "[AgentMux]",
        "<system-reminder>",
        "<command-name>",
        "<command-message>",
        "<local-command",
        // The CLI's own notes in the user turn: a background task's end, a shell command's input and output, a hook.
        "<task-notification>",
        "<bash-input>",
        "<bash-stdout>",
        "<bash-stderr>",
        "<user-prompt-submit-hook>",
        "Caveat:",
        "[Request interrupted",
        // Claude Code's compaction summary, when the frame isn't flagged.
        "This session is being continued from a previous conversation",
    ];
    PREFIXES.iter().any(|p| text.starts_with(p))
}

fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    haystack.windows(needle.len()).any(|w| w == needle)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::storage::filestore::{FileMeta, FileOpts};
    use std::collections::HashMap as Map;

    fn put(fs: &FileStore, zone: &str, body: &[u8]) {
        let meta: FileMeta = Map::new();
        fs.make_file(zone, OUTPUT_FILE, meta, FileOpts::default()).unwrap();
        fs.write_file(zone, OUTPUT_FILE, body).unwrap();
    }

    fn user(text: &str) -> String {
        serde_json::json!({"type":"user","message":{"role":"user","content":text}}).to_string()
    }

    fn delta() -> String {
        r#"{"type":"stream_event","event":{"type":"content_block_delta"}}"#.to_string()
    }

    fn read(fs: &FileStore, id: &str) -> HistoryRead {
        read_agent_history(fs, id)
    }

    #[test]
    fn no_zone_is_no_transcript_and_a_bad_id_is_too() {
        let fs = FileStore::open_in_memory().unwrap();
        assert_eq!(read(&fs, "agent-1"), HistoryRead::NoTranscript);
        assert_eq!(read(&fs, "../evil"), HistoryRead::NoTranscript);
    }

    #[test]
    fn finds_the_newest_real_prompt_and_skips_tool_results_and_scaffolding() {
        let fs = FileStore::open_in_memory().unwrap();
        let body = [
            user("# Session Context\nboilerplate"),
            user("first real question"),
            delta(),
            user("fix the login race"),
            r#"{"type":"user","tool_use_result":{},"message":{"role":"user","content":[{"type":"tool_result","content":"x"}]}}"#.to_string(),
            r#"{"type":"user","parent_tool_use_id":"toolu_1","message":{"role":"user","content":"sub-agent prompt"}}"#.to_string(),
            user("[JEKT:FROM=someone TIER=coord]\nbody"),
            user("<task-notification>\n<task-id>b1</task-id>\n<status>completed</status>\n</task-notification>"),
            user("<bash-input>ls</bash-input>"),
            r#"{"type":"user","isMeta":true,"message":{"role":"user","content":"Base directory for this skill: /x"}}"#.to_string(),
            delta(),
        ]
        .join("\n");
        put(&fs, "agent:agent-1:current", body.as_bytes());
        match read(&fs, "agent-1") {
            HistoryRead::Transcript(h) => assert_eq!(h.last_user_message, "fix the login race"),
            other => panic!("expected a transcript, got {other:?}"),
        }
    }

    #[test]
    fn keeps_the_persons_words_after_wrapper_blocks_and_skips_a_turn_that_is_only_blocks() {
        let note = "<task-notification>\n<task-id>b1</task-id>\n<status>failed</status>\n</task-notification>";
        // What the person wrote after the blocks is the prompt; the blocks are not part of it.
        for (turn, want) in [
            (format!("{note}\n\nWhy did this fail?"), "Why did this fail?"),
            (format!("{note}\n<bash-stdout>boom</bash-stdout>\nAnd this output?"), "And this output?"),
            ("<system-reminder>be brief</system-reminder>\nSummarise the diff".to_string(), "Summarise the diff"),
            ("<user-prompt-submit-hook>ok</user-prompt-submit-hook> ship it".to_string(), "ship it"),
        ] {
            assert_eq!(own_text(&turn), Some(want), "{turn}");
        }
        // Only blocks, a block that never closes, and blocks followed by more scaffolding are still not a prompt.
        for turn in [
            note.to_string(),
            format!("{note}\n<bash-input>ls</bash-input>"),
            "<command-name>/compact</command-name>\n<command-message>compact</command-message>\n<command-args></command-args>".to_string(),
            "<task-notification>\n<status>completed</status>\nWhy did this fail?".to_string(),
            "<local-command-stdout>done</local-command-stdout>\n[AgentMux] moved to another account".to_string(),
            "<local-command-other>x".to_string(),
            "   ".to_string(),
        ] {
            assert_eq!(own_text(&turn), None, "{turn}");
        }
        // A tag in the middle of a message is the person's own text, whole.
        assert_eq!(own_text("what does <system-reminder> mean?"), Some("what does <system-reminder> mean?"));
        // A tag that only starts like a wrapper's is not one.
        assert_eq!(own_text("<bash-inputs> is not a tag"), Some("<bash-inputs> is not a tag"));

        // Through the reader: the newest turn is a quoted notification with a question after it.
        let fs = FileStore::open_in_memory().unwrap();
        let body = [user("an older question"), user(&format!("{note}\n\nWhy did this fail?")), user(note)].join("\n");
        put(&fs, "agent:agent-1:current", body.as_bytes());
        match read(&fs, "agent-1") {
            HistoryRead::Transcript(h) => assert_eq!(h.last_user_message, "Why did this fail?"),
            other => panic!("expected a transcript, got {other:?}"),
        }
    }

    #[test]
    fn skips_the_compaction_summary_the_cli_writes_into_the_user_turn() {
        // As a live /compact left it (SPEC_CONTEXT_DELIVERY_2026_09_30.md §9 C3):
        // the summary flagged, then the same text unflagged, then the command's output.
        let summary = "This session is being continued from a previous conversation that ran out of context.";
        let fs = FileStore::open_in_memory().unwrap();
        let body = [
            user("fix the login race"),
            serde_json::json!({"type":"user","isSynthetic":true,"message":{"role":"user","content":summary}}).to_string(),
            user(summary),
            user("<local-command-stdout>Compacted</local-command-stdout>"),
        ]
        .join("\n");
        put(&fs, "agent:agent-1:current", body.as_bytes());
        match read(&fs, "agent-1") {
            HistoryRead::Transcript(h) => assert_eq!(h.last_user_message, "fix the login race"),
            other => panic!("expected a transcript, got {other:?}"),
        }
    }

    #[test]
    fn reads_a_prompt_given_as_text_blocks() {
        let fs = FileStore::open_in_memory().unwrap();
        let body = serde_json::json!({"type":"user","message":{"role":"user","content":[
            {"type":"text","text":"line one"},{"type":"text","text":"line two"}]}})
        .to_string();
        put(&fs, "agent:agent-2:current", body.as_bytes());
        match read(&fs, "agent-2") {
            HistoryRead::Transcript(h) => assert_eq!(h.last_user_message, "line one line two"),
            other => panic!("expected a transcript, got {other:?}"),
        }
    }

    #[test]
    fn a_transcript_with_no_prompt_is_still_a_transcript() {
        let fs = FileStore::open_in_memory().unwrap();
        put(&fs, "agent:agent-3:current", delta().as_bytes());
        match read(&fs, "agent-3") {
            HistoryRead::Transcript(h) => assert_eq!(h.last_user_message, ""),
            other => panic!("expected a transcript, got {other:?}"),
        }
    }

    #[test]
    fn an_archived_only_agent_reads_its_newest_archive() {
        let fs = FileStore::open_in_memory().unwrap();
        put(&fs, "agent:agent-4:archive:1000", user("old question").as_bytes());
        put(&fs, "agent:agent-4:archive:2000", user("newer question").as_bytes());
        match read(&fs, "agent-4") {
            HistoryRead::Transcript(h) => assert_eq!(h.last_user_message, "newer question"),
            other => panic!("expected a transcript, got {other:?}"),
        }
    }

    #[test]
    fn an_empty_current_zone_falls_through_to_the_archive() {
        let fs = FileStore::open_in_memory().unwrap();
        put(&fs, "agent:agent-5:current", b"");
        put(&fs, "agent:agent-5:archive:5", user("before the archive").as_bytes());
        match read(&fs, "agent-5") {
            HistoryRead::Transcript(h) => assert_eq!(h.last_user_message, "before the archive"),
            other => panic!("expected a transcript, got {other:?}"),
        }
    }

    /// The point of the tail read: a transcript far larger than the scan cap is
    /// answered from its end without reading the rest, and a prompt buried
    /// deeper than the cap is reported as "none recent", not searched for.
    #[test]
    fn only_the_tail_is_read_and_a_prompt_beyond_the_cap_is_not_found() {
        let fs = FileStore::open_in_memory_with_cap(64 * 1024 * 1024).unwrap();
        let filler = format!("{}\n", delta());
        let mut body = Vec::new();
        body.extend_from_slice(user("buried far back").as_bytes());
        body.push(b'\n');
        while (body.len() as i64) < MAX_SCAN + 3 * CHUNK {
            body.extend_from_slice(filler.as_bytes());
        }
        put(&fs, "agent:agent-6:current", &body);
        match read(&fs, "agent-6") {
            HistoryRead::Transcript(h) => assert_eq!(h.last_user_message, ""),
            other => panic!("expected a transcript, got {other:?}"),
        }
        // A recent prompt at the very end of the same file is found.
        let mut body2 = body.clone();
        body2.extend_from_slice(user("asked just now").as_bytes());
        put(&fs, "agent:agent-7:current", &body2);
        match read(&fs, "agent-7") {
            HistoryRead::Transcript(h) => assert_eq!(h.last_user_message, "asked just now"),
            other => panic!("expected a transcript, got {other:?}"),
        }
    }

    /// One filler line of exactly `n` bytes, newline included.
    fn filler_of(n: usize) -> Vec<u8> {
        let head = br#"{"type":"stream_event","p":""#;
        let tail = b"\"}\n";
        let mut v = head.to_vec();
        v.extend(std::iter::repeat(b'x').take(n - head.len() - tail.len()));
        v.extend_from_slice(tail);
        v
    }

    /// A prompt line that straddles a chunk boundary is reassembled, not lost.
    #[test]
    fn a_prompt_straddling_a_chunk_boundary_is_found() {
        let fs = FileStore::open_in_memory_with_cap(64 * 1024 * 1024).unwrap();
        let prompt = user("split across two chunks");
        let mut body = Vec::new();
        body.extend(filler_of(CHUNK as usize));
        body.extend_from_slice(prompt.as_bytes());
        body.push(b'\n');
        // The last chunk starts CHUNK bytes from the end, so this much after the
        // prompt puts that boundary 20 bytes into the prompt's own line.
        let after = CHUNK as usize - 20;
        body.extend(filler_of(after));
        put(&fs, "agent:agent-8:current", &body);
        match read(&fs, "agent-8") {
            HistoryRead::Transcript(h) => assert_eq!(h.last_user_message, "split across two chunks"),
            other => panic!("expected a transcript, got {other:?}"),
        }
    }

    /// Manual check against a real transcript store (read-only): times a cold
    /// read of every agent in it.
    /// `AGENTMUX_HISTORY_REAL_STORE=<path to filestore.db> cargo test -p agentmux-srv-core --lib -- --ignored --nocapture history_real_store`
    #[test]
    #[ignore]
    fn history_real_store_timing() {
        let Ok(path) = std::env::var("AGENTMUX_HISTORY_REAL_STORE") else { return };
        let fs = FileStore::open_read_only(std::path::Path::new(&path)).unwrap();
        let ids: Vec<String> = fs
            .zone_ids_with_prefix("agent:")
            .unwrap()
            .into_iter()
            .filter_map(|z| z.strip_suffix(":current").and_then(|z| z.strip_prefix("agent:")).map(String::from))
            .collect();
        let t = std::time::Instant::now();
        let (mut found, mut empty, mut none, mut failed) = (0, 0, 0, 0);
        for id in &ids {
            match read_agent_history(&fs, id) {
                HistoryRead::Transcript(h) if h.last_user_message.is_empty() => empty += 1,
                HistoryRead::Transcript(_) => found += 1,
                HistoryRead::NoTranscript => none += 1,
                HistoryRead::Failed | HistoryRead::Damaged => failed += 1,
            }
        }
        println!("{} agents: {found} with a prompt, {empty} without, {none} no transcript, {failed} failed, cold in {:?}", ids.len(), t.elapsed());
        let t = std::time::Instant::now();
        for id in &ids {
            let _ = read_agent_history(&fs, id);
        }
        println!("warm in {:?}", t.elapsed());
    }

    #[test]
    fn a_changed_transcript_is_read_again() {
        let fs = FileStore::open_in_memory().unwrap();
        put(&fs, "agent:agent-9:current", user("one").as_bytes());
        let first = read(&fs, "agent-9");
        fs.append_data("agent:agent-9:current", OUTPUT_FILE, format!("\n{}", user("two")).as_bytes())
            .unwrap();
        let second = read(&fs, "agent-9");
        assert_ne!(first, second);
        match second {
            HistoryRead::Transcript(h) => assert_eq!(h.last_user_message, "two"),
            other => panic!("expected a transcript, got {other:?}"),
        }
    }

    #[test]
    fn a_corrupt_shared_zone_is_damaged_and_the_blocks_own_copy_answers() {
        use crate::backend::transcript::damage::{self, test_support};
        let id = "agent-hist-corrupt-1";
        let zone = agent_current_zone(id);
        let shared = FileStore::open_in_memory().unwrap();
        put(&shared, &zone, format!("{}
{}
", user("asked first"), delta()).as_bytes());
        // The shared store was damaged after its zone was listed: the tail read finds out.
        test_support::corrupt_behind_the_cache(&shared);
        let _guard = test_support::register(&shared);
        assert_eq!(read(&shared, id), HistoryRead::Damaged);
        assert!(damage::is_damaged(&zone), "the failed tail read is the incident");
        // A second look does not read the damaged zone again.
        assert_eq!(read(&shared, id), HistoryRead::Damaged);

        // This channel's copy, kept under the pane's block id, says what the agent was asked.
        let own = FileStore::open_in_memory().unwrap();
        put(&own, "blk-hist-corrupt-1", format!("{}
{}
", user("asked first"), delta()).as_bytes());
        match read_block_history(&own, "blk-hist-corrupt-1") {
            HistoryRead::Transcript(h) => assert_eq!(h.last_user_message, "asked first"),
            other => panic!("{other:?}"),
        }
        assert_eq!(read_block_history(&own, "blk-none"), HistoryRead::NoTranscript);
    }

    #[test]
    fn a_zone_lookup_that_hits_corruption_is_damaged_not_failed() {
        use crate::backend::transcript::damage::{self, test_support};
        let id = "agent-hist-corrupt-2";
        let shared = FileStore::open_in_memory().unwrap();
        test_support::corrupt(&shared);
        assert_eq!(read(&shared, id), HistoryRead::Damaged);
        assert!(damage::is_damaged(&agent_current_zone(id)));
    }

    #[test]
    fn a_read_error_that_is_not_corruption_stays_failed() {
        let id = "agent-hist-plain-failure-1";
        let shared = FileStore::open_in_memory().unwrap();
        shared.conn().lock().unwrap().execute_batch("DROP TABLE db_wave_file;").unwrap();
        assert_eq!(read(&shared, id), HistoryRead::Failed);
        assert!(!crate::backend::transcript::damage::is_damaged(&agent_current_zone(id)));
    }
}
