// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What AgentMux's own record says about an agent's conversations.
//!
//! Every agent's provider output is mirrored into the global transcript store
//! (`~/.agentmux/shared/agents/transcripts/filestore.db`): zone
//! `agent:<id>:current`, moved to `agent:<id>:archive:<ms>` by "New
//! conversation". For a user agent `<id>` is its UID (`db_agents.id`), the same
//! in every channel and version and across account switches, so this record is
//! the one place that holds every session the agent ran — including sessions
//! whose provider transcript is gone (75 of 190 sessions across the 15 agents
//! on one host, measured 2026-09-24). A template launch writes into its
//! template's shared zone; that zone is not the agent's alone and is never read
//! here.
//!
//! Sessions come from the record, not from guessing by folder or account:
//! every line the provider writes carries its `session_id`. A line without one
//! — a message a person typed, echoed by AgentMux — belongs to the session of
//! the next line that has one, the process that received it. The record only
//! grows until it's archived, so each zone remembers how far it has been read
//! and a later search reads only what was appended.
//!
//! Claude's stream-json only: a line from a provider whose output carries no
//! `session_id` never starts a session here.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use super::adapter::{HistoryError, HistoryMessage};
use crate::backend::agent_session::{OUTPUT_FILE, OWNER_FILE, TSIDX_FILE};
use crate::backend::storage::filestore::FileStore;

/// How much of a zone is read per step.
const READ_CHUNK: i64 = 4 * 1024 * 1024;

/// A session, as the agent's record holds it.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct RecordSession {
    pub session_id: String,
    /// The working directory its `init` line reported.
    pub cwd: Option<String>,
    /// `(zone, start, end)` byte ranges of the zone's `output`, in record
    /// order. Empty for a session only the segment log knows.
    pub ranges: Vec<(String, i64, i64)>,
    /// Its lines in each zone that has any, in record order.
    pub parts: Vec<ZonePart>,
    /// Receive times of its first and last lines (unix ms); 0 = unknown.
    pub first_ms: i64,
    pub last_ms: i64,
    /// `(zone, file)` of what only the provider's own file held, imported when the session ended
    /// (`transcript::provider_end`) and the file removed.
    pub imported: Option<(String, String)>,
}

/// What one zone holds of a session: a session carries on after "New
/// conversation" when the provider keeps its id, so it can have several.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ZonePart {
    pub zone: String,
    /// Where its last lines in the zone end.
    pub end: i64,
    /// Receive times of its first and last lines in the zone (unix ms); 0 = unknown.
    pub first_ms: i64,
    pub last_ms: i64,
}

impl RecordSession {
    /// Adds a run of its lines in `zone`, received from `first` to `last`.
    fn add_run(&mut self, zone: &str, run: &Run, (first, last): (i64, i64)) {
        self.ranges.push((zone.to_string(), run.start, run.end));
        widen(&mut self.first_ms, &mut self.last_ms, first, last);
        match self.parts.last_mut().filter(|p| p.zone == zone) {
            Some(part) => {
                part.end = run.end;
                widen(&mut part.first_ms, &mut part.last_ms, first, last);
            }
            None => self.parts.push(ZonePart { zone: zone.to_string(), end: run.end, first_ms: first, last_ms: last }),
        }
    }
}

/// Widens `first_ms..=last_ms` to take in `first..=last`; 0 is unknown.
fn widen(first_ms: &mut i64, last_ms: &mut i64, first: i64, last: i64) {
    if first != 0 && (*first_ms == 0 || first < *first_ms) {
        *first_ms = first;
    }
    *last_ms = (*last_ms).max(last);
}

/// Consecutive lines of one session.
#[derive(Debug, Clone, PartialEq)]
struct Run {
    session_id: String,
    start: i64,
    end: i64,
}

/// A message read from a session, with where its line sits in the record.
#[derive(Debug, Clone)]
pub(crate) struct LocatedMessage {
    pub message: HistoryMessage,
    /// The zone the line is in.
    pub zone: String,
    /// Byte offset just past the line, so a range ending here includes it.
    pub end: u64,
}

/// Where a session's last message is in the record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct MessageRange {
    pub zone: String,
    /// Byte offset just past the last message's line.
    pub end: u64,
}

/// How far a zone has been read, and what was found.
#[derive(Debug, Default, Clone)]
struct ZoneScan {
    /// The generation of `output` that `read_to` and the runs are positions in.
    gen: Option<String>,
    /// Bytes of complete lines already read.
    read_to: i64,
    runs: Vec<Run>,
    /// Start of trailing lines no session owns yet (a typed message whose
    /// answer hasn't arrived).
    unowned_from: Option<i64>,
    cwd: HashMap<String, String>,
    /// The session the zone names as the owner of its lines that carry none ([`OWNER_FILE`]).
    owner: Option<String>,
}

/// Reads agents' records from the global transcript store. No store (a
/// test, or a srv that couldn't attach it) reads nothing.
pub(crate) struct AgentRecords {
    store: StoreSource,
    scans: Mutex<HashMap<String, ZoneScan>>,
}

enum StoreSource {
    /// The global transcript store, looked up when used: bootstrap attaches it.
    Global,
    #[cfg(any(test, feature = "test-support"))]
    Fixed(Option<Arc<FileStore>>),
}

impl AgentRecords {
    pub(crate) fn global() -> Self {
        AgentRecords { store: StoreSource::Global, scans: Mutex::new(HashMap::new()) }
    }

    #[cfg(any(test, feature = "test-support"))]
    pub(crate) fn new(store: Option<Arc<FileStore>>) -> Self {
        AgentRecords { store: StoreSource::Fixed(store), scans: Mutex::new(HashMap::new()) }
    }

    fn store(&self) -> Option<Arc<FileStore>> {
        match &self.store {
            StoreSource::Global => crate::backend::agent_session::global_transcript_store().cloned(),
            #[cfg(any(test, feature = "test-support"))]
            StoreSource::Fixed(store) => store.clone(),
        }
    }

