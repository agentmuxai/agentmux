// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The per-channel copy of an agent's conversation, and its removal (check L5 of
//! `SPEC_HISTORY_COMPACT_FORM_ONLY_2026_11_23.md` section 9).
//!
//! Before new data was written once, to the agent's zone in the shared store, every line was also
//! written to `output` in the zone of the block that ran it, in this channel's own store. Those
//! copies are the second full copy of a conversation. A copy goes only when **every kept line of it
//! is in the shared store**: its lines in the compact form (minus the blank ones and the fragments the
//! reduce pass proves redundant; a cut-off reply as its interrupted line), compared by hash, as a multiset, with the lines of the agent's current
//! conversation and its archives. A line the store lacks is put there first: in the agent's current
//! zone when that is empty (the copy was the conversation), otherwise in a new archive zone of its
//! own, so nothing is inserted into the middle of a conversation another srv may be appending to.
//!
//! Nothing is edited in place and nothing is deleted before the check: the copy is read in
//! snapshots, and the deletion runs under the block's transcript lock and only if the file is still
//! the one that was read (size, generation, time).

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use sha2::{Digest, Sha256};

use crate::backend::agent_session::{agent_current_zone, is_valid_definition_id, OUTPUT_FILE, TSIDX_FILE};
use crate::backend::storage::filestore::FileStore;
use crate::backend::storage::store::Store;

/// How much of a file one snapshot reads.
const CHUNK: i64 = 4 << 20;
/// The most a pass holds in memory to put in the store.
const MAX_MISSING_BYTES: usize = 256 << 20;
/// The files a copy leaves in its block's zone.
const COPY_FILES: [&str; 3] = [OUTPUT_FILE, TSIDX_FILE, "output.idx"];
/// The reply in progress of a copy: a block that still has one is not touched.
const LIVE_FILE: &str = "output.live";

#[derive(Debug, Clone, Copy)]
pub struct Options {
    /// Read and check; write and delete nothing.
    pub dry_run: bool,
    /// A copy written to within this many ms may still be growing: it is left for a later pass.
    pub quiet_ms: i64,
    /// Rest between two blocks.
    pub pause: Duration,
}

impl Default for Options {
    fn default() -> Self {
        Self { dry_run: false, quiet_ms: 10 * 60 * 1000, pause: Duration::from_millis(50) }
    }
}

/// Where the lines the store lacked went.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Placed {
    No,
    Current,
    Recovered,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// The block has no copy (none, or an empty file: the leftovers are removed).
    Nothing,
    /// Every kept line is in the store; the copy is gone.
    Deleted,
    /// A dry run: the copy was checked, nothing was written.
    DryRun,
    /// Written to lately: left for a later pass.
    Recent,
    /// The block still holds a reply in progress.
    LiveFile,
    /// The agent's shared zone is marked damaged: the copy is the one that can restore it.
    Damaged,
    /// The copy or the store changed while it was read: left for a later pass.
    Changed,
    /// Too many missing lines to hold in memory, or the store refused them: the copy is left as it is.
    Failed(String),
    Stopped,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Report {
    pub block: String,
    pub outcome: Outcome,
    pub bytes: i64,
    /// Kept lines of the copy.
    pub kept: usize,
    /// Of those, lines the store lacked.
    pub missing: usize,
    pub placed: Placed,
}

impl Report {
    fn new(block: &str, outcome: Outcome) -> Self {
        Self { block: block.to_string(), outcome, bytes: 0, kept: 0, missing: 0, placed: Placed::No }
    }
}

/// A file as one snapshot saw it: what a later read must still find.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Seen {
    size: i64,
    modts: i64,
    gen: Option<String>,
}

/// A read that did not complete.
#[derive(Debug)]
enum Fail {
    /// The file is not the one that was first read (written to, swapped, deleted).
    Changed,
    Store(String),
}

impl From<String> for Fail {
    fn from(e: String) -> Self {
        Fail::Store(e)
    }
}

fn seen(fs: &FileStore, zone: &str, name: &str) -> Result<Option<Seen>, String> {
    let file = fs.read_snapshot(|s| s.file(zone, name)).map_err(|e| format!("read: {e}"))?;
    Ok(file.map(|f| Seen { size: f.size, modts: f.modts, gen: f.gen }))
}

/// `[pos, pos + len)` of a file, only if it is still the file that was seen.
fn read_chunk(fs: &FileStore, zone: &str, name: &str, was: &Seen, pos: i64, len: i64) -> Result<Vec<u8>, Fail> {
    let got = fs
        .read_snapshot(|s| {
            let Some(file) = s.file(zone, name)? else { return Ok(None) };
            if file.gen != was.gen || file.size < pos + len {
                return Ok(None);
            }
            s.bytes(zone, name, pos, len)
        })
        .map_err(|e| Fail::Store(format!("read: {e}")))?;
    got.ok_or(Fail::Changed)
}

