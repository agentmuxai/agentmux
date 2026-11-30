// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What a conversation's history is made of: how many bytes are the person's and the agent's messages,
//! jekts, thinking, tool calls and tool results
//! (`SPEC_CONVERSATION_HISTORY_ONE_TOTAL_AND_COMPRESSION_AT_THE_BOUNDARY_2026_11_30.md` section 3).
//!
//! The panel breaks its one total into these kinds. Counting them by decoding the history on every
//! request would read gigabytes, so each zone keeps a small sidecar, [`SIDECAR`]: for each line-oriented
//! file (the transcript, the provider's copy, the session files imported whole) the logical bytes
//! of each kind up to a byte offset, with a fingerprint of the bytes just before that offset. The
//! owner srv moves the offsets forward a budget at a time ([`step`]), so a file is read once and
//! afterwards only what was appended since. A file that was rewritten (its fingerprint no longer
//! matches, or it is shorter than the offset) is counted again from its start.
//!
//! Counted in logical bytes, exactly. The panel applies each kind's share to the stored total
//! (`history_usage.rs`), so the numbers it shows are about, not exact: kinds compress differently.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::backend::storage::filestore::FileStore;

/// The per-zone file the counts are kept in.
pub const SIDECAR: &str = "output.kinds";

/// Bytes read and decoded per window while counting.
const WINDOW: i64 = 1 << 20;
/// How many bytes before the offset make the fingerprint.
const FINGERPRINT_BYTES: i64 = 64;
/// A line this long is counted as `other` without decoding it, so a runaway line cannot hold memory.
const MAX_LINE_BYTES: usize = 64 << 20;
/// Bytes a pass counts at most (the owner's loop runs it again every few seconds while work is left).
pub const STEP_BYTES: i64 = 32 << 20;

/// What a line of a conversation is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// What a person and the agent said to each other.
    Messages,
    /// Messages another agent, a service, a schedule or AgentMux itself sent.
    Jekts,
    Thinking,
    ToolCalls,
    ToolResults,
    /// Everything else: system lines, results, rate limits, command lifecycle, fragments.
    Other,
}

/// The kinds in the order the panel lists them, with the key each goes by on the wire.
pub const KINDS: [(Kind, &str); 6] = [
    (Kind::Messages, "messages"),
    (Kind::Jekts, "jekts"),
    (Kind::Thinking, "thinking"),
    (Kind::ToolCalls, "tool_calls"),
    (Kind::ToolResults, "tool_results"),
    (Kind::Other, "other"),
];

/// Logical bytes per kind.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct KindBytes {
    #[serde(default)]
    pub messages: u64,
    #[serde(default)]
    pub jekts: u64,
    #[serde(default)]
    pub thinking: u64,
    #[serde(default)]
    pub tool_calls: u64,
    #[serde(default)]
    pub tool_results: u64,
    #[serde(default)]
    pub other: u64,
}

impl KindBytes {
    pub fn add(&mut self, kind: Kind, bytes: u64) {
        *self.slot(kind) += bytes;
    }

    pub fn get(&self, kind: Kind) -> u64 {
        match kind {
            Kind::Messages => self.messages,
            Kind::Jekts => self.jekts,
            Kind::Thinking => self.thinking,
            Kind::ToolCalls => self.tool_calls,
            Kind::ToolResults => self.tool_results,
            Kind::Other => self.other,
        }
    }

    fn slot(&mut self, kind: Kind) -> &mut u64 {
        match kind {
            Kind::Messages => &mut self.messages,
            Kind::Jekts => &mut self.jekts,
            Kind::Thinking => &mut self.thinking,
            Kind::ToolCalls => &mut self.tool_calls,
            Kind::ToolResults => &mut self.tool_results,
            Kind::Other => &mut self.other,
        }
    }

    pub fn sum(&self) -> u64 {
        KINDS.iter().map(|(k, _)| self.get(*k)).sum()
    }

    fn merge(&mut self, other: &KindBytes) {
        for (k, _) in KINDS {
            self.add(k, other.get(k));
        }
    }
}