    /// Every session in `uid`'s record — its current conversation and every
    /// archived one — plus the segment log's sessions the record doesn't
    /// have, and what couldn't be read. Newest last activity first.
    pub(crate) fn sessions_of(&self, uid: &str) -> (Vec<RecordSession>, Vec<String>) {
        let Some(store) = self.store() else {
            return (Vec::new(), Vec::new());
        };
        self.sessions_in(&store, uid)
    }

    /// [`Self::sessions_of`] over a store the caller names (the scans are kept by zone, so a caller keeps one
    /// `AgentRecords` for one store).
    pub(crate) fn sessions_in(&self, store: &FileStore, uid: &str) -> (Vec<RecordSession>, Vec<String>) {
        if !crate::backend::agent_session::is_valid_definition_id(uid) {
            return (Vec::new(), Vec::new());
        }
        let mut problems = Vec::new();
        let zones = match store.get_all_zone_ids() {
            Ok(all) => all.into_iter().filter(|z| is_agents_own_zone(z, uid)).collect::<Vec<_>>(),
            Err(e) => return (Vec::new(), vec![format!("agent record: listing zones failed: {e}")]),
        };

        let mut by_id: HashMap<String, RecordSession> = HashMap::new();
        let mut order: Vec<String> = Vec::new();
        for zone in &zones {
            // A zone found corrupt is left out, and said so: the rest of the record is still read.
            if crate::backend::transcript::damage::is_damaged(zone) {
                problems.push(format!("agent record {zone}: left out, the shared zone is damaged"));
                continue;
            }
            let scan = {
                let mut scans = self.scans.lock().unwrap_or_else(|p| p.into_inner());
                let scan = scans.entry(zone.clone()).or_default();
                if let Err(e) = scan_zone(store, zone, scan) {
                    // The record's store is the shared one, so its corruption is the shared zone's.
                    crate::backend::transcript::damage::note_corrupt_text(zone, "agent record", &e);
                    problems.push(format!("agent record {zone}: {e}"));
                }
                scan.clone()
            };
            // Trailing unowned lines stay unassigned until their answer
            // arrives, except in a finished (archived) zone, where nothing
            // will: they belong to its last session.
            let mut runs = scan.runs.clone();
            if let (Some(from), Some(last)) = (scan.unowned_from, runs.last_mut()) {
                if zone.contains(":archive:") {
                    last.end = last.end.max(scan.read_to.max(from));
                }
            }
            let stamps = zone_stamps(store, zone, &runs);
            for (i, run) in runs.iter().enumerate() {
                let session = by_id.entry(run.session_id.clone()).or_insert_with(|| {
                    order.push(run.session_id.clone());
                    RecordSession {
                        session_id: run.session_id.clone(),
                        cwd: scan.cwd.get(&run.session_id).cloned(),
                        ranges: Vec::new(),
                        parts: Vec::new(),
                        first_ms: 0,
                        last_ms: 0,
                        imported: None,
                    }
                });
                session.add_run(zone, run, stamps.get(i).copied().unwrap_or((0, 0)));
                if session.cwd.is_none() {
                    session.cwd = scan.cwd.get(&run.session_id).cloned();
                }
            }
        }

        // The segment log (#3676) names every session a spawn ran since it
        // shipped, even one whose output never reached the record.
        let mut whole = std::collections::HashSet::new();
        for segment in crate::backend::continuity_segments::segments(store, uid) {
            let Some(sid) = segment.start.provider_session_id else { continue };
            if crate::backend::provider_sessions::imports_whole(&segment.start.provider) {
                whole.insert(sid.clone());
            }
            by_id.entry(sid.clone()).or_insert_with(|| {
                order.push(sid.clone());
                RecordSession {
                    session_id: sid,
                    cwd: Some(segment.start.cwd).filter(|c| !c.is_empty()),
                    ranges: Vec::new(),
                    parts: Vec::new(),
                    first_ms: segment.start.started_at_ms,
                    last_ms: segment.ended_at_ms.unwrap_or(segment.start.started_at_ms),
                    imported: None,
                }
            });
        }

        let position: HashMap<&str, usize> = order.iter().enumerate().map(|(i, id)| (id.as_str(), i)).collect();
        let mut sessions: Vec<RecordSession> = by_id.into_values().collect();
        if let Some(provider) = crate::backend::provider_sessions::provider_zone(uid) {
            for session in sessions.iter_mut().filter(|s| !whole.contains(&s.session_id)) {
                let sid = &session.session_id;
                let file = crate::backend::transcript::provider_end::import_name(sid, &format!("{sid}.jsonl"));
                if matches!(store.stat(&provider, &file), Ok(Some(_))) {
                    session.imported = Some((provider.clone(), file));
                }
            }
        }
        sessions.sort_by(|a, b| {
            b.last_ms
                .cmp(&a.last_ms)
                .then(position[b.session_id.as_str()].cmp(&position[a.session_id.as_str()]))
        });
        (sessions, problems)
    }

    /// The harnesses (provider ids) the segment log names for `uid` within a time window, each once.
    pub(crate) fn harnesses_of(&self, uid: &str, since_ms: Option<i64>, until_ms: Option<i64>) -> std::collections::BTreeSet<String> {
        let Some(store) = self.store() else {
            return Default::default();
        };
        crate::backend::continuity_segments::segments(&store, uid)
            .into_iter()
            // One with no end recorded may have run on.
            .filter(|s| since_ms.is_none_or(|since| s.ended_at_ms.is_none_or(|ended| ended >= since)))
            .filter(|s| until_ms.is_none_or(|until| s.start.started_at_ms <= until))
            .map(|s| s.start.provider)
            .collect()
    }