fn is_blank(line: &[u8]) -> bool {
    line.iter().all(u8::is_ascii_whitespace)
}

fn key(line: &[u8]) -> u128 {
    let digest = Sha256::digest(line);
    u128::from_be_bytes(digest[..16].try_into().expect("16 bytes"))
}

/// Calls `on_line` with each line of the file (without its newline), in order, and returns what the
/// file was when the read began; `None` for no file. The read is of one file: a write that grows it
/// is not seen, a swap or a delete is [`Fail::Changed`].
fn stream_lines(fs: &FileStore, zone: &str, name: &str, on_line: &mut dyn FnMut(&[u8])) -> Result<Option<Seen>, Fail> {
    stream_lines_at(fs, zone, name, &mut |_, line| on_line(line))
}

/// [`stream_lines`] with each line's byte offset in the file.
fn stream_lines_at(fs: &FileStore, zone: &str, name: &str, on_line: &mut dyn FnMut(u64, &[u8])) -> Result<Option<Seen>, Fail> {
    let Some(was) = seen(fs, zone, name)? else { return Ok(None) };
    let (mut pos, mut carry, mut carry_at) = (0, Vec::new(), 0u64);
    while pos < was.size {
        let len = CHUNK.min(was.size - pos);
        carry.extend_from_slice(&read_chunk(fs, zone, name, &was, pos, len)?);
        pos += len;
        let whole = carry.iter().rposition(|b| *b == b'\n').map_or(0, |i| i + 1);
        let mut at = carry_at;
        carry.drain(..whole).as_slice().split(|b| *b == b'\n').for_each(|l| {
            on_line(at, l);
            at += l.len() as u64 + 1;
        });
        carry_at += whole as u64;
    }
    if !carry.is_empty() {
        on_line(carry_at, &carry);
    }
    Ok(Some(was))
}

/// The kept lines of a copy, by hash: how many of each.
struct Kept {
    counts: HashMap<u128, usize>,
    lines: usize,
}

/// How much of a copy is planned at once: a window ends at the first turn boundary after this.
const WINDOW_BYTES: usize = 8 << 20;

/// Calls `on_line` with each line of the copy in the compact form, in order: the lines the reduce pass
/// would write for it, which are its lines without the blank ones and without the fragments of a message
/// that has a complete line, with a reply that was cut off as the interrupted line it reassembles to.
/// A fragment that cannot be proven redundant stays, as it does in the pass, so what only the copy holds
/// is never taken for redundant. Each call has where the line is in the copy: a kept line at its own offset, a
/// reply that was cut off at its last fragment's.
fn reduced_lines(fs: &FileStore, block: &str, on_line: &mut dyn FnMut(u64, &[u8])) -> Result<Seen, Fail> {
    // The streamed text of an ACP harness is compared with every run of chunks joined, on both sides: the store joined
    // them in its own windows, and the copy's windows end elsewhere.
    let mut joiner = super::coalesce::Joiner::default();
    let was = reduced_windows(fs, block, &mut |off, line| match std::str::from_utf8(line) {
        Ok(text) => joiner.push(off, text, on_line),
        Err(_) => joiner.pass(off, line, on_line),
    })?;
    joiner.finish(on_line);
    Ok(was)
}

fn reduced_windows(fs: &FileStore, block: &str, on_line: &mut dyn FnMut(u64, &[u8])) -> Result<Seen, Fail> {
    use super::compact::{compact_lines, is_turn_boundary, WindowEnd};
    // The window's lines, and where each one is in the copy.
    let (mut window, mut at, mut bytes): (Vec<String>, Vec<u64>, usize) = (Vec::new(), Vec::new(), 0);
    let plan = |window: &mut Vec<String>, at: &mut Vec<u64>, end: WindowEnd, on_line: &mut dyn FnMut(u64, &[u8])| {
        let (lines, plan) = compact_lines(window, end);
        lines.iter().zip(plan.sources()).for_each(|(l, from)| on_line(at[from], l.as_bytes()));
        window.clear();
        at.clear();
    };
    let was = stream_lines_at(fs, block, OUTPUT_FILE, &mut |off, line| {
        if is_blank(line) {
            return;
        }
        let Ok(text) = std::str::from_utf8(line) else { return on_line(off, line) };
        bytes += line.len();
        window.push(text.to_string());
        at.push(off);
        if bytes >= WINDOW_BYTES && is_turn_boundary(text) {
            plan(&mut window, &mut at, WindowEnd::Open, on_line);
            bytes = 0;
        }
    })?
    .ok_or(Fail::Changed)?;
    plan(&mut window, &mut at, WindowEnd::Final, on_line);
    Ok(was)
}