#[derive(Deserialize)]
struct Line {
    #[serde(rename = "type", default)]
    kind: Option<String>,
    #[serde(default)]
    message: Option<Message>,
    #[serde(default)]
    amx: Option<Amx>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Message {
    Object {
        #[serde(default)]
        content: Option<Content>,
    },
    Other(serde::de::IgnoredAny),
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Content {
    Blocks(Vec<Block>),
    Text(String),
    Other(serde::de::IgnoredAny),
}

#[derive(Deserialize)]
struct Block {
    #[serde(rename = "type", default)]
    kind: Option<String>,
    #[serde(default)]
    text: Option<String>,
}

#[derive(Deserialize)]
struct Amx {
    #[serde(default)]
    origin: Option<Origin>,
}

#[derive(Deserialize)]
struct Origin {
    #[serde(default)]
    kind: Option<String>,
}

/// What kind of line `line` (one NDJSON record, without its newline) is. A line that is not a
/// record is `Other`.
pub fn classify(line: &[u8]) -> Kind {
    let Ok(rec) = serde_json::from_slice::<Line>(line) else { return Kind::Other };
    let blocks: &[Block] = match rec.message.as_ref() {
        Some(Message::Object { content: Some(Content::Blocks(b)) }) => b,
        _ => &[],
    };
    let has = |name: &str| blocks.iter().any(|b| b.kind.as_deref() == Some(name));
    match rec.kind.as_deref() {
        Some("assistant") => {
            if has("tool_use") {
                Kind::ToolCalls
            } else if has("thinking") || has("redacted_thinking") {
                Kind::Thinking
            } else {
                Kind::Messages
            }
        }
        Some("user") => {
            if has("tool_result") {
                return Kind::ToolResults;
            }
            let origin = rec.amx.as_ref().and_then(|a| a.origin.as_ref()).and_then(|o| o.kind.as_deref());
            let text = match rec.message.as_ref() {
                Some(Message::Object { content: Some(Content::Text(t)) }) => Some(t.as_str()),
                _ => blocks.iter().find_map(|b| b.text.as_deref()),
            };
            // A person (in the pane, or by broadcast) wrote the message unless the record says another
            // sender did. Lines from before the origin was recorded show a jekt by its marker line.
            let jekt = match origin {
                Some("user" | "broadcast") => false,
                Some(_) => true,
                None => text.is_some_and(|t| t.starts_with("[JEKT:")),
            };
            if jekt {
                Kind::Jekts
            } else {
                Kind::Messages
            }
        }
        _ => Kind::Other,
    }
}

/// Count every complete line of `bytes` into `into`; returns how many bytes that covered, which ends
/// after the last newline.
fn count_lines(bytes: &[u8], into: &mut KindBytes) -> usize {
    let mut covered = 0;
    while let Some(end) = bytes[covered..].iter().position(|&b| b == b'\n') {
        let line = &bytes[covered..covered + end];
        into.add(classify(line), end as u64 + 1);
        covered += end + 1;
    }
    covered
}

/// The counts for one file, up to `scanned`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileKinds {
    /// Bytes counted: the start of the first line not counted.
    #[serde(default)]
    pub scanned: i64,
    /// FNV-1a of the [`FINGERPRINT_BYTES`] bytes before `scanned`.
    #[serde(default)]
    pub fp: u64,
    #[serde(default, flatten)]
    pub bytes: KindBytes,
}

/// A zone's sidecar: its files' counts by name.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct ZoneKinds {
    #[serde(default)]
    files: BTreeMap<String, FileKinds>,
}

fn fnv(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf29ce484222325u64, |h, &b| (h ^ u64::from(b)).wrapping_mul(0x100000001b3))
}

/// Whether the history of `name` is counted: the transcript, the provider's copy of it, and the
/// session files imported whole from a provider. The sidecars (indexes, the compaction map) and the
/// other files are not conversation.
fn counts(name: &str) -> bool {
    name == "output" || name == "output.provider" || (name.starts_with("import/") && name.ends_with(".jsonl"))
}