    /// A session's messages, from the record, with the receive time of each
    /// line; and how many of its records couldn't be read.
    pub(crate) fn read(&self, session: &RecordSession) -> Result<(Vec<HistoryMessage>, u32), HistoryError> {
        self.read_located(session).map(|(messages, skipped)| {
            (messages.into_iter().map(|m| m.message).collect(), skipped)
        })
    }

    /// Where message positions `first_pos..=last_pos` of the session `session_id` end in the record:
    /// the zone holding the last message and the byte just past its line, which is what the Agent
    /// History view opens up to. The positions are indexes in the same message list [`Self::read`]
    /// returns, so a tool result or an unreadable record line never shifts them.
    /// `None` for an unknown session, a reversed range, or either position past the session's
    /// last message.
    pub(crate) fn locate_messages(
        &self,
        uid: &str,
        session_id: &str,
        first_pos: u32,
        last_pos: u32,
    ) -> Result<Option<MessageRange>, HistoryError> {
        if last_pos < first_pos {
            return Ok(None);
        }
        let (sessions, _) = self.sessions_of(uid);
        let Some(session) = sessions.iter().find(|s| s.session_id == session_id) else {
            return Ok(None);
        };
        // The same list, in the same order, that gave the entry its positions.
        let (messages, _) = self.read_located(session)?;
        let (Some(_), Some(last)) = (messages.get(first_pos as usize), messages.get(last_pos as usize)) else {
            return Ok(None);
        };
        if last.zone.is_empty() {
            return Ok(None);
        }
        Ok(Some(MessageRange {
            zone: last.zone.clone(),
            end: last.end,
        }))
    }

    /// Every message of a session in record order, with its line's byte range.
    /// Message positions are indexes in this list, the same ones `read` returns.
    fn read_located(&self, session: &RecordSession) -> Result<(Vec<LocatedMessage>, u32), HistoryError> {
        let Some(store) = self.store() else {
            return Err(HistoryError::Other("AgentMux's transcript store isn't available".into()));
        };
        let store = &*store;
        let mut messages = Vec::new();
        let mut skipped = 0u32;
        for (zone, start, end) in &session.ranges {
            let mut offsets: Vec<u64> = Vec::new();
            let mut zone_messages: Vec<LocatedMessage> = Vec::new();
            let owner = crate::backend::transcript::origin_sig::owner_of_zone(zone);
            for_each_line(store, zone, *start, *end, |line, offset| {
                if line.iter().all(u8::is_ascii_whitespace) || is_stream_event(line) {
                    return;
                }
                // Through the signature check first: an `amx` that does not verify is dropped, so what
                // is read below as a message's origin is srv's own.
                let vetted = crate::backend::transcript::origin_sig::vet_line(owner, line);
                let Ok(entry) = serde_json::from_slice::<serde_json::Value>(&crate::backend::transcript::withhold::lines(&vetted)) else {
                    skipped += 1;
                    return;
                };
                if entry.get("session_id").and_then(|v| v.as_str()).is_some_and(|sid| sid != session.session_id) {
                    return;
                }
                if let Some(mut message) = super::claude_adapter::message_from_entry(&entry, 0) {
                    message.origin = verified_origin(&entry);
                    offsets.push(offset as u64);
                    zone_messages.push(LocatedMessage {
                        message,
                        zone: zone.clone(),
                        end: (offset + line.len() as i64 + 1).max(0) as u64,
                    });
                }
            })
            .map_err(|e| HistoryError::Other(format!("agent record {zone}: {e}")))?;
            if let Some(stamps) = line_stamps(store, zone, &offsets) {
                for (located, ms) in zone_messages.iter_mut().zip(stamps) {
                    located.message.timestamp = ms;
                }
            }
            messages.extend(zone_messages);
        }
        if let Some((zone, file)) = &session.imported {
            skipped += add_imported(store, zone, file, &mut messages)?;
        }
        Ok((messages, skipped))
    }
}

/// Adds what the record lacks of a session (a turn cut off by a crash or a full disk), from what was imported when
/// it ended: each message goes before the first later one. It has no line of its own in the record, so it takes the
/// place of the message before it. Returns how many imported lines couldn't be read.
fn add_imported(store: &FileStore, zone: &str, file: &str, messages: &mut Vec<LocatedMessage>) -> Result<u32, HistoryError> {
    let bytes = store.read_file(zone, file).map_err(|e| HistoryError::Other(format!("agent record {zone}: {e}")))?;
    let mut skipped = 0;
    for line in bytes.unwrap_or_default().split(|b| *b == b'\n').filter(|l| !l.iter().all(u8::is_ascii_whitespace)) {
        let Ok(entry) = serde_json::from_slice::<serde_json::Value>(&crate::backend::transcript::withhold::lines(line)) else {
            skipped += 1;
            continue;
        };
        let written = entry.get("timestamp").and_then(|v| v.as_str()).and_then(|t| chrono::DateTime::parse_from_rfc3339(t).ok());
        let at = written.map_or(0, |t| t.timestamp_millis());
        let Some(message) = super::claude_adapter::message_from_entry(&entry, at) else { continue };
        let later = messages.iter().position(|m| at != 0 && m.message.timestamp > at);
        let before = later.unwrap_or(messages.len());
        let (zone, end) = messages[..before].last().map(|m| (m.zone.clone(), m.end)).unwrap_or_default();
        messages.insert(before, LocatedMessage { message, zone, end });
    }
    Ok(skipped)
}

/// The origin kind of a record that [`vet_line`](crate::backend::transcript::origin_sig::vet_line) let
/// through with its `amx` (so it verified); `None` when it has none or names a kind this build does not know.
fn verified_origin(entry: &serde_json::Value) -> Option<crate::backend::blockcontroller::health::TriggerKind> {
    let amx = entry.get("amx")?;
    if amx.get("verified") != Some(&serde_json::Value::Bool(true)) {
        return None;
    }
    serde_json::from_value(amx.pointer("/origin/kind")?.clone()).ok()
}