fn kept_lines(fs: &FileStore, block: &str) -> Result<(Kept, Seen), Fail> {
    let mut kept = Kept { counts: HashMap::new(), lines: 0 };
    let was = reduced_lines(fs, block, &mut |_, line| {
        *kept.counts.entry(key(line)).or_insert(0) += 1;
        kept.lines += 1;
    })?;
    Ok((kept, was))
}

/// The zones of an agent's conversation in the store: the current one and every archive.
fn conversation_zones(global: &FileStore, def: &str) -> Result<Vec<String>, String> {
    let current = agent_current_zone(def);
    let archives = format!("agent:{def}:archive:");
    let mut zones: Vec<String> = global
        .zone_ids_with_prefix(&format!("agent:{def}:"))
        .map_err(|e| format!("zones: {e}"))?
        .into_iter()
        .filter(|z| *z == current || z.starts_with(&archives))
        .collect();
    zones.sort();
    Ok(zones)
}

/// The conversation zones in the store of every agent.
fn all_conversation_zones(global: &FileStore) -> Result<Vec<String>, String> {
    let mut zones: Vec<String> = global
        .zone_ids_with_prefix("agent:")
        .map_err(|e| format!("zones: {e}"))?
        .into_iter()
        .filter(|z| z.ends_with(":current") || z.contains(":archive:"))
        .collect();
    zones.sort();
    Ok(zones)
}

/// Calls `on_line` with each line of a conversation zone, its streamed chunks joined as a copy's are.
fn zone_lines(global: &FileStore, zone: &str, on_line: &mut dyn FnMut(&[u8])) -> Result<(), Fail> {
    let mut joiner = super::coalesce::Joiner::default();
    let mut take = |_: u64, line: &[u8]| on_line(line);
    stream_lines(global, zone, OUTPUT_FILE, &mut |line| match std::str::from_utf8(line) {
        Ok(text) => joiner.push(0, text, &mut take),
        Err(_) => joiner.pass(0, line, &mut take),
    })?;
    joiner.finish(&mut take);
    Ok(())
}

/// Takes from `counts` the lines that the agent's conversation in the store holds; what is left is what it lacks.
fn take_store_lines(global: &FileStore, def: &str, counts: &mut HashMap<u128, usize>, stop: &AtomicBool) -> Result<(), Fail> {
    for zone in conversation_zones(global, def)? {
        if counts.values().all(|n| *n == 0) || stop.load(Ordering::Relaxed) {
            break;
        }
        zone_lines(global, &zone, &mut |line| {
            if let Some(n) = counts.get_mut(&key(line)).filter(|n| **n > 0) {
                *n -= 1;
            }
        })?;
    }
    Ok(())
}

/// What the histories of the store's agents hold of the lines asked about. The store is read once for all of them, and
/// only the lines asked about are kept.
struct Held {
    asked: HashSet<u128>,
    /// By line: each agent whose history holds it, and how many times.
    by_line: HashMap<u128, Vec<(String, usize)>>,
}

impl Held {
    fn read(global: &FileStore, asked: HashSet<u128>, stop: &AtomicBool) -> Result<Self, Fail> {
        let mut held = Held { asked, by_line: HashMap::new() };
        for zone in all_conversation_zones(global)? {
            if stop.load(Ordering::Relaxed) {
                break;
            }
            let Some(def) = zone.split(':').nth(1) else { continue };
            zone_lines(global, &zone, &mut |line| {
                let line = key(line);
                if held.asked.contains(&line) {
                    held.add(def, line);
                }
            })?;
        }
        Ok(held)
    }

    fn add(&mut self, def: &str, line: u128) {
        let agents = self.by_line.entry(line).or_default();
        match agents.iter_mut().find(|(agent, _)| agent == def) {
            Some((_, n)) => *n += 1,
            None => agents.push((def.to_string(), 1)),
        }
    }

    /// How many times agents other than `def` hold `line`.
    fn of_others(&self, def: &str, line: u128) -> usize {
        self.by_line.get(&line).map_or(0, |agents| agents.iter().filter(|(agent, _)| agent != def).map(|(_, n)| n).sum())
    }

    /// Takes from `counts` the lines that agents other than `def` hold, but for the `ours` of each that are `def`'s.
    fn take_others(&self, def: &str, counts: &mut HashMap<u128, usize>, ours: &HashMap<u128, usize>) {
        for (line, n) in counts.iter_mut() {
            let keep = ours.get(line).map_or(0, |ours| (*ours).min(*n));
            *n = n.saturating_sub(self.of_others(def, *line)).max(keep);
        }
    }
}

