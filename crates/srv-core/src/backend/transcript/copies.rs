// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The per-channel copy of an agent's conversation, and its removal (check L5 of
//! `SPEC_HISTORY_COMPACT_FORM_ONLY_2026_11_23.md` section 9).
//!
//! Before new data was written once, to the agent's zone in the shared store, every line was also
//! written to `output` in the zone of the block that ran it, in this channel's own store. Those
//! copies are the second full copy of a conversation. A copy goes only when **every kept line of it
//! is in the shared store**: its lines, minus the blank ones and the streaming fragments (the kinds
//! the reduce pass drops), compared by hash, as a multiset, with the lines of the agent's current
//! conversation and its archives. A line the store lacks is put there first: in the agent's current
//! zone when that is empty (the copy was the conversation), otherwise in a new archive zone of its
//! own, so nothing is inserted into the middle of a conversation another srv may be appending to.
//!
//! Nothing is edited in place and nothing is deleted before the check: the copy is read in
//! snapshots, and the deletion runs under the block's transcript lock and only if the file is still
//! the one that was read (size, generation, time).

use std::collections::HashMap;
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

/// A streaming fragment, a line the reduce pass drops.
fn is_fragment(line: &[u8]) -> bool {
    let has = |needle: &[u8]| line.windows(needle.len()).any(|w| w == needle);
    has(b"stream_event") && std::str::from_utf8(line).is_ok_and(super::compact::is_fragment)
}

fn key(line: &[u8]) -> u128 {
    let digest = Sha256::digest(line);
    u128::from_be_bytes(digest[..16].try_into().expect("16 bytes"))
}

/// Calls `on_line` with each line of the file (without its newline), in order, and returns what the
/// file was when the read began; `None` for no file. The read is of one file: a write that grows it
/// is not seen, a swap or a delete is [`Fail::Changed`].
fn stream_lines(fs: &FileStore, zone: &str, name: &str, on_line: &mut dyn FnMut(&[u8])) -> Result<Option<Seen>, Fail> {
    let Some(was) = seen(fs, zone, name)? else { return Ok(None) };
    let (mut pos, mut carry) = (0, Vec::new());
    while pos < was.size {
        let len = CHUNK.min(was.size - pos);
        carry.extend_from_slice(&read_chunk(fs, zone, name, &was, pos, len)?);
        pos += len;
        let whole = carry.iter().rposition(|b| *b == b'\n').map_or(0, |i| i + 1);
        carry.drain(..whole).as_slice().split(|b| *b == b'\n').for_each(|l| on_line(l));
    }
    if !carry.is_empty() {
        on_line(&carry);
    }
    Ok(Some(was))
}

/// The kept lines of a copy, by hash: how many of each.
struct Kept {
    counts: HashMap<u128, usize>,
    lines: usize,
}