/// `agent:<uid>:current` and `agent:<uid>:archive:<ms>` — never another id's
/// zone, and never a template's shared one (its key isn't this UID).
fn is_agents_own_zone(zone: &str, uid: &str) -> bool {
    let Some(rest) = zone.strip_prefix("agent:").and_then(|z| z.strip_prefix(uid)) else {
        return false;
    };
    rest == ":current" || rest.strip_prefix(":archive:").is_some_and(|ms| !ms.is_empty() && ms.bytes().all(|b| b.is_ascii_digit()))
}

/// Streaming deltas: most of the record's bytes, and never a message.
fn is_stream_event(line: &[u8]) -> bool {
    memchr::memmem::find(line.get(..48).unwrap_or(line), b"\"stream_event\"").is_some()
}

/// The session a line belongs to, if it names one. A streaming delta's shape
/// is fixed and its payload holds only escaped strings, so its last
/// `"session_id":"` key is the line's own; anything else is parsed.
pub(crate) fn line_session_id(line: &[u8]) -> Option<String> {
    if is_stream_event(line) {
        const KEY: &[u8] = b"\"session_id\":\"";
        let at = memchr::memmem::rfind(line, KEY)? + KEY.len();
        let len = memchr::memchr(b'"', &line[at..])?;
        return String::from_utf8(line[at..at + len].to_vec()).ok().filter(|s| !s.is_empty());
    }
    // Only the top-level key: the rest of the line is skipped, not built.
    #[derive(serde::Deserialize)]
    struct Top {
        #[serde(default)]
        session_id: Option<String>,
    }
    serde_json::from_slice::<Top>(line).ok()?.session_id.filter(|s| !s.is_empty())
}

/// The working directory an `init` line reports.
fn init_cwd(line: &[u8]) -> Option<String> {
    // `init` is a small system line whose subtype comes first.
    if memchr::memmem::find(line.get(..96).unwrap_or(line), b"\"subtype\":\"init\"").is_none() {
        return None;
    }
    let entry: serde_json::Value = serde_json::from_slice(line).ok()?;
    (entry.get("subtype").and_then(|v| v.as_str()) == Some("init"))
        .then(|| entry.get("cwd").and_then(|v| v.as_str()).map(str::to_string))
        .flatten()
}

fn scan_line(scan: &mut ZoneScan, line: &[u8], start: i64, end: i64) {
    if line.iter().all(u8::is_ascii_whitespace) {
        return;
    }
    let Some(sid) = line_session_id(line).or_else(|| scan.owner.clone()) else {
        scan.unowned_from.get_or_insert(start);
        return;
    };
    let from = scan.unowned_from.take().unwrap_or(start);
    match scan.runs.last_mut() {
        Some(run) if run.session_id == sid && run.end == from => run.end = end,
        _ => scan.runs.push(Run { session_id: sid.clone(), start: from, end }),
    }
    if let Some(cwd) = init_cwd(line) {
        scan.cwd.entry(sid).or_insert(cwd);
    }
}

/// The session an archive of recovered lines says its lines without a session id belong to.
fn owner_of(store: &FileStore, zone: &str) -> Option<String> {
    let bytes = store.read_file(zone, OWNER_FILE).ok()??;
    String::from_utf8(bytes).ok().map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
}

/// Read what was appended to `zone` since the last scan. A zone smaller than
/// what was read (archived and started over) is read again from the start.
fn scan_zone(store: &FileStore, zone: &str, scan: &mut ZoneScan) -> Result<(), String> {
    let size = match store.stat(zone, OUTPUT_FILE).map_err(|e| e.to_string())? {
        Some(file) => file.size,
        None => {
            *scan = ZoneScan::default();
            return Ok(());
        }
    };
    // A file that was swapped for its compact form is another file under the same name: its bytes and
    // lines moved, so what was read of the old one says nothing about it. (The same file, only
    // appended to, keeps its generation.)
    let gen = store.line_state(zone, OUTPUT_FILE).map_err(|e| e.to_string())?.and_then(|s| s.counted).map(|c| c.gen);
    if size < scan.read_to || (gen.is_some() && scan.gen.is_some() && gen != scan.gen) {
        *scan = ZoneScan::default();
    }
    if gen.is_some() {
        scan.gen = gen;
    }
    let from = scan.read_to;
    if from == 0 {
        scan.owner = owner_of(store, zone);
    }
    let mut last_complete = from;
    for_each_line(store, zone, from, size, |line, offset| {
        let end = offset + line.len() as i64 + 1;
        scan_line(scan, line, offset, end);
        last_complete = end;
    })?;
    scan.read_to = last_complete;
    Ok(())
}

/// Call `f(line, offset)` for every complete (newline-terminated) line of the
/// zone's `output` in `[start, end)`. A trailing unterminated line is left for
/// the next read — it's an append in progress.
fn for_each_line(
    store: &FileStore,
    zone: &str,
    start: i64,
    end: i64,
    mut f: impl FnMut(&[u8], i64),
) -> Result<(), String> {
    let mut pos = start;
    let mut carry: Vec<u8> = Vec::new();
    let mut carry_at = start;
    while pos < end {
        let (_, data) = store
            .read_at(zone, OUTPUT_FILE, pos, READ_CHUNK.min(end - pos))
            .map_err(|e| e.to_string())?;
        if data.is_empty() {
            break;
        }
        pos += data.len() as i64;
        carry.extend_from_slice(&data);
        let mut line_start = 0usize;
        while let Some(nl) = memchr::memchr(b'\n', &carry[line_start..]) {
            f(&carry[line_start..line_start + nl], carry_at + line_start as i64);
            line_start += nl + 1;
        }
        carry.drain(..line_start);
        carry_at += line_start as i64;
    }
    Ok(())
}