/// A line that another agent's history could hold word for word: a message as a person typed it, or a bare start of a
/// turn.
fn could_be_anyones(line: &[u8]) -> bool {
    if crate::backend::history::record::line_session_id(line).is_some() {
        return false;
    }
    let value = serde_json::from_slice::<serde_json::Value>(line).ok();
    matches!(value.as_ref().and_then(|v| v["type"].as_str()), Some("user" | "turn.started"))
}

/// Where in the copy a line that could be anyone's stands, whether that one is this agent's, and whether the next
/// distinctive line of the copy is in this agent's store.
struct Shared {
    at: u64,
    line: u128,
    ours: bool,
    answered: bool,
}

/// Each place such a line in `lacking` stands. It is this agent's when the next distinctive line of the copy (past the
/// last one, that one) is not another agent's, as `theirs` says. A copy with no distinctive line says nothing about any.
fn shared_words(fs: &FileStore, block: &str, lacking: &HashMap<u128, usize>, theirs: impl Fn(u128) -> bool) -> Result<Vec<Shared>, Fail> {
    let mut found: Vec<Shared> = Vec::new();
    let (mut waiting, mut last_ours): (Vec<(u64, u128)>, bool) = (Vec::new(), false);
    reduced_lines(fs, block, &mut |at, line| {
        let hash = key(line);
        if could_be_anyones(line) {
            if lacking.contains_key(&hash) {
                waiting.push((at, hash));
            }
            return;
        }
        let lacked = lacking.contains_key(&hash);
        last_ours = !(lacked && theirs(hash));
        found.extend(waiting.drain(..).map(|(at, line)| Shared { at, line, ours: last_ours, answered: !lacked }));
    })?;
    found.extend(waiting.into_iter().map(|(at, line)| Shared { at, line, ours: last_ours, answered: false }));
    Ok(found)
}

/// How many of each line's places in the copy this agent's store holds: all but the `unstored` it was counted to lack.
fn stored_places(shared: &[Shared], unstored: &HashMap<u128, usize>) -> HashMap<u128, usize> {
    let mut places: HashMap<u128, usize> = HashMap::new();
    shared.iter().for_each(|s| *places.entry(s.line).or_insert(0) += 1);
    places.into_iter().map(|(line, n)| (line, n.saturating_sub(unstored.get(&line).copied().unwrap_or(0)))).collect()
}

/// How many of each line's places are this agent's and not in its store, which holds this agent's places first.
fn ours_not_stored(shared: &[Shared], stored: &HashMap<u128, usize>) -> HashMap<u128, usize> {
    let mut ours: HashMap<u128, usize> = HashMap::new();
    shared.iter().filter(|s| s.ours).for_each(|s| *ours.entry(s.line).or_insert(0) += 1);
    ours.into_iter().map(|(line, n)| (line, n.saturating_sub(stored.get(&line).copied().unwrap_or(0)))).collect()
}

/// The places that are not recovered. First those the store holds: the ones whose answer it has, then this agent's.
/// Of the rest, all but as many as `lacking` counts, this agent's taken first.
fn passed_over(mut shared: Vec<Shared>, mut stored: HashMap<u128, usize>, lacking: &HashMap<u128, usize>) -> HashSet<(u64, u128)> {
    let mut over = HashSet::new();
    shared.sort_by_key(|s| (!s.answered, !s.ours, s.at));
    shared.retain(|s| match stored.get_mut(&s.line).filter(|n| **n > 0) {
        Some(n) => {
            *n -= 1;
            over.insert((s.at, s.line));
            false
        }
        None => true,
    });
    shared.sort_by_key(|s| (!s.ours, s.at));
    let mut wanted = lacking.clone();
    for Shared { at, line, .. } in shared {
        match wanted.get_mut(&line).filter(|n| **n > 0) {
            Some(n) => *n -= 1,
            None => {
                over.insert((at, line));
            }
        }
    }
    over
}

/// What one look at a copy came to.
enum Checked {
    Done(Outcome),
    /// The agent's history lacks these lines: what the other agents' histories hold of them is needed first.
    AsksOthers(Vec<u128>),
}

/// Lines of the copy to put in the store, as they will be written (through the rule of a live write: a value
/// srv withholds is not written), and where each is: its offset in what is written and in the copy.
#[derive(Default)]
struct Recovered {
    bytes: Vec<u8>,
    at: Vec<(u64, u64)>,
    /// The session id each line carries, if it does.
    own: Vec<Option<String>>,
    /// The session each line belongs to in the copy: its own, or for a line that carries none (a message a person
    /// typed, echoed by AgentMux) that of the next line with one, else the last before it.
    owner: Vec<Option<String>>,
}