fn kept_lines(fs: &FileStore, block: &str) -> Result<(Kept, Seen), Fail> {
    let mut kept = Kept { counts: HashMap::new(), lines: 0 };
    let was = stream_lines(fs, block, OUTPUT_FILE, &mut |line| {
        if !is_blank(line) && !is_fragment(line) {
            *kept.counts.entry(key(line)).or_insert(0) += 1;
            kept.lines += 1;
        }
    })?
    .ok_or(Fail::Changed)?;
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

/// Takes from `counts` the lines of the agent's conversation in the store; what is left is what the
/// store lacks.
fn take_store_lines(global: &FileStore, def: &str, counts: &mut HashMap<u128, usize>, stop: &AtomicBool) -> Result<(), Fail> {
    for zone in conversation_zones(global, def)? {
        if counts.values().all(|n| *n == 0) || stop.load(Ordering::Relaxed) {
            break;
        }
        stream_lines(global, &zone, OUTPUT_FILE, &mut |line| {
            if let Some(n) = counts.get_mut(&key(line)).filter(|n| **n > 0) {
                *n -= 1;
            }
        })?;
    }
    Ok(())
}

/// The kept lines of the copy that `lacking` counts, in the copy's order, one line each.
fn missing_lines(fs: &FileStore, block: &str, mut lacking: HashMap<u128, usize>) -> Result<Vec<u8>, Fail> {
    let mut out = Vec::new();
    stream_lines(fs, block, OUTPUT_FILE, &mut |line| {
        if is_blank(line) || is_fragment(line) {
            return;
        }
        if let Some(n) = lacking.get_mut(&key(line)).filter(|n| **n > 0) {
            *n -= 1;
            if out.len() <= MAX_MISSING_BYTES {
                out.extend_from_slice(line);
                out.push(b'\n');
            }
        }
    })?;
    Ok(out)
}

/// The lines in the shared store, written through the rule of a live write: a value srv withholds is
/// not written.
fn withheld(lines: &[u8]) -> Vec<u8> {
    let text = String::from_utf8_lossy(lines);
    super::withhold::text(&text).into_owned().into_bytes()
}

/// Puts the lines the store lacked in it. In the agent's current zone when that holds no conversation,
/// otherwise in a new archive zone. The lines are read back before this answers.
fn place(global: &Arc<FileStore>, def: &str, lines: &[u8]) -> Result<Placed, String> {
    let lines = withheld(lines);
    let current = agent_current_zone(def);
    let empty = global.stat(&current, OUTPUT_FILE).map_err(|e| format!("stat: {e}"))?.map_or(true, |f| f.size == 0);
    let (zone, placed) = if empty {
        super::append::mirror_append_to_global(global, &current, &lines).ok_or("the store did not take the lines")?;
        (current, Placed::Current)
    } else {
        (crate::backend::agent_session::archive::archive_lines(global, def, &lines)?, Placed::Recovered)
    };
    let back = global.read_file(&zone, OUTPUT_FILE).map_err(|e| format!("read back: {e}"))?.unwrap_or_default();
    let landed = match placed {
        Placed::Current => back.ends_with(&lines),
        _ => back == lines,
    };
    if landed {
        Ok(placed)
    } else {
        Err("the lines are not in the store as written".to_string())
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

    /// Checks one block's copy against the store, puts what the store lacks in it, and deletes the copy.
    pub fn reconcile(&self, block: &str, def: &str) -> Report {
        let mut report = Report::new(block, Outcome::Stopped);
        report.outcome = match self.check(block, def, &mut report) {
            Ok(outcome) => outcome,
            Err(Fail::Changed) => Outcome::Changed,
            Err(Fail::Store(why)) => Outcome::Failed(why),
        };
        report
    }

    fn check(&self, block: &str, def: &str, report: &mut Report) -> Result<Outcome, Fail> {
        let now_ms = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64);
        if let Some(early) = skip(self.own, block, def, &self.opts, now_ms)? {
            if early == Outcome::Nothing && !self.opts.dry_run {
                self.own.delete_files(block, &COPY_FILES).map_err(|e| Fail::Store(format!("delete: {e}")))?;
            }
            return Ok(early);
        }
        let (kept, was) = kept_lines(self.own, block)?;
        report.kept = kept.lines;
        report.bytes = was.size;
        let mut lacking = kept.counts;
        take_store_lines(self.global, def, &mut lacking, self.stop)?;
        if self.stop.load(Ordering::Relaxed) {
            return Ok(Outcome::Stopped);
        }
        lacking.retain(|_, n| *n > 0);
        report.missing = lacking.values().sum();
        if self.opts.dry_run {
            return Ok(Outcome::DryRun);
        }
        if !lacking.is_empty() {
            let lines = missing_lines(self.own, block, lacking)?;
            if lines.len() > MAX_MISSING_BYTES {
                return Ok(Outcome::Failed("more missing lines than a pass holds".to_string()));
            }
            report.placed = place(self.global, def, &lines)?;
        }
        Ok(if self.delete_if_unchanged(block, &was)? { Outcome::Deleted } else { Outcome::Changed })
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
            return None;
        }
    };
    let run = Run { own, global, opts: *opts, stop };
    let mut reports = Vec::new();
    for (block, def) in blocks {
        if stop.load(Ordering::Relaxed) {
            break;
        }
        let report = run.reconcile(&block, &def);
        if let Outcome::Failed(why) = &report.outcome {
            tracing::warn!(block = %report.block, why = %why, "history copies: a copy was left as it was");
        }
        reports.push(report);
        std::thread::sleep(opts.pause);
    }
    Some(reports)
}

#[cfg(test)]
#[path = "copies_tests.rs"]
mod tests;