/// Receive times for line offsets from the zone's `output.tsidx`; `None` if
/// the zone has none.
fn line_stamps(store: &FileStore, zone: &str, offsets: &[u64]) -> Option<Vec<i64>> {
    let size = store.stat(zone, TSIDX_FILE).ok()??.size;
    let read = |off: i64, len: i64| store.read_at(zone, TSIDX_FILE, off, len).map(|(_, data)| Some(data));
    crate::backend::blockcontroller::shell::stamps::stamps_for(&read, size, offsets).ok()?
}

/// `(first, last)` receive time for each run: its first line and the line
/// holding its last byte.
fn zone_stamps(store: &FileStore, zone: &str, runs: &[Run]) -> Vec<(i64, i64)> {
    let mut points: Vec<u64> = runs
        .iter()
        .flat_map(|r| [r.start as u64, (r.end - 1).max(r.start) as u64])
        .collect();
    let original = points.clone();
    points.sort_unstable();
    points.dedup();
    let Some(stamps) = line_stamps(store, zone, &points) else {
        return vec![(0, 0); runs.len()];
    };
    let at: HashMap<u64, i64> = points.into_iter().zip(stamps).collect();
    original.chunks(2).map(|p| (at[&p[0]], at[&p[1]])).collect()
}

/// Record lines and zones for tests here and in the search tests.
#[cfg(test)]
pub(crate) mod fixtures {
    use super::*;
    use crate::backend::storage::filestore::{FileMeta, FileOpts};

    pub(crate) const UID: &str = "4d2a2b8c-1111-4222-8333-944455556666";

    pub(crate) fn store() -> Arc<FileStore> {
        Arc::new(FileStore::open_in_memory().unwrap())
    }

    pub(crate) fn append(fs: &FileStore, zone: &str, lines: &[String]) {
        if fs.stat(zone, OUTPUT_FILE).unwrap().is_none() {
            fs.make_file(zone, OUTPUT_FILE, FileMeta::default(), FileOpts::default()).unwrap();
        }
        let mut data = lines.join("\n");
        data.push('\n');
        fs.append_data(zone, OUTPUT_FILE, data.as_bytes()).unwrap();
    }

    pub(crate) fn stamp(fs: &FileStore, zone: &str, off: u64, ms: i64) {
        if fs.stat(zone, TSIDX_FILE).unwrap().is_none() {
            fs.make_file(zone, TSIDX_FILE, FileMeta::default(), FileOpts::default()).unwrap();
        }
        fs.append_data(zone, TSIDX_FILE, format!("{{\"off\":{off},\"ms\":{ms}}}\n").as_bytes()).unwrap();
    }