fn read_zone(store: &FileStore, zone: &str) -> ZoneKinds {
    store.read_file(zone, SIDECAR).ok().flatten().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

/// The zones that hold history.
fn zones(store: &FileStore) -> Vec<String> {
    let mut all = store.zone_ids_with_prefix("agent:").unwrap_or_default();
    all.extend(store.zone_ids_with_prefix("agent-uid:").unwrap_or_default());
    all
}

/// Count `name` from where its sidecar entry stands, at most `budget` bytes. Returns the bytes read.
fn advance(store: &FileStore, zone: &str, name: &str, size: i64, entry: &mut FileKinds, budget: i64) -> i64 {
    let fingerprint = |upto: i64| -> Option<u64> {
        let from = (upto - FINGERPRINT_BYTES).max(0);
        store.read_bytes_db(zone, name, from, upto - from).ok().map(|b| fnv(&b))
    };
    if entry.scanned > size || (entry.scanned > 0 && fingerprint(entry.scanned) != Some(entry.fp)) {
        *entry = FileKinds::default();
    }
    let mut read = 0;
    let mut carry: Vec<u8> = Vec::new();
    let mut pos = entry.scanned;
    while pos < size && read < budget {
        let len = WINDOW.min(size - pos);
        let Ok(chunk) = store.read_bytes_db(zone, name, pos, len) else { break };
        pos += len;
        read += len;
        carry.extend_from_slice(&chunk);
        let covered = count_lines(&carry, &mut entry.bytes);
        entry.scanned += covered as i64;
        carry.drain(..covered);
        if carry.len() > MAX_LINE_BYTES {
            entry.bytes.add(Kind::Other, carry.len() as u64);
            entry.scanned += carry.len() as i64;
            carry.clear();
        }
    }
    if read > 0 {
        entry.fp = fingerprint(entry.scanned).unwrap_or(0);
    }
    read
}

/// What a [`step`] did.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct StepReport {
    /// Bytes of history decoded.
    pub read: i64,
    /// Every counted file is counted up to its end (but for an unfinished last line).
    pub done: bool,
}

/// Count history forward, `budget` bytes at most, a file at a time. Only the srv that owns the store
/// calls this; the sidecar is written once per zone, and only when it changed.
pub fn step(store: &FileStore, budget: i64) -> StepReport {
    let mut report = StepReport { read: 0, done: true };
    for zone in zones(store) {
        if report.read >= budget {
            // The budget ran out before the last zone: more may be left.
            report.done = false;
            break;
        }
        let Ok(files) = store.list_files(&zone) else { continue };
        let wanted: Vec<_> = files.iter().filter(|f| counts(&f.name)).collect();
        if wanted.is_empty() {
            // Nothing is counted here any more (the conversation was archived): its counts go too.
            if files.iter().any(|f| f.name == SIDECAR) {
                if let Err(e) = store.delete_files(&zone, &[SIDECAR]) {
                    tracing::warn!(zone = %zone, error = %e, "history kinds: couldn't remove the counts of a zone with nothing counted");
                }
            }
            continue;
        }
        let mut sidecar = read_zone(store, &zone);
        let mut changed = false;
        sidecar.files.retain(|name, _| {
            let keep = wanted.iter().any(|f| &f.name == name);
            changed |= !keep;
            keep
        });
        for file in wanted {
            let entry = sidecar.files.entry(file.name.clone()).or_default();
            let before = *entry;
            let room = budget - report.read;
            let read = advance(store, &zone, &file.name, file.size, entry, room);
            report.read += read;
            // The budget ended this file's count: the next step goes on (once more at most if it ended exactly at the end).
            report.done &= read < room;
            // A last line with no newline yet is read again each pass and changes nothing: no write for that.
            changed |= *entry != before;
        }
        if changed {
            match serde_json::to_vec(&sidecar) {
                Ok(json) => {
                    if let Err(e) = store.replace_file(&zone, SIDECAR, &json, &[]) {
                        tracing::warn!(zone = %zone, error = %e, "history kinds: couldn't write the counts");
                    }
                }
                Err(e) => tracing::warn!(error = %e, "history kinds: couldn't encode the counts"),
            }
        }
    }
    report
}

/// The counted bytes of every zone, by kind, and how many bytes they cover.
pub fn totals(store: &FileStore) -> KindBytes {
    let mut total = KindBytes::default();
    for zone in zones(store) {
        for entry in read_zone(store, &zone).files.values() {
            total.merge(&entry.bytes);
        }
    }
    total
}

#[cfg(test)]
#[path = "kinds_tests.rs"]
mod tests;