/// The kept lines of the copy that `lacking` counts, in the copy's order, one line each; none at a place in `over`.
fn missing_lines(fs: &FileStore, block: &str, mut lacking: HashMap<u128, usize>, over: &HashSet<(u64, u128)>) -> Result<Recovered, Fail> {
    use crate::backend::history::record::line_session_id;
    let mut out = Recovered::default();
    // Missing lines with no session of their own, waiting for the next line that has one; and the last that did.
    let (mut waiting, mut last): (Vec<usize>, Option<String>) = (Vec::new(), None);
    reduced_lines(fs, block, &mut |off, line| {
        let sid = line_session_id(line);
        let hash = key(line);
        if let Some(n) = lacking.get_mut(&hash).filter(|n| **n > 0 && !over.contains(&(off, hash))) {
            *n -= 1;
            if out.bytes.len() <= MAX_MISSING_BYTES {
                if sid.is_none() {
                    waiting.push(out.at.len());
                }
                out.at.push((out.bytes.len() as u64, off));
                out.own.push(sid.clone());
                out.owner.push(sid.clone());
                out.bytes.extend_from_slice(super::withhold::text(&String::from_utf8_lossy(line)).as_bytes());
                out.bytes.push(b'\n');
            }
        }
        if sid.is_some() {
            waiting.drain(..).for_each(|i| out.owner[i] = sid.clone());
            last = sid;
        }
    })?;
    waiting.drain(..).for_each(|i| out.owner[i] = last.clone());
    Ok(out)
}

impl Recovered {
    /// Whether the record reader, given only these lines, gives every line the session it belongs to: a line
    /// with no session id of its own goes to the next line that has one, and past the last to the last.
    fn reads_as_owned(&self) -> bool {
        let mut inferred: Vec<Option<&String>> = vec![None; self.own.len()];
        let mut next: Option<&String> = None;
        for i in (0..self.own.len()).rev() {
            next = self.own[i].as_ref().or(next);
            inferred[i] = next;
        }
        let mut before: Option<&String> = None;
        for i in 0..self.own.len() {
            before = self.own[i].as_ref().or(before);
            inferred[i] = inferred[i].or(before);
        }
        inferred.iter().zip(&self.owner).all(|(read, owner)| *read == owner.as_ref())
    }

    /// One part per session the lines belong to, each in the copy's order, with its lines' places in it.
    fn by_owner(&self) -> Vec<(Option<String>, Recovered)> {
        let mut parts: Vec<(Option<String>, Recovered)> = Vec::new();
        for i in 0..self.at.len() {
            let at = match parts.iter().position(|(owner, _)| *owner == self.owner[i]) {
                Some(at) => at,
                None => {
                    parts.push((self.owner[i].clone(), Recovered::default()));
                    parts.len() - 1
                }
            };
            let from = self.at[i].0 as usize;
            let to = self.at.get(i + 1).map_or(self.bytes.len(), |next| next.0 as usize);
            let part = &mut parts[at].1;
            part.at.push((part.bytes.len() as u64, self.at[i].1));
            part.own.push(self.own[i].clone());
            part.owner.push(self.owner[i].clone());
            part.bytes.extend_from_slice(&self.bytes[from..to]);
        }
        parts
    }
}

/// The times the copy received the recovered lines at, as the records of the placed file's `output.tsidx`
/// (`(offset in the placed lines, ms)`), one where the time changes. Nothing when the copy has no times.
fn received_times(own: &FileStore, block: &str, lines: &Recovered) -> Vec<(i64, i64)> {
    let size = match own.stat(block, TSIDX_FILE) {
        Ok(Some(f)) if f.size > 0 => f.size,
        _ => return Vec::new(),
    };
    let offsets: Vec<u64> = lines.at.iter().map(|(_, copy)| *copy).collect();
    if offsets.windows(2).any(|w| w[1] < w[0]) {
        return Vec::new();
    }
    let read = |off: i64, len: i64| own.read_at(block, TSIDX_FILE, off, len).map(|(_, data)| Some(data));
    let Ok(Some(times)) = crate::backend::blockcontroller::shell::stamps::stamps_for(&read, size, &offsets) else {
        return Vec::new();
    };
    let mut out: Vec<(i64, i64)> = Vec::new();
    for ((placed, _), ms) in lines.at.iter().zip(times) {
        if ms > 0 && out.last().map_or(true, |(_, last)| *last != ms) {
            out.push((*placed as i64, ms));
        }
    }
    out
}

/// The records of an `output.tsidx` for `(offset, ms)` times: a line each.
fn tsidx_records(times: &[(i64, i64)]) -> Vec<u8> {
    times.iter().map(|(off, ms)| format!("{{\"off\":{off},\"ms\":{ms}}}\n")).collect::<String>().into_bytes()
}