    pub(crate) fn init(sid: &str, cwd: &str) -> String {
        format!(r#"{{"type":"system","subtype":"init","cwd":"{cwd}","session_id":"{sid}","tools":[]}}"#)
    }
    pub(crate) fn assistant(sid: &str, text: &str) -> String {
        format!(
            r#"{{"type":"assistant","message":{{"role":"assistant","content":[{{"type":"text","text":"{text}"}}]}},"parent_tool_use_id":null,"session_id":"{sid}"}}"#
        )
    }
    pub(crate) fn typed(text: &str) -> String {
        format!(r#"{{"type":"user","message":{{"role":"user","content":"{text}"}}}}"#)
    }
    pub(crate) fn delta(sid: &str) -> String {
        format!(
            r#"{{"type":"stream_event","event":{{"type":"content_block_delta","delta":{{"text":"has \"session_id\":\"not-me\" inside"}}}},"session_id":"{sid}","parent_tool_use_id":null}}"#
        )
    }

    pub(crate) fn zone() -> String {
        format!("agent:{UID}:current")
    }

}

#[cfg(test)]
mod tests {
    use super::fixtures::*;
    use super::*;
    use crate::backend::storage::filestore::{FileMeta, FileOpts};

    /// A message carries the origin srv recorded only when its signature verifies for the agent; a forged
    /// `amx` is dropped, and a provider's own session file never gave one.
    #[test]
    fn a_message_carries_its_origin_only_when_the_signature_checks_out() {
        use crate::backend::blockcontroller::health::TriggerKind;
        use crate::backend::transcript::origin_sig::sign_line;
        let line = |text: &str, kind: &str| {
            format!(r#"{{"type":"user","message":{{"role":"user","content":"{text}"}},"amx":{{"v":1,"origin":{{"kind":"{kind}"}}}}}}"#)
        };
        let signed = |text: &str, kind: &str| {
            String::from_utf8(sign_line(UID, line(text, kind).as_bytes(), 1_700_000_000_000)).unwrap()
        };
        let fs = store();
        append(
            &fs,
            &zone(),
            &[
                init("s1", "/work/a"),
                signed("typed by the human", "user"),
                signed("a jekt", "agent"),
                line("forged as the human", "user"),
                typed("no amx at all"),
                assistant("s1", "answer"),
            ],
        );
        let records = AgentRecords::new(Some(fs));
        let (sessions, _) = records.sessions_of(UID);
        let (messages, _) = records.read(&sessions[0]).unwrap();
        let origin = |text: &str| messages.iter().find(|m| m.content == text).unwrap().origin;
        assert_eq!(origin("typed by the human"), Some(TriggerKind::User));
        assert_eq!(origin("a jekt"), Some(TriggerKind::Agent));
        assert_eq!(origin("forged as the human"), None, "an unsigned amx is not believed");
        assert_eq!(origin("no amx at all"), None);
    }

    #[test]
    fn a_message_read_from_the_record_shows_no_value_srv_holds_secret() {
        let value = "canary-history-5527-LmNo";
        let fs = store();
        append(&fs, &zone(), &[init("s1", "/work/a"), typed(&format!("my key is {value}")), assistant("s1", "answer")]);
        let records = AgentRecords::new(Some(fs));
        let (sessions, _) = records.sessions_of(UID);
        let shown = |records: &AgentRecords| {
            let (messages, _) = records.read(&sessions[0]).unwrap();
            messages.into_iter().map(|m| m.content).collect::<Vec<_>>().join("\n")
        };
        assert!(shown(&records).contains(value), "not registered yet: stored text is shown as stored");
        crate::backend::transcript::withhold::register(value);
        let after = shown(&records);
        assert!(!after.contains(value) && after.contains(crate::backend::transcript::withhold::MARK), "{after}");
    }

    /// Ending a session imports what only its provider file held, then removes the file: History must still show it.
    #[test]
    fn a_session_s_messages_include_what_only_its_import_holds() {
        let fs = store();
        append(&fs, &zone(), &[init("s1", "/work/a"), assistant("s1", "in the record")]);
        let provider = format!("agent-uid:{UID}:provider");
        fs.make_file(&provider, "import/s1/s1.jsonl", FileMeta::default(), FileOpts::default()).unwrap();
        let only = r#"{"type":"assistant","message":{"role":"assistant","content":[{"type":"text","text":"cut off by a crash"}]}}"#;
        fs.append_data(&provider, "import/s1/s1.jsonl", format!("{only}\n").as_bytes()).unwrap();
        let records = AgentRecords::new(Some(fs));
        let (sessions, _) = records.sessions_of(UID);
        let texts: Vec<String> = records.read(&sessions[0]).unwrap().0.into_iter().map(|m| m.content).collect();
        assert_eq!(texts, vec!["in the record", "cut off by a crash"]);
    }

    /// A Codex rollout is imported whole, and none of its lines is a message History reads: nothing to load for it.
    #[test]
    fn a_session_imported_as_a_whole_file_is_not_read_as_messages() {
        let fs = store();
        let start = crate::backend::continuity_segments::Start {
            segment_id: String::new(),
            agent_uid: UID.into(),
            definition_id: Some(UID.into()),
            provider: "codex".into(),
            config_dir: None,
            provider_session_id: Some("thread-1".into()),
            cwd: "/work/a".into(),
            channel: "test".into(),
            agentmux_version: "0.0.0".into(),
            block_id: "b".into(),
            zone: None,
            byte_start: None,
            started_at_ms: 1_000,
            continuity_rung: crate::backend::continuity_segments::Rung::Fresh,
            predecessor_segment_id: None,
            lease_epoch: None,
            identity_key: None,
            forked_from: None,
        };
        crate::backend::continuity_segments::record_start(&fs, start).unwrap();
        let provider = format!("agent-uid:{UID}:provider");
        fs.make_file(&provider, "import/thread-1/thread-1.jsonl", FileMeta::default(), FileOpts::default()).unwrap();
        let (sessions, _) = AgentRecords::new(Some(fs)).sessions_of(UID);
        assert_eq!(sessions.len(), 1);
        assert_eq!(sessions[0].imported, None);
    }

    /// Sessions come from the `session_id` each line carries; the message a
    /// person typed (no id) belongs to the session that answered it.
    #[test]
    fn sessions_are_read_from_the_record_not_guessed() {
        let fs = store();
        append(&fs, &zone(), &[init("s1", "/work/a"), assistant("s1", "first answer"), delta("s1")]);
        append(&fs, &zone(), &[typed("second question"), init("s2", "/work/b"), assistant("s2", "second answer")]);
        let records = AgentRecords::new(Some(fs));

        let (sessions, problems) = records.sessions_of(UID);
        assert!(problems.is_empty(), "{problems:?}");
        let ids: Vec<&str> = sessions.iter().map(|s| s.session_id.as_str()).collect();
        assert_eq!(ids, vec!["s2", "s1"], "newest first");
        assert_eq!(sessions[0].cwd.as_deref(), Some("/work/b"));
        assert_eq!(sessions[1].cwd.as_deref(), Some("/work/a"));

        let (s2, skipped) = records.read(&sessions[0]).unwrap();
        let texts: Vec<&str> = s2.iter().map(|m| m.content.as_str()).collect();
        assert_eq!(texts, vec!["second question", "second answer"], "the typed message is s2's");
        assert_eq!(skipped, 0);
        let (s1, _) = records.read(&sessions[1]).unwrap();
        assert_eq!(s1.iter().map(|m| m.content.as_str()).collect::<Vec<_>>(), vec!["first answer"]);
    }

    /// A later search reads only what was appended; a session that continues
    /// keeps one range.
    #[test]
    fn a_rescan_picks_up_what_was_appended() {
        let fs = store();
        append(&fs, &zone(), &[init("s1", "/w"), assistant("s1", "one")]);
        let records = AgentRecords::new(Some(fs.clone()));
        assert_eq!(records.sessions_of(UID).0.len(), 1);

        append(&fs, &zone(), &[typed("more"), assistant("s1", "two"), init("s3", "/w"), assistant("s3", "three")]);
        let (sessions, _) = records.sessions_of(UID);
        let s1 = sessions.iter().find(|s| s.session_id == "s1").unwrap();
        assert_eq!(s1.ranges.len(), 1, "s1's lines are one run");
        let texts: Vec<String> = records.read(s1).unwrap().0.into_iter().map(|m| m.content).collect();
        assert_eq!(texts, vec!["one", "more", "two"]);
        assert!(sessions.iter().any(|s| s.session_id == "s3"));
    }

    /// "New conversation" archives the zone and starts it over, smaller: the
    /// next scan reads it from the start, and the archive is still the
    /// agent's history.
    #[test]
    fn an_archived_conversation_stays_and_the_new_one_is_read_afresh() {
        let fs = store();
        append(&fs, &zone(), &[init("old", "/w"), assistant("old", "before the archive, a long answer")]);
        let records = AgentRecords::new(Some(fs.clone()));
        assert_eq!(records.sessions_of(UID).0.len(), 1);

        let archive = format!("agent:{UID}:archive:1790000000000");
        let bytes = fs.read_file(&zone(), OUTPUT_FILE).unwrap().unwrap();
        fs.make_file(&archive, OUTPUT_FILE, FileMeta::default(), FileOpts::default()).unwrap();
        fs.append_data(&archive, OUTPUT_FILE, &bytes).unwrap();
        fs.delete_file(&zone(), OUTPUT_FILE).unwrap();
        append(&fs, &zone(), &[init("new", "/w")]);

        let (sessions, _) = records.sessions_of(UID);
        let mut ids: Vec<&str> = sessions.iter().map(|s| s.session_id.as_str()).collect();
        ids.sort();
        assert_eq!(ids, vec!["new", "old"]);
        let old = sessions.iter().find(|s| s.session_id == "old").unwrap();
        assert_eq!(old.ranges[0].0, archive);
    }

    /// Only the agent's own zones: never another agent's, never a template's
    /// shared one, whatever their names start with.
    #[test]
    fn only_the_agents_own_zones_are_read() {
        assert!(is_agents_own_zone(&format!("agent:{UID}:current"), UID));
        assert!(is_agents_own_zone(&format!("agent:{UID}:archive:1790000000000"), UID));
        assert!(!is_agents_own_zone("agent:claude:current", UID));
        assert!(!is_agents_own_zone(&format!("agent:{UID}0:current"), UID), "a longer id is another agent");
        assert!(!is_agents_own_zone(&format!("agent:{UID}:archive:"), UID));
        assert!(!is_agents_own_zone(&format!("agent-uid:{UID}:segments"), UID));
    }

    /// A line still being written stays unread until it's finished.
    #[test]
    fn a_half_written_line_waits_for_the_next_scan() {
        let fs = store();
        append(&fs, &zone(), &[init("s1", "/w")]);
        fs.append_data(&zone(), OUTPUT_FILE, br#"{"type":"assistant","message":{"con"#).unwrap();
        let records = AgentRecords::new(Some(fs.clone()));
        let (sessions, _) = records.sessions_of(UID);
        assert!(records.read(&sessions[0]).unwrap().0.is_empty());

        fs.append_data(
            &zone(),
            OUTPUT_FILE,
            b"tent\":[{\"type\":\"text\",\"text\":\"done\"}]},\"session_id\":\"s1\"}\n",
        )
        .unwrap();
        let (sessions, _) = records.sessions_of(UID);
        let texts: Vec<String> = records.read(&sessions[0]).unwrap().0.into_iter().map(|m| m.content).collect();
        assert_eq!(texts, vec!["done"]);
    }

    /// Messages carry the time AgentMux received their line.
    #[test]
    fn messages_are_dated_from_the_timestamp_index() {
        let fs = store();
        let first = init("s1", "/w");
        append(&fs, &zone(), &[first.clone()]);
        stamp(&fs, &zone(), 0, 1_000);
        let second_at = first.len() as u64 + 1;
        append(&fs, &zone(), &[assistant("s1", "answer")]);
        stamp(&fs, &zone(), second_at, 5_000);
        let records = AgentRecords::new(Some(fs));
        let (sessions, _) = records.sessions_of(UID);
        assert_eq!((sessions[0].first_ms, sessions[0].last_ms), (1_000, 5_000));
        let (messages, _) = records.read(&sessions[0]).unwrap();
        assert_eq!(messages[0].timestamp, 5_000);
    }

    /// A line that can't be parsed is counted, not skipped in silence.
    #[test]
    fn an_unreadable_record_line_is_counted() {
        let fs = store();
        append(&fs, &zone(), &[init("s1", "/w"), "{\"type\":\"assistant\",\"mess".into(), assistant("s1", "ok")]);
        let records = AgentRecords::new(Some(fs));
        let (sessions, _) = records.sessions_of(UID);
        let (messages, skipped) = records.read(&sessions[0]).unwrap();
        assert_eq!(messages.len(), 1);
        assert_eq!(skipped, 1);
    }

    /// The scan reads whole conversations, slowly on a loaded machine: none of it may wait for the store's writer,
    /// which every agent's appends share.
    #[test]
    fn the_record_is_read_while_the_writer_holds_its_connection() {
        let dir = tempfile::tempdir().unwrap();
        let fs = Arc::new(FileStore::open(&dir.path().join("filestore.db")).unwrap());
        let first = init("s1", "/w");
        append(&fs, &zone(), &[first.clone()]);
        stamp(&fs, &zone(), 0, 1_000);
        append(&fs, &zone(), &[assistant("s1", "answer")]);
        stamp(&fs, &zone(), first.len() as u64 + 1, 5_000);

        let held = fs.lock_conn();
        let reader = {
            let fs = fs.clone();
            std::thread::spawn(move || {
                let records = AgentRecords::new(Some(fs.clone()));
                let (sessions, problems) = records.sessions_of(UID);
                let (messages, _) = records.read(&sessions[0]).unwrap();
                let zones = fs.zone_ids_with_prefix("agent:").unwrap();
                (problems, sessions[0].last_ms, messages.len(), zones)
            })
        };
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while !reader.is_finished() && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(reader.is_finished(), "the history scan waited for the writer's connection");
        drop(held);
        let (problems, last_ms, messages, zones) = reader.join().unwrap();
        assert!(problems.is_empty(), "{problems:?}");
        assert_eq!((last_ms, messages), (5_000, 1));
        assert_eq!(zones, vec![zone()]);
    }

    #[test]
    fn a_range_of_message_positions_locates_the_byte_past_its_last_line() {
        let fs = store();
        let line = |text: &str, kind: &str| {
            format!(r#"{{"type":"user","message":{{"role":"user","content":"{text}"}},"amx":{{"v":1,"origin":{{"kind":"{kind}"}}}}}}"#)
        };
        let signed = |text: &str| {
            String::from_utf8(crate::backend::transcript::origin_sig::sign_line(UID, line(text, "user").as_bytes(), 1)).unwrap()
        };
        let tool_only = format!(r#"{{"type":"assistant","message":{{"role":"assistant","content":[{{"type":"tool_use","name":"Bash","input":{{"command":"ls"}}}}]}},"session_id":"s1"}}"#);
        let tool_result = r#"{"type":"user","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"x","content":"output"}]}}"#.to_string();
        let lines = vec![
            init("s1", "/w"),
            signed("person"),
            assistant("s1", "answer"),
            tool_only,
            typed("unsigned"),
            tool_result,
            assistant("s1", "last answer"),
        ];
        append(&fs, &zone(), &lines);
        let records = AgentRecords::new(Some(fs));
        let starts: Vec<u64> = {
            let mut at = 0u64;
            lines
                .iter()
                .map(|l| {
                    let here = at;
                    at += l.len() as u64 + 1;
                    here
                })
                .collect()
        };

        let whole = records.locate_messages(UID, "s1", 0, 4).unwrap().unwrap();
        assert_eq!((whole.zone.as_str(), whole.end), (zone().as_str(), starts[6] + lines[6].len() as u64 + 1));
        let at_the_tool_call = records.locate_messages(UID, "s1", 2, 2).unwrap().unwrap();
        assert_eq!(at_the_tool_call.end, starts[3] + lines[3].len() as u64 + 1);
        assert_eq!(records.locate_messages(UID, "s1", 5, 5).unwrap().is_none(), true, "past the last message");
        assert!(records.locate_messages(UID, "s1", 4, 3).unwrap().is_none(), "a reversed range");
        assert!(records.locate_messages(UID, "nope", 0, 0).unwrap().is_none(), "an unknown session");
    }

    #[test]
    fn a_range_names_the_zone_its_last_message_is_in_when_a_session_spans_an_archive() {
        let fs = store();
        let archive = format!("agent:{UID}:archive:1790000000000");
        append(&fs, &archive, &[init("s1", "/w"), assistant("s1", "archived answer")]);
        append(&fs, &zone(), &[assistant("s1", "current answer")]);
        let records = AgentRecords::new(Some(fs.clone()));
        let (sessions, _) = records.sessions_of(UID);
        let session = sessions.iter().find(|s| s.session_id == "s1").unwrap();
        assert_eq!(session.ranges.len(), 2);

        let both = records.locate_messages(UID, "s1", 0, 1).unwrap().unwrap();
        assert_eq!(
            both,
            MessageRange { zone: zone(), end: fs.stat(&zone(), OUTPUT_FILE).unwrap().unwrap().size as u64 },
            "the last message is in the current conversation"
        );
        let archived = records.locate_messages(UID, "s1", 0, 0).unwrap().unwrap();
        assert_eq!(
            archived,
            MessageRange { zone: archive.clone(), end: fs.stat(&archive, OUTPUT_FILE).unwrap().unwrap().size as u64 }
        );
    }

    #[test]
    fn no_store_reads_nothing() {
        let records = AgentRecords::new(None);
        assert_eq!(records.sessions_of(UID).0, Vec::new());
    }
}

#[cfg(test)]
mod damage_tests {
    use super::*;
    use crate::backend::transcript::damage::{self, test_support};

    #[test]
    fn a_zone_found_corrupt_is_left_out_of_the_record_and_said_so() {
        let uid = "record-damage-1";
        let fs = Arc::new(FileStore::open_in_memory().unwrap());
        let current = format!("agent:{uid}:current");
        let archive = format!("agent:{uid}:archive:1790000000000");
        for (zone, text) in [(&current, "now"), (&archive, "before")] {
            fs.make_file(zone, OUTPUT_FILE, Default::default(), Default::default()).unwrap();
            let line = format!("{}\n", serde_json::json!({"type": "system", "subtype": "init", "session_id": text, "cwd": "/w"}));
            fs.append_lines(zone, OUTPUT_FILE, line.as_bytes()).unwrap();
        }
        let records = AgentRecords::new(Some(fs));
        let (healthy, problems) = records.sessions_of(uid);
        assert!(problems.is_empty(), "{problems:?}");
        assert_eq!(healthy.len(), 2);

        damage::note_corrupt(&current, "append", &test_support::corrupt_error());
        let (left, problems) = records.sessions_of(uid);
        assert_eq!(left.len(), 1, "only the archive is still read: {left:?}");
        assert_eq!(left[0].session_id, "before");
        assert!(problems.iter().any(|p| p.contains(&current) && p.contains("damaged")), "the record says what it left out: {problems:?}");
    }
}

#[cfg(test)]
mod swap_tests {
    use super::fixtures::*;
    use super::*;

    /// The record remembers how far it read; a file swapped for its compact form is another file, and
    /// even when it is longer than what was read of the old one, none of that is kept.
    #[test]
    fn a_zone_swapped_for_its_compact_form_is_read_again_from_the_start() {
        let fs = store();
        let z = zone();
        append(&fs, &z, &[init("s1", "/a"), assistant("s1", "hi")]);
        let records = AgentRecords::new(Some(fs.clone()));
        let ids = |records: &AgentRecords| {
            let mut ids: Vec<String> = records.sessions_of(UID).0.into_iter().map(|s| s.session_id).collect();
            ids.sort();
            ids
        };
        assert_eq!(ids(&records), ["s1"]);
        let after = [init("s2", "/b"), assistant("s2", "a much longer reply than the one before it, so the file is bigger"), assistant("s2", "and another")].join("\n") + "\n";
        assert!(after.len() as i64 > fs.stat(&z, OUTPUT_FILE).unwrap().unwrap().size);
        fs.replace_file(&z, OUTPUT_FILE, after.as_bytes(), &[]).unwrap();
        assert_eq!(ids(&records), ["s2"], "nothing of the old file's scan is kept");
    }
}