/// Puts the lines the store lacked in it, with the times they were received at. In the agent's current zone
/// when the agent has no conversation in the store (decided in the transaction that writes), otherwise in a new
/// archive zone, one for each session the lines belong to when the record reader could not tell them apart. The
/// lines are read back before this answers.
fn place(own: &FileStore, block: &str, global: &Arc<FileStore>, def: &str, lines: &Recovered) -> Result<Placed, String> {
    let times = received_times(own, block, lines);
    if super::append::mirror_seed_with_stamps(global, def, &lines.bytes, &times)?.is_some() {
        let back = global.read_file(&agent_current_zone(def), OUTPUT_FILE).map_err(|e| format!("read back: {e}"))?.unwrap_or_default();
        return if back.ends_with(&lines.bytes) { Ok(Placed::Current) } else { Err(NOT_AS_WRITTEN.to_string()) };
    }
    if lines.reads_as_owned() {
        archive_part(own, block, global, def, lines, None)?;
    } else {
        for (owner, part) in lines.by_owner() {
            archive_part(own, block, global, def, &part, owner.as_deref())?;
        }
    }
    Ok(Placed::Recovered)
}

const NOT_AS_WRITTEN: &str = "the lines are not in the store as written";

/// Some of the recovered lines in an archive zone of their own, which names `owner` as the session of the
/// lines that carry none.
fn archive_part(own: &FileStore, block: &str, global: &Arc<FileStore>, def: &str, part: &Recovered, owner: Option<&str>) -> Result<(), String> {
    let tsidx = tsidx_records(&received_times(own, block, part));
    let zone = crate::backend::agent_session::archive::archive_lines(global, def, &part.bytes, &tsidx, owner)?;
    let back = global.read_file(&zone, OUTPUT_FILE).map_err(|e| format!("read back: {e}"))?.unwrap_or_default();
    if back == part.bytes {
        Ok(())
    } else {
        Err(NOT_AS_WRITTEN.to_string())
    }
}

/// What a block's copy leaves to look at before it is read: the outcome when it is not to be checked
/// now.
fn skip(own: &FileStore, block: &str, def: &str, opts: &Options, now_ms: i64) -> Result<Option<Outcome>, String> {
    if super::damage::is_damaged(&agent_current_zone(def)) {
        return Ok(Some(Outcome::Damaged));
    }
    if seen(own, block, LIVE_FILE)?.is_some_and(|f| f.size > 0) {
        return Ok(Some(Outcome::LiveFile));
    }
    let Some(copy) = seen(own, block, OUTPUT_FILE)? else { return Ok(Some(Outcome::Nothing)) };
    if copy.size > 0 && now_ms - copy.modts < opts.quiet_ms {
        return Ok(Some(Outcome::Recent));
    }
    Ok(None)
}

/// What one pass works with.
pub struct Run<'a> {
    pub own: &'a FileStore,
    pub global: &'a Arc<FileStore>,
    pub opts: Options,
    pub stop: &'a AtomicBool,
}

impl Run<'_> {
    /// Deletes the copy, if it is still what was read. Under the block's transcript lock, which every
    /// write of its transcript holds.
    fn delete_if_unchanged(&self, block: &str, was: &Seen) -> Result<bool, String> {
        super::append::with_transcript_order(block, || {
            if seen(self.own, block, OUTPUT_FILE)?.as_ref() != Some(was) {
                return Ok(false);
            }
            // Nothing is announced: a pane reads the agent's zone first (`TranscriptSource`), and what it
            // follows of the copy's stream stops growing as it did when single-copy writing began.
            self.own.delete_files(block, &COPY_FILES).map_err(|e| format!("delete: {e}"))?;
            Ok(true)
        })
    }

    /// The sidecars of a copy that is not there. Under the block's transcript lock, looking again that
    /// there is still no `output`: a write that fell back to the block's copy may have made it since.
    fn remove_leftovers(&self, block: &str) -> Result<(), Fail> {
        super::append::with_transcript_order(block, || {
            if seen(self.own, block, OUTPUT_FILE)?.is_none() {
                self.own.delete_files(block, &COPY_FILES).map_err(|e| format!("delete: {e}"))?;
            }
            Ok::<(), String>(())
        })?;
        Ok(())
    }

    /// Checks one block's copy against the store, puts what the store lacks in it, and deletes the copy.
    pub fn reconcile(&self, block: &str, def: &str) -> Report {
        let mut reports = self.reconcile_all(vec![(block.to_string(), def.to_string())]);
        reports.pop().unwrap_or_else(|| Report::new(block, Outcome::Stopped))
    }

    /// [`Self::reconcile`] for each `(block, agent)`. A copy with lines its agent's history lacks is put aside until the
    /// others are done, then looked at again with what every other agent's history holds, read from the store once for all.
    pub fn reconcile_all(&self, blocks: Vec<(String, String)>) -> Vec<Report> {
        let mut reports = Vec::new();
        let (mut aside, mut asked) = (Vec::new(), HashSet::new());
        for (block, def) in blocks {
            if self.stop.load(Ordering::Relaxed) {
                // The blocks from here on were never reached: the pass is not complete.
                reports.push(Report::new("", Outcome::Stopped));
                return reports;
            }
            let (report, lines) = self.look(&block, &def, None);
            if lines.is_empty() {
                reports.push(report);
            } else {
                asked.extend(lines);
                aside.push((block, def));
            }
            std::thread::sleep(self.opts.pause);
        }
        if aside.is_empty() {
            return reports;
        }
        let mut held = match Held::read(self.global, asked, self.stop) {
            Ok(held) => held,
            Err(e) => {
                let why = match e {
                    Fail::Changed => Outcome::Changed,
                    Fail::Store(why) => Outcome::Failed(why),
                };
                reports.extend(aside.iter().map(|(block, _)| Report::new(block, why.clone())));
                return reports;
            }
        };
        for (block, def) in aside {
            if self.stop.load(Ordering::Relaxed) {
                reports.push(Report::new("", Outcome::Stopped));
                break;
            }
            reports.push(self.look(&block, &def, Some(&mut held)).0);
            std::thread::sleep(self.opts.pause);
        }
        reports
    }

    /// One look at a block's copy. With no `others` yet, a copy that needs them is left as it is and the lines to ask about
    /// are returned.
    fn look(&self, block: &str, def: &str, others: Option<&mut Held>) -> (Report, Vec<u128>) {
        let mut report = Report::new(block, Outcome::Stopped);
        let mut asks = Vec::new();
        report.outcome = match self.check(block, def, &mut report, others) {
            Ok(Checked::Done(outcome)) => outcome,
            Ok(Checked::AsksOthers(lines)) => {
                asks = lines;
                Outcome::Changed
            }
            Err(Fail::Changed) => Outcome::Changed,
            Err(Fail::Store(why)) => Outcome::Failed(why),
        };
        (report, asks)
    }

    fn check(&self, block: &str, def: &str, report: &mut Report, others: Option<&mut Held>) -> Result<Checked, Fail> {
        let now_ms = agentmux_common::time::now_ms();
        if let Some(early) = skip(self.own, block, def, &self.opts, now_ms)? {
            if early == Outcome::Nothing && !self.opts.dry_run {
                self.remove_leftovers(block)?;
            }
            return Ok(Checked::Done(early));
        }
        let (kept, was) = kept_lines(self.own, block)?;
        report.kept = kept.lines;
        report.bytes = was.size;
        let mut lacking = kept.counts;
        take_store_lines(self.global, def, &mut lacking, self.stop)?;
        if self.stop.load(Ordering::Relaxed) {
            return Ok(Checked::Done(Outcome::Stopped));
        }
        lacking.retain(|_, n| *n > 0);
        // A pane another agent used before this one holds that agent's lines too. What its history holds is its own, and
        // is not lost by being left out here; a line in nobody's history counts as this agent's.
        let (mut shared, mut stored) = (Vec::new(), HashMap::new());
        if !lacking.is_empty() {
            let Some(held) = others.as_deref() else { return Ok(Checked::AsksOthers(lacking.into_keys().collect())) };
            // A line that was not asked about: something changed since, so the copy waits for a later pass.
            if lacking.keys().any(|line| !held.asked.contains(line)) {
                return Ok(Checked::Done(Outcome::Changed));
            }
            shared = shared_words(self.own, block, &lacking, |line| held.of_others(def, line) > 0)?;
            stored = stored_places(&shared, &lacking);
            held.take_others(def, &mut lacking, &ours_not_stored(&shared, &stored));
            lacking.retain(|_, n| *n > 0);
        }
        report.missing = lacking.values().sum();
        if self.opts.dry_run {
            return Ok(Checked::Done(Outcome::DryRun));
        }
        if !lacking.is_empty() {
            let over = passed_over(shared, stored, &lacking);
            let lines = missing_lines(self.own, block, lacking, &over)?;
            if lines.bytes.len() > MAX_MISSING_BYTES {
                return Ok(Checked::Done(Outcome::Failed("more missing lines than a pass holds".to_string())));
            }
            report.placed = place(self.own, block, self.global, def, &lines)?;
            // They are in this agent's history now: another agent's copy of them finds them there.
            if let Some(held) = others {
                lines.bytes.split(|b| *b == b'\n').filter(|l| !l.is_empty()).for_each(|l| held.add(def, key(l)));
            }
        }
        Ok(Checked::Done(if self.delete_if_unchanged(block, &was)? { Outcome::Deleted } else { Outcome::Changed }))
    }
}

/// Counts of one pass over a channel's copies. No names, no content.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Summary {
    pub dry_run: bool,
    pub blocks: usize,
    pub deleted: usize,
    pub checked: usize,
    pub nothing: usize,
    pub waiting: usize,
    pub failed: usize,
    pub bytes: i64,
    pub missing_lines: usize,
    pub placed_current: usize,
    pub placed_recovered: usize,
}

impl Summary {
    /// Whether every copy was settled: a real pass in which no copy failed and none was left for later (a copy written
    /// lately, one with a reply in progress, one of a damaged zone, one that changed while read, or one the pass never
    /// reached because it was stopped). Only then does the pass say the store holds what the copies held.
    pub fn settled(&self) -> bool {
        !self.dry_run && self.failed == 0 && self.waiting == 0
    }
}

pub fn summarize(reports: &[Report], dry_run: bool) -> Summary {
    let mut s = Summary { dry_run, blocks: reports.len(), ..Summary::default() };
    for r in reports {
        match &r.outcome {
            Outcome::Deleted => s.deleted += 1,
            Outcome::DryRun => s.checked += 1,
            Outcome::Nothing => s.nothing += 1,
            Outcome::Failed(_) => s.failed += 1,
            _ => s.waiting += 1,
        }
        s.bytes += r.bytes;
        s.missing_lines += r.missing;
        match r.placed {
            Placed::Current => s.placed_current += 1,
            Placed::Recovered => s.placed_recovered += 1,
            Placed::No => {}
        }
    }
    s
}

/// The defined agents' blocks of this channel: `(block id, agent definition id)`. A quick-launch pane
/// (its `agentId` is a provider key, and its zone is shared) is not one: its own copy is its record.
fn agent_blocks(mstore: &Store) -> Result<Vec<(String, String)>, String> {
    let blocks = mstore.get_all::<crate::backend::obj::Block>().map_err(|e| format!("blocks: {e}"))?;
    Ok(blocks
        .into_iter()
        .filter_map(|b| {
            let def = crate::backend::obj::meta_get_string(&b.meta, "agentId", "");
            let ok = is_valid_definition_id(&def) && crate::backend::providers::get_provider(&def).is_none();
            ok.then_some((b.oid, def))
        })
        .collect())
}

/// One pass over this channel's copies of defined agents' conversations. `None` when there is no shared
/// store, or it is this channel's own store: then the copy is the only one.
pub fn pass(own: &FileStore, mstore: &Store, opts: &Options, stop: &AtomicBool) -> Option<Vec<Report>> {
    let global = crate::backend::agent_session::global_transcript_store()?;
    if std::ptr::eq(own, global.as_ref()) {
        return None;
    }
    let blocks = match agent_blocks(mstore) {
        Ok(b) => b,
        Err(e) => {
            tracing::warn!(error = %e, "history copies: the blocks could not be listed");
            // Not "there are no copies": no copy was checked, so the pass proves nothing.
            return Some(vec![Report::new("", Outcome::Failed("the blocks could not be listed".to_string()))]);
        }
    };
    let run = Run { own, global, opts: *opts, stop };
    let reports = run.reconcile_all(blocks);
    for report in &reports {
        if let Outcome::Failed(why) = &report.outcome {
            tracing::warn!(block = %report.block, why = %why, "history copies: a copy was left as it was");
        }
    }
    scrub_after_deleting(own, opts, reports.iter().any(|r| r.outcome == Outcome::Deleted));
    Some(reports)
}

/// A copy was deleted and its log not yet scrubbed: set by the deletion, cleared once the log is overwritten.
static LOG_TO_SCRUB: AtomicBool = AtomicBool::new(false);

/// The deleted rows are not recoverable from the store's write-ahead log: it is overwritten in place
/// (`FileStore::scrub_wal`). It does not run while another srv has the store open, and then it is tried
/// again by the next pass, which has nothing left to delete.
fn scrub_after_deleting(own: &FileStore, opts: &Options, deleted: bool) {
    if opts.dry_run {
        return;
    }
    if deleted {
        LOG_TO_SCRUB.store(true, Ordering::Relaxed);
    }
    if !LOG_TO_SCRUB.load(Ordering::Relaxed) {
        return;
    }
    match own.scrub_wal(super::framer::other_srv) {
        Ok(true) => LOG_TO_SCRUB.store(false, Ordering::Relaxed),
        Ok(false) => tracing::info!("history copies: the store's log is scrubbed by a later pass"),
        Err(e) => tracing::warn!(error = %e, "history copies: the store's log could not be scrubbed"),
    }
}

#[cfg(test)]
#[path = "copies_tests.rs"]
mod tests;
