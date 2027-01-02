// Copyright 2025-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The upgrade's reduce step: one zone's `output` is rewritten into the compact form
//! (`SPEC_HISTORY_COMPACT_FORM_ONLY_2026_11_23.md` section 9, checks L1 to L4), and then kept
//! compact in place (`SPEC_TRANSCRIPT_STORE_COMPACT_PASS_HOLD_2026_12_03.md` section 4).
//!
//! **The first pass builds beside the old file.** The worker reads the old file through snapshots
//! in windows that end at a turn boundary, runs [`compact::compact_lines`] on each, checks the
//! result with [`compact::verify`], and appends it to `output.next` (with `output.next.tsidx`, the
//! receive times of the lines that were kept, translated to the new offsets). When it has read to
//! the old file's end, one transaction ([`FileStore::swap_in_next`]) checks the old file is still
//! what was read, copies the few lines appended since, and renames the new rows over the old. A
//! crash at any point leaves the old file; a leftover `output.next` is discarded and the zone starts
//! again.
//!
//! **Every later pass rewrites only the end, in place.** The done record names the byte `output` is
//! compact to (`bytes_after`) and the counted lines before it (`lines_after`). The pass reads from
//! there, compacts the turns that have settled, and one transaction
//! ([`FileStore::compact_in_place`]) keeps the prefix, truncates the file at it, appends the
//! compacted turns and the still-raw live window, shortens the line index and the receive-time
//! sidecar for the prefix, moves the pane's snapshot through the map, and bumps the generation. So
//! the file is edited in place, but never in place of a generation: a reader sees the old file or
//! the new one, and the writer is held for the appends since the last pass, not the file.
//!
//! The boundary can only move by rewriting everything after it in the same transaction, so one
//! pass rewrites at most [`Options::max_compacted_bytes`] of appends: a larger gap (passes skipped
//! for days) is built whole, as the first pass always is, and the next pass is in place again. The
//! cap is rechecked as the build consumes turns appended while the pass runs, so a transcript that
//! grows past it mid-pass is built whole too, not carried through one transaction larger than it.
//!
//! **A large file is measured before it is rewritten.** A file over [`Options::busy_swap_max`] that needs a
//! whole-file build is first built without writing: every window is read, planned and checked as for a swap. When
//! the rewrite would give back little (`migrate_keep.rs`), nothing is rewritten: a done record says the
//! file is compact up to its last turn boundary, as it stands, and the passes after it work from there. A file over
//! [`Options::max_running_swap`] that is worth rewriting is not exchanged while the server runs.
//!
//! What is written to `output.consol` is counts, hashes and the line map, never conversation text:
//! the map is the dropped runs, so that a position in the old file translates exactly to the new one.
//!
//! This module does not decide when to run (the background pass does) and does not translate
//! positions for readers (the readers' piece does). Nothing here is on by default.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use super::compact::{self, WindowEnd};
pub use super::consol::{ByteRun, Map, Run, CONSOL};
use crate::backend::storage::filestore::swap::{InPlacePlan, Shorten, SwapBase, SwapOutcome, SwapPlan, SwapRename, SwapStamps};
use crate::backend::storage::error::StoreError;
use crate::backend::storage::filestore::{is_blank_line, FileMeta, FileOpts, FileStore};

/// The pane's snapshot, in the zone of the transcript it counts lines of.
const SNAPSHOT: &str = "output.state.json";
/// The file the compact transcript is built in, beside `output`.
pub const NEXT: &str = "output.next";
/// Its receive-time sidecar.
pub const NEXT_TSIDX: &str = "output.next.tsidx";

/// What a pass does and how fast.
#[derive(Debug, Clone)]
pub struct Options {
    /// The size of one window read from the old file; a window is cut to whole lines and extended to
    /// the next turn boundary, up to `max_window_bytes`.
    pub window_bytes: i64,
    pub max_window_bytes: i64,
    /// A window that has grown to this and holds no turn boundary is cut after the last line where no reply is in
    /// flight (`compact::last_quiet_line`) instead of growing to `max_window_bytes`.
    pub quiet_after_bytes: i64,
    /// The most the swap copies across from the end of the old file, as it is.
    pub max_tail: i64,
    /// The most bytes of appends one in-place pass rewrites. The boundary can only advance by
    /// rewriting everything after it in one transaction (the bytes past the new boundary travel in
    /// the same append), so a gap larger than this is built whole instead, as every pass did before
    /// design 2; the next pass is in place again. It also bounds the in-place build's buffer.
    pub max_compacted_bytes: i64,
    /// Read, plan and check everything; write nothing. The report has the counts.
    pub dry_run: bool,
    /// Between windows, so the pass is polite to what else uses the store.
    pub pause: Duration,
    /// How many times a swap that found the old file moved on is tried again before the pass gives up.
    pub swap_attempts: u32,
    /// A half-built file written to within this many ms belongs to a pass that is still running (in
    /// another srv on the same store); an older one is a crash's leftover and is discarded.
    pub busy_ms: i64,
    /// An old file that has not been written to for this many ms and ends in an unterminated line ends in
    /// a torn write nobody will finish (the process died mid-line): the swap leaves that fragment out
    /// instead of waiting for it for ever. 0 or less: never.
    pub settle_ms: i64,
    /// The budget for one swap's hold on the store's writer (#49143). A swap that holds (or waits
    /// for) the writer longer than this is counted and named in the pass summary, so a pass that
    /// stops being bounded is visible in the log without a lab.
    pub hold_budget_ms: u64,
    /// The most appended bytes since a pass that [`already_compact`] reads, in chunks off the writer, to see that no
    /// fragment came after it. A harness that streams no `stream_event` lines (every one but Claude's) appends only
    /// lines that are already whole, so a long stretch of them needs no rewrite; a larger gap is built whole.
    pub already_scan_bytes: i64,
    /// A whole-file exchange rewrites every part of the file inside one transaction, so the writer is held for as long
    /// as the file is large. One of a file over `busy_swap_max` bytes is made only once no conversation has been written
    /// for this many ms. 0: never wait.
    pub quiet_ms: i64,
    /// See `quiet_ms`: the largest file exchanged while agents are writing.
    pub busy_swap_max: i64,
    /// The largest file exchanged whole at all, however quiet the store is: a message that arrives during an
    /// exchange waits for it. 0: no limit.
    pub max_running_swap: i64,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            window_bytes: 16 << 20,
            max_window_bytes: 256 << 20,
            quiet_after_bytes: 64 << 20,
            max_tail: 8 << 20,
            max_compacted_bytes: 16 << 20,
            dry_run: false,
            pause: Duration::from_millis(50),
            swap_attempts: 5,
            busy_ms: 10 * 60 * 1000,
            settle_ms: 60 * 60 * 1000,
            hold_budget_ms: 250,
            already_scan_bytes: 1 << 30,
            quiet_ms: 0,
            busy_swap_max: 8 << 20,
            max_running_swap: 0,
        }
    }
}

/// How a zone's pass ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// No `output`, or an empty one.
    Empty,
    /// A pass already made this file compact and nothing has been appended with a fragment since.
    AlreadyCompact,
    /// Dry run: everything was read and checked, nothing written.
    DryRun,
    /// The compact file is `output` now.
    Swapped { new_gen: String },
    /// The file changed under the pass (rewritten, repaired, trimmed); the build was thrown away and
    /// the zone is tried again at the next pass.
    Stale,
    /// The in-place plan disagreed with the file's own line counter (the boundary record no longer
    /// describes it): the whole file is built again in the same pass instead of retrying the plan.
    PlanMismatch,
    /// The appends an in-place rewrite would carry grew past [`Options::max_compacted_bytes`] while
    /// the pass ran (turns were appended during the build): the boundary cannot move in one
    /// transaction that small, so the whole file is built again in the same pass, as a gap that was
    /// too large when the pass started is.
    OverCap,
    /// A check failed or the file could not be read; nothing changed. Counts and positions only.
    Failed(String),
    /// Asked to stop; the half-built file was thrown away.
    Stopped,
    /// Another pass (another srv on the same store) is building this zone's file now.
    Busy,
    /// A large whole-file exchange while agents are writing: left for a pass that finds the store quiet.
    Deferred,
    /// Rewriting the file would give back little: it was read and checked, and recorded as compact as it stands.
    Kept,
    /// Worth rewriting, but over [`Options::max_running_swap`]: left as it is.
    TooLarge,
}


/// Counts for one zone. No content.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Report {
    pub zone: String,
    pub outcome: Outcome,
    pub bytes_before: i64,
    pub bytes_after: i64,
    pub lines_before: u64,
    pub lines_after: u64,
    pub windows: u32,
    pub stats: compact::Stats,
    /// This pass made `output.next` (so it, and only it, deletes it if the pass does not finish).
    pub created_next: bool,
    /// How long the swap held (or waited for) the store's writer, in ms; 0 when there was no swap.
    /// The pass budgets this (#49143).
    pub swap_hold_ms: u64,
}

impl Report {
    fn new(zone: &str) -> Self {
        Self {
            zone: zone.to_string(),
            outcome: Outcome::Empty,
            bytes_before: 0,
            bytes_after: 0,
            lines_before: 0,
            lines_after: 0,
            windows: 0,
            stats: compact::Stats::default(),
            created_next: false,
            swap_hold_ms: 0,
        }
    }
}


/// Whether a stop was asked for.
fn stopped(stop: &AtomicBool) -> bool {
    stop.load(Ordering::Relaxed)
}

/// The old file's state in one snapshot: `(size, gen)`; `None` for no file. A legacy file that was never counted
/// has an empty generation: a dry run plans it all the same, a real pass counts it first.
fn old_state(fs: &FileStore, zone: &str) -> Result<Option<(i64, String)>, String> {
    let file = fs.read_snapshot(|s| s.file(zone, "output")).map_err(|e| format!("read: {e}"))?;
    Ok(file.map(|f| (f.size, f.gen.unwrap_or_default())))
}

/// When `output` was last written, as one snapshot sees it (for a torn tail's settle rule).
fn old_modts(fs: &FileStore, zone: &str) -> Result<i64, String> {
    let file = fs.read_snapshot(|s| s.file(zone, "output")).map_err(|e| format!("read: {e}"))?;
    Ok(file.map_or(0, |f| f.modts))
}

/// Whether `output` has not been written to for `opts.settle_ms`: a reply that has not finished by then will not (its
/// agent stopped), so what is left of it is settled as the end of a turn would settle it. Never when `settle_ms` is 0.
fn idle(fs: &FileStore, zone: &str, opts: &Options) -> bool {
    opts.settle_ms > 0 && old_modts(fs, zone).is_ok_and(|at| at > 0 && agentmux_common::time::now_ms() - at >= opts.settle_ms)
}

/// The zones this process has already warned of a reply that never finished.
static WARNED_STALE: std::sync::LazyLock<std::sync::Mutex<std::collections::HashSet<String>>> =
    std::sync::LazyLock::new(Default::default);

/// Say once per zone (and process) that a pass closed the fragments of a reply that never finished, so the
/// next one is visible. Counts only, no content.
fn warn_stale_once(zone: &str, before: (usize, usize), after: &compact::Stats) {
    let settled = after.interrupted_lines.saturating_sub(before.0) + after.dropped_fragments.saturating_sub(before.1);
    if settled == 0 {
        return;
    }
    let mut seen = WARNED_STALE.lock().unwrap_or_else(|e| e.into_inner());
    if seen.insert(zone.to_string()) {
        tracing::warn!(
            zone = %zone,
            fragments = after.dropped_fragments.saturating_sub(before.1),
            interrupted = after.interrupted_lines.saturating_sub(before.0),
            "history migrate: a reply that never finished was closed (its agent stopped before the end of its turn)"
        );
    }
}

/// Where the compact form already ends in `zone`'s `output`: the byte, the counted lines before it,
/// and the receive-time sidecar's byte for the first record at or after it, from the last pass's
/// done record, when nothing has rewritten the file since (its generation is unchanged; only appends
/// since). `None` when there is no such record: the pass builds the whole file, as the first pass
/// always did.
fn compact_boundary(fs: &FileStore, zone: &str, gen: &str, size: i64) -> Option<(i64, u64, i64)> {
    let done = last_done(fs, zone)?;
    if done.get("gen_after").and_then(Value::as_str) != Some(gen) || done.get("ok") != Some(&Value::Bool(true)) {
        return None;
    }
    // Fragments of a reply that had not finished when the record was written sit before
    // `bytes_after`. An in-place pass reads only the suffix, so it would never revisit them and they
    // would stay in the compact form for good (a whole-file build drops them once the reply's
    // complete line arrives). Build the whole file instead, as every pass did before design 2.
    if done.get("pending_fragments").and_then(Value::as_u64).unwrap_or(0) != 0 {
        return None;
    }
    let covered = done.get("bytes_after").and_then(Value::as_i64)?;
    let lines = done.get("lines_after").and_then(Value::as_u64)?;
    let stamps_at = done.get("stamps_at").and_then(Value::as_i64).unwrap_or(0);
    if covered <= 0 || covered >= size {
        return None;
    }
    // The boundary must be a whole line: the rewrite truncates there.
    match fs.read_bytes_db(zone, "output", covered - 1, 1) {
        Ok(last) if last.as_slice() == b"\n" => {
            // A record written before this build has no `stamps_at`: find the sidecar's byte for the
            // first record at or after the boundary, so the prefix's times are kept (one scan, once
            // per such zone).
            let stamps_at = if stamps_at > 0 { stamps_at } else { sidecar_at(fs, zone, covered).unwrap_or(0) };
            Some((covered, lines, stamps_at))
        }
        _ => None,
    }
}

/// The byte of `zone`'s receive-time sidecar where the first record at or after `covered` starts;
/// the sidecar's size when there is none. A line that is not a record is counted as its bytes.
///
/// Streamed in chunks: a long-lived pane's sidecar reaches tens of megabytes (`stamps.rs`), and this
/// runs once per zone for a done record written before `stamps_at` existed, on the hourly worker.
fn sidecar_at(fs: &FileStore, zone: &str, covered: i64) -> Result<i64, String> {
    const CHUNK: i64 = 1 << 20;
    let Some(state) = fs.line_state(zone, "output.tsidx").map_err(|e| format!("read: {e}"))? else { return Ok(0) };
    if state.size <= 0 {
        return Ok(0);
    }
    let mut at = 0i64;
    let mut buf: Vec<u8> = Vec::new();
    let mut pos = 0i64;
    while pos < state.size {
        let len = CHUNK.min(state.size - pos);
        buf.extend_from_slice(&fs.read_bytes_db(zone, "output.tsidx", pos, len).map_err(|e| format!("read: {e}"))?);
        pos += len;
        // Whole lines only, until the last chunk: a record can straddle two of them.
        let mut used = 0usize;
        for line in buf.split_inclusive(|b| *b == b'\n') {
            if line.last() != Some(&b'\n') && pos < state.size {
                break;
            }
            if let Ok(v) = serde_json::from_str::<Value>(String::from_utf8_lossy(line).trim_end()) {
                if v.get("off").and_then(Value::as_i64).is_some_and(|off| off >= covered) {
                    return Ok(at + used as i64);
                }
            }
            used += line.len();
        }
        buf.drain(..used);
        at += used as i64;
    }
    Ok(state.size)
}

/// The bytes `[pos, pos + len)` of `output`, only if it is still generation `gen`.
fn read_old(fs: &FileStore, zone: &str, gen: &str, pos: i64, len: i64) -> Result<Option<Vec<u8>>, String> {
    fs.read_snapshot(|s| {
        let Some(file) = s.file(zone, "output")? else { return Ok(None) };
        if file.gen.as_deref().unwrap_or("") != gen || file.size < pos + len {
            return Ok(None);
        }
        s.bytes(zone, "output", pos, len)
    })
    .map_err(|e| format!("read: {e}"))
}

/// One receive-time record of the old sidecar: the line at byte `off` was seen at `ms`.
/// Each is `(off, ms, at)`, where `at` is the byte of the sidecar the record starts at. `raw` is whole
/// lines read from byte `from` of the sidecar.
fn parse_stamps(raw: &[u8], from: i64) -> Vec<(i64, i64, i64)> {
    let mut out: Vec<(i64, i64, i64)> = Vec::new();
    let mut at = from;
    for line in String::from_utf8_lossy(raw).split_inclusive('\n') {
        if let Ok(v) = serde_json::from_str::<Value>(line.trim_end()) {
            if let (Some(off), Some(ms)) = (v.get("off").and_then(Value::as_i64), v.get("ms").and_then(Value::as_i64)) {
                out.push((off, ms, at));
            }
        }
        at += line.len() as i64;
    }
    out
}

/// The state of one pass over one zone.
struct Build<'a> {
    fs: &'a FileStore,
    zone: &'a str,
    opts: &'a Options,
    gen: String,
    /// The old file's bytes covered so far (a line boundary).
    pos: i64,
    /// The old file's counted lines covered so far.
    old_lines: u64,
    /// The new file's size and counted lines so far.
    new_size: i64,
    new_lines: u64,
    /// Old receive-time records not yet translated, oldest first.
    stamps: std::collections::VecDeque<(i64, i64, i64)>,
    /// The old sidecar's bytes read so far.
    stamps_read_to: i64,
    stamps_out: Vec<(i64, i64)>,
    hash: Sha256,
    runs: Vec<Run>,
    byte_runs: Vec<ByteRun>,
    report: Report,
}

impl Build<'_> {
    /// Read the old sidecar's records appended since the last read. A sidecar that shrank was replaced;
    /// its records no longer say anything about this file and are dropped.
    fn pull_stamps(&mut self) {
        let Ok(Some(state)) = self.fs.line_state(self.zone, "output.tsidx") else { return };
        if state.size < self.stamps_read_to {
            self.stamps.clear();
            self.stamps_read_to = state.size;
            return;
        }
        let Ok(raw) = self.fs.read_bytes_db(self.zone, "output.tsidx", self.stamps_read_to, state.size - self.stamps_read_to) else { return };
        let whole = raw.iter().rposition(|c| *c == b'\n').map_or(0, |p| p + 1);
        self.stamps.extend(parse_stamps(&raw[..whole], self.stamps_read_to));
        // In an in-place pass the build starts at the compact boundary: records before it describe
        // the prefix, which the map already accounts for, and must not be translated again.
        let floor = self.pos;
        self.stamps.retain(|s| s.0 >= floor);
        self.stamps_read_to += whole as i64;
    }

    /// Where the swap reads the old sidecar from: the first record not yet turned into one of the new
    /// file's (those are for the lines the swap copies), or the end of what was read.
    fn stamps_from(&self) -> i64 {
        self.stamps.front().map_or(self.stamps_read_to, |s| s.2)
    }

    /// Plan, check and append one window of whole lines (the last of them a turn boundary, or the
    /// window is the open end of the file: `end`).
    fn window(&mut self, chunk: &[u8], end: WindowEnd) -> Result<(), String> {
        if let Ok(text) = std::str::from_utf8(chunk) {
            return self.window_text(text, end);
        }
        // A line that is not UTF-8 (a stray byte in a captured line) is kept as it is, byte for byte. The lines
        // around it are planned as windows of their own, with `Open` so that no fragment whose message may
        // continue past the line is dropped.
        let pending_before = self.report.stats.pending_fragments;
        let (mut at, mut from) = (0usize, 0usize);
        for raw in chunk.split_inclusive(|c| *c == b'\n') {
            let to = at + raw.len();
            if std::str::from_utf8(raw).is_err() {
                if from < at {
                    self.window_text(utf8(&chunk[from..at], self.pos)?, WindowEnd::Open)?;
                }
                self.window_raw(raw)?;
                from = to;
            }
            at = to;
        }
        if from < chunk.len() {
            self.window_text(utf8(&chunk[from..], self.pos)?, end)?;
        }
        // A window that ends at a turn boundary (or the end of the file) holds finished history: what a stretch cut off
        // at such a line left pending is planned the same way by every later pass, so it is kept for good and is not
        // "pending". Counted as pending it would keep every later pass from taking only the file's end.
        if end == WindowEnd::Final {
            let stats = &mut self.report.stats;
            stats.orphan_fragments += stats.pending_fragments - pending_before;
            stats.pending_fragments = pending_before;
        }
        Ok(())
    }

    /// One line that is not UTF-8, appended as it is. It is kept (never planned), hashed, and given the receive
    /// times its offset has.
    fn window_raw(&mut self, raw: &[u8]) -> Result<(), String> {
        self.pull_stamps();
        let window_end = self.pos + raw.len() as i64;
        while let Some(&(off, ms, _)) = self.stamps.front() {
            if off >= window_end {
                break;
            }
            self.stamps.pop_front();
            match self.stamps_out.last_mut() {
                Some(last) if last.0 == self.new_size => last.1 = ms,
                _ => self.stamps_out.push((self.new_size, ms)),
            }
        }
        self.hash.update(raw.strip_suffix(b"\n").unwrap_or(raw));
        self.hash.update(b"\n");
        if !self.opts.dry_run {
            self.fs.append_lines(self.zone, NEXT, raw).map_err(|e| format!("write: {e}"))?;
            if !self.stamps_out.is_empty() {
                let stamps: String = self.stamps_out.iter().map(|(off, ms)| format!("{{\"off\":{off},\"ms\":{ms}}}\n")).collect();
                self.fs.append_lines(self.zone, NEXT_TSIDX, stamps.as_bytes()).map_err(|e| format!("write: {e}"))?;
            }
        }
        self.stamps_out.clear();
        self.pos = window_end;
        self.old_lines += 1;
        self.new_size += raw.len() as i64;
        self.new_lines += 1;
        self.report.windows += 1;
        self.report.stats.lines += 1;
        self.report.stats.kept += 1;
        Ok(())
    }

    /// Plan, check and append the whole lines of `text`, valid UTF-8.
    fn window_text(&mut self, text: &str, end: WindowEnd) -> Result<(), String> {
        // Counted lines only, each with the byte offset it starts at.
        let mut lines: Vec<&str> = Vec::new();
        let mut starts: Vec<i64> = Vec::new();
        let mut at = self.pos;
        for raw in text.split_inclusive('\n') {
            let line = raw.strip_suffix('\n').unwrap_or(raw);
            if !is_blank_line(line.as_bytes()) {
                lines.push(line);
                starts.push(at);
            }
            at += raw.len() as i64;
        }
        // The records of the lines just read were written with them (one transaction), so reading the
        // sidecar now, after the window, has every one of them.
        self.pull_stamps();
        let (new_lines, plan) = compact::compact_lines(&lines, end);
        compact::verify(&lines, &new_lines).map_err(|f| format!("window at byte {}: check {f}", self.pos))?;
        // The map: where each old line lands in the new bytes, for the receive times, and the dropped runs.
        let mut new_starts: Vec<i64> = Vec::with_capacity(lines.len());
        let mut cursor = self.new_size;
        let mut synth = plan.synth.iter().peekable();
        let mut run: Option<Run> = None;
        for (i, line) in lines.iter().enumerate() {
            new_starts.push(cursor);
            if plan.actions[i] == compact::Action::Keep {
                if let Some(r) = run.take() {
                    self.runs.push(r);
                }
                cursor += line.len() as i64 + 1;
            } else {
                let r = run.get_or_insert(Run { old_line: self.old_lines + i as u64, dropped: 0, synthesized: 0 });
                r.dropped += 1;
            }
            let mut written = 0;
            while let Some(s) = synth.next_if(|s| s.after == i) {
                cursor += s.line.len() as i64 + 1;
                written += 1;
            }
            // The run ends with the line written for it. Left open, a thought and the reply right behind it were one
            // run, and a place in the reply was sent to before the thought.
            if written > 0 {
                if let Some(mut r) = run.take() {
                    r.synthesized += written;
                    self.runs.push(r);
                }
            }
        }
        if let Some(r) = run.take() {
            self.runs.push(r);
        }
        self.byte_runs.extend(byte_runs_of(&lines, &starts, self.pos, self.pos + text.len() as i64, &plan));
        // Receive times of the lines in this window, at their new offsets (the last record per new offset).
        let window_end = at;
        while let Some(&(off, ms, _)) = self.stamps.front() {
            if off >= window_end {
                break;
            }
            self.stamps.pop_front();
            let idx = starts.partition_point(|s| *s <= off).saturating_sub(1);
            let new_off = new_starts.get(idx).copied().unwrap_or(self.new_size);
            match self.stamps_out.last_mut() {
                // Same new offset as the record before it: the later one is the nearer to the line.
                Some(last) if last.0 == new_off => last.1 = ms,
                _ => self.stamps_out.push((new_off, ms)),
            }
        }
        // Append, hashing what is kept (the conversation sequence, the record's evidence).
        let mut out = String::with_capacity(text.len());
        for l in &new_lines {
            out.push_str(l);
            out.push('\n');
        }
        for (i, l) in lines.iter().enumerate() {
            if plan.actions[i] == compact::Action::Keep {
                self.hash.update(l.as_bytes());
                self.hash.update(b"\n");
            }
        }
        if !self.opts.dry_run && !out.is_empty() {
            append_in_steps(self.fs, self.zone, NEXT, out.as_bytes(), self.opts)?;
            if !self.stamps_out.is_empty() {
                let raw: String = self.stamps_out.iter().map(|(off, ms)| format!("{{\"off\":{off},\"ms\":{ms}}}
")).collect();
                append_in_steps(self.fs, self.zone, NEXT_TSIDX, raw.as_bytes(), self.opts)?;
            }
        }
        self.stamps_out.clear();
        self.pos += text.len() as i64;
        self.old_lines += lines.len() as u64;
        self.new_size += out.len() as i64;
        self.new_lines += new_lines.len() as u64;
        self.report.windows += 1;
        self.report.stats.absorb(&plan.stats);
        Ok(())
    }

    /// The record of this pass, as the lines appended to `output.consol`: the map, then the summary
    /// (small, so that its reader can take the file's last few KiB).
    fn record(&self, old: &SwapBase, new_gen: &str, old_size: i64, tail: &TailCopy, stamps_at: i64) -> Vec<u8> {
        let mut byte_runs = self.byte_runs.clone();
        byte_runs.extend(tail.dropped.iter().copied());
        let map = Map { gen_before: old.gen.clone(), gen_after: new_gen.to_string(), runs: self.runs.clone(), byte_runs }.to_json();
        let done = json!({
            "k": "done", "v": 1, "at": agentmux_common::time::now_ms(),
            "gen_before": old.gen, "gen_after": new_gen,
            "bytes_before": old_size, "bytes_after": self.new_size, "tail_bytes": tail.bytes,
            // The file's size once the swap has copied the live window (blank lines left out).
            "size_after": self.new_size + tail.bytes - tail.dropped.iter().map(|r| r.old_len).sum::<i64>(),
            "lines_before": self.old_lines, "lines_after": self.new_lines,
            // The sidecar's byte where the copied live window's records begin: the next in-place
            // pass truncates there and keeps the prefix's records.
            "stamps_at": stamps_at,
            "dropped_fragments": self.report.stats.dropped_fragments,
            "interrupted_lines": self.report.stats.interrupted_lines,
            "coalesced_chunks": self.report.stats.coalesced_chunks,
            "unproven_fragments": self.report.stats.unproven_fragments,
            "pending_fragments": self.report.stats.pending_fragments,
            "orphan_fragments": self.report.stats.orphan_fragments,
            "sequence_sha256": hex::encode(self.hash.clone().finalize()),
            "ok": true,
        });
        format!("{map}\n{done}\n").into_bytes()
    }
}

/// The bytes of one window that the compact form did not carry over, as runs: dropped fragment lines,
/// blank lines, and the interrupted lines written in place of fragments. `from..to` is the window.
fn byte_runs_of(lines: &[&str], starts: &[i64], from: i64, to: i64, plan: &compact::Plan) -> Vec<ByteRun> {
    let mut out = Vec::new();
    let mut cur: Option<ByteRun> = None;
    let mut at = from;
    let mut synth = plan.synth.iter().peekable();
    for (i, line) in lines.iter().enumerate() {
        if starts[i] > at {
            cur.get_or_insert(ByteRun { old_at: at, old_len: 0, new_len: 0 }).old_len += starts[i] - at;
        }
        let len = line.len() as i64 + 1;
        if plan.actions[i] == compact::Action::Keep {
            out.extend(cur.take());
        } else {
            cur.get_or_insert(ByteRun { old_at: starts[i], old_len: 0, new_len: 0 }).old_len += len;
        }
        while let Some(s) = synth.next_if(|s| s.after == i) {
            cur.get_or_insert(ByteRun { old_at: starts[i] + len, old_len: 0, new_len: 0 }).new_len += s.line.len() as i64 + 1;
        }
        at = starts[i] + len;
    }
    if to > at {
        cur.get_or_insert(ByteRun { old_at: at, old_len: 0, new_len: 0 }).old_len += to - at;
    }
    out.extend(cur);
    out
}

/// The last summary line of `output.consol` (a `"k":"done"` entry), if there is one.
fn last_done(fs: &FileStore, zone: &str) -> Option<Value> {
    last_entry(fs, zone, "done")
}

/// The last line of kind `kind` in the end of `output.consol`.
fn last_entry(fs: &FileStore, zone: &str, kind: &str) -> Option<Value> {
    let size = fs.line_state(zone, CONSOL).ok()??.size;
    let from = (size - 8192).max(0);
    let raw = fs.read_bytes_db(zone, CONSOL, from, size - from).ok()?;
    String::from_utf8_lossy(&raw)
        .lines()
        .rev()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .find(|v| v.get("k").and_then(Value::as_str) == Some(kind))
}

/// What [`already_compact`] found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Compact {
    /// Nothing with a fragment has been appended since a pass made the file compact.
    Yes,
    /// A fragment was appended, no pass has made it compact, or the check could not be made.
    No,
    /// The pass was asked to stop while it read.
    Stopped,
}

/// Whether the zone's `output` was made compact by an earlier pass and nothing with a fragment has
/// been appended since. A cheap check: the file's generation and the bytes past the recorded size,
/// read in chunks (a fragment is a `stream_event` line; a harness that writes none appends only whole
/// lines, however much of them, and its zone is never rebuilt for the amount).
fn already_compact(fs: &FileStore, zone: &str, gen: &str, size: i64, opts: &Options, stop: &AtomicBool) -> Compact {
    let Some(done) = last_done(fs, zone) else { return Compact::No };
    if done.get("gen_after").and_then(Value::as_str) != Some(gen) || done.get("ok") != Some(&Value::Bool(true)) {
        return Compact::No;
    }
    // The file the pass produced ends where it recorded (plus the lines copied from the old end,
    // which it counted in `bytes_after`); what has been appended since must hold no fragment.
    let covered = done.get("bytes_after").and_then(Value::as_i64).unwrap_or(-1);
    if covered < 0 || covered > size {
        return Compact::No;
    }
    if done.get("pending_fragments").and_then(Value::as_u64).unwrap_or(1) != 0 {
        // Fragments of a reply that had not finished when the record was written sit before `covered`, and a
        // later line can finish it, so the file is only compact while it is the one the pass left: the same
        // generation (checked above) and the same size. A reply that never finishes (its agent stopped
        // mid-reply) keeps its fragments pending for good, and a whole-file build over a file nothing was
        // appended to writes the same file again, so it is not made again (#50997). Once the zone has been
        // idle for the settle time, the reply is not going to finish: one more pass settles it (#51011).
        return if left_by_the_pass(&done, covered) == Some(size) && !idle(fs, zone, opts) { Compact::Yes } else { Compact::No };
    }
    no_fragment_between(fs, zone, covered, size, opts, stop)
}

/// The size the file had when the pass that wrote `done` finished: the record's `size_after` (a record
/// written since #50997 has it), else the covered bytes plus the live window the swap copied
/// (`tail_bytes`), which is the size of a file whose copied tail held no blank line.
fn left_by_the_pass(done: &Value, covered: i64) -> Option<i64> {
    done.get("size_after").and_then(Value::as_i64).or_else(|| done.get("tail_bytes").and_then(Value::as_i64).map(|t| covered + t))
}

/// Whether no byte of `output` from `from` to `size` is a fragment line's mark. Read a chunk at a time (a mark
/// may straddle two chunks), looking at the stop flag and pausing `opts.pause` between chunks, as the build windows
/// do, so a long gap neither holds up a shutdown nor reads at full speed. `No` when it holds a mark, when it is longer
/// than `opts.already_scan_bytes`, or when it cannot be read.
fn no_fragment_between(fs: &FileStore, zone: &str, from: i64, size: i64, opts: &Options, stop: &AtomicBool) -> Compact {
    // A Claude fragment, and the chunks of an ACP harness's streamed text (a pass joins runs of them).
    let marks: Vec<&[u8]> = std::iter::once(&b"\"stream_event\""[..]).chain(super::coalesce::MARKS.iter().map(|m| m.as_bytes())).collect();
    let keep = marks.iter().map(|m| m.len()).max().unwrap_or(1) - 1;
    const CHUNK: i64 = 8 << 20;
    if size - from > opts.already_scan_bytes {
        return Compact::No;
    }
    let (mut pos, mut carry) = (from, Vec::<u8>::new());
    while pos < size {
        if stopped(stop) {
            return Compact::Stopped;
        }
        let len = CHUNK.min(size - pos);
        let Ok(bytes) = fs.read_bytes_db(zone, "output", pos, len) else { return Compact::No };
        carry.extend_from_slice(&bytes);
        if marks.iter().any(|mark| carry.windows(mark.len()).any(|w| w == *mark)) {
            return Compact::No;
        }
        carry.drain(..carry.len().saturating_sub(keep));
        pos += len;
        if pos < size && !opts.pause.is_zero() {
            std::thread::sleep(opts.pause);
        }
    }
    Compact::Yes
}

/// Throw away a half-built file and its sidecar.
fn discard(fs: &FileStore, zone: &str) {
    if let Err(e) = fs.delete_files(zone, &[NEXT, NEXT_TSIDX]) {
        tracing::warn!(zone = %zone, error = %e, "history migrate: could not remove the half-built file");
    }
}

/// Make one zone's `output` compact. See the module doc. Safe to call again at any time.
pub fn migrate_zone(fs: &Arc<FileStore>, zone: &str, opts: &Options, stop: &AtomicBool) -> Report {
    let mut report = Report::new(zone);
    report.outcome = match run_zone(fs, zone, opts, stop, &mut report) {
        Ok(o) => o,
        Err(e) => Outcome::Failed(e),
    };
    // Only a build this pass made is this pass's to throw away.
    if report.created_next && !matches!(report.outcome, Outcome::Swapped { .. }) {
        discard(fs, zone);
    }
    report
}

/// `part` as text, or why it is not.
fn utf8(part: &[u8], pos: i64) -> Result<&str, String> {
    std::str::from_utf8(part).map_err(|e| format!("window at byte {pos}: not UTF-8 ({e})"))
}

/// The next window of the old file: whole lines, ending at the last turn boundary in what was read.
/// It grows until it holds one or reaches the end of the file; the end of the file with none is a
/// reply in progress (`false`).
fn next_window(fs: &FileStore, zone: &str, gen: &str, pos: i64, remaining: i64, opts: &Options) -> Result<(Vec<u8>, bool), String> {
    let mut want = opts.window_bytes.min(remaining);
    loop {
        if want == 0 {
            return Ok((Vec::new(), false));
        }
        let bytes = read_old(fs, zone, gen, pos, want)?.ok_or("the file changed while it was read")?;
        let whole = &bytes[..bytes.iter().rposition(|c| *c == b'\n').map_or(0, |p| p + 1)];
        // A line that is not UTF-8 is never a turn boundary: it is kept as it is.
        let (mut cut, mut at) = (None, 0usize);
        for raw in whole.split_inclusive(|c| *c == b'\n') {
            at += raw.len();
            if std::str::from_utf8(raw).is_ok_and(|t| compact::is_turn_boundary(t.trim_end_matches('\n'))) {
                cut = Some(at);
            }
        }
        if let Some(cut) = cut {
            return Ok((bytes[..cut].to_vec(), true));
        }
        if want >= remaining {
            return Ok((whole.to_vec(), false));
        }
        if want >= opts.quiet_after_bytes {
            if let Some(cut) = quiet_cut(whole) {
                return Ok((bytes[..cut].to_vec(), true));
            }
        }
        if want >= opts.max_window_bytes {
            return Err(format!("no turn boundary and no quiet line within {want} bytes after byte {pos}"));
        }
        want = (want * 2).min(remaining).min(opts.max_window_bytes);
    }
}

/// The byte just past the last line of `whole` after which no reply is in flight, for a stretch with no turn
/// boundary. A line that is not UTF-8 is read as a line of no meaning.
fn quiet_cut(whole: &[u8]) -> Option<usize> {
    let mut lines: Vec<&str> = Vec::new();
    let mut ends: Vec<usize> = Vec::new();
    let mut at = 0usize;
    for raw in whole.split_inclusive(|c| *c == b'\n') {
        at += raw.len();
        ends.push(at);
        lines.push(std::str::from_utf8(raw).map_or("", |t| t.trim_end_matches('\n')));
    }
    compact::last_quiet_line(&lines).map(|i| ends[i])
}

fn run_zone(fs: &Arc<FileStore>, zone: &str, opts: &Options, stop: &AtomicBool, report: &mut Report) -> Result<Outcome, String> {
    // A leftover older than a pass takes between two windows is a crash's; a newer one is another
    // pass's, and this zone is left to it. One transaction, so two passes cannot both delete it.
    if !opts.dry_run && !fs.discard_unless_fresh(zone, &[NEXT, NEXT_TSIDX], opts.busy_ms).map_err(|e| format!("discard: {e}"))? {
        return Ok(Outcome::Busy);
    }
    let Some(stat) = fs.stat(zone, "output").map_err(|e| format!("stat: {e}"))? else { return Ok(Outcome::Empty) };
    if stat.size == 0 {
        return Ok(Outcome::Empty);
    }
    // A preview writes nothing, and counting a legacy file writes its epoch: a preview plans a legacy file
    // without counting it (its generation is empty), and a real pass counts it first.
    if !opts.dry_run && !super::counting::ensure_counted(fs, zone, Duration::from_secs(30)) {
        return Err("the file has no line count yet".to_string());
    }
    let Some((size0, gen)) = old_state(fs, zone)? else { return Err("the file has no line count".to_string()) };
    if gen.is_empty() && !opts.dry_run {
        return Err("the file has no line count".to_string());
    }
    report.bytes_before = size0;
    match already_compact(fs, zone, &gen, size0, opts, stop) {
        Compact::Yes => return Ok(Outcome::AlreadyCompact),
        Compact::Stopped => return Ok(Outcome::Stopped),
        Compact::No => {}
    }
    // Design 2: once a pass has made the file compact, only its end is rewritten, from the boundary
    // the done record names (SPEC_TRANSCRIPT_STORE_COMPACT_PASS_HOLD_2026_12_03.md §4). The first
    // pass, and a file rewritten since, builds the whole file as before.
    if let Some((covered, covered_lines, stamps_at)) = compact_boundary(fs, zone, &gen, size0) {
        // A gap larger than one in-place rewrite is built whole instead. Advancing the boundary
        // means truncating at it and appending the compacted turns *and* everything still after
        // them, so a capped rewrite would carry the rest of the gap through the same transaction:
        // the only way to keep one transaction small is not to take it, and the whole-file build
        // (which streams `output.next` and swaps it in) absorbs the gap once, as before design 2.
        if size0 - covered > opts.max_compacted_bytes {
            tracing::info!(
                zone = %zone,
                bytes = size0 - covered,
                cap = opts.max_compacted_bytes,
                "history migrate: the appends since the boundary are over the in-place cap; building the whole file"
            );
            return run_full(fs, zone, opts, stop, report, gen, true);
        }
        // An in-place plan the file's counter disagrees with is not a race: the boundary record is
        // wrong for this file, so building the whole file once re-counts the prefix and writes a
        // fresh boundary. Retrying in place would answer the same way every hour. A build that grew
        // past the cap while it ran needs the same whole-file build: its appends are read again
        // from zero, and the next pass is in place.
        let out = run_in_place(fs, zone, opts, stop, report, gen.clone(), covered, covered_lines, stamps_at)?;
        if matches!(out, Outcome::PlanMismatch | Outcome::OverCap) {
            if !opts.dry_run {
                discard(fs, zone);
                report.created_next = false;
            }
            // After a plan the line counter disagreed with, the file is rewritten: that recounts it.
            let may_keep = out == Outcome::OverCap;
            return run_full(fs, zone, opts, stop, report, gen, may_keep);
        }
        return Ok(out);
    }
    run_full(fs, zone, opts, stop, report, gen, true)
}

/// The build's initial state for a file read from `pos` (`0` for a whole-file build, the compact
/// boundary for an in-place one), with the receive-time sidecar read from `stamps_from`.
fn new_build<'a>(
    fs: &'a FileStore,
    zone: &'a str,
    opts: &'a Options,
    report: &Report,
    gen: String,
    pos: i64,
    lines: u64,
    stamps_from: i64,
) -> Build<'a> {
    Build {
        fs,
        zone,
        opts,
        gen,
        pos,
        old_lines: lines,
        new_size: pos,
        new_lines: lines,
        stamps: Default::default(),
        stamps_read_to: stamps_from.max(0),
        stamps_out: Vec::new(),
        hash: Sha256::new(),
        runs: Vec::new(),
        byte_runs: Vec::new(),
        report: report.clone(),
    }
}

/// Make the pass's half-built file, or say why it may not: `false` when another pass is building it.
fn create_next(fs: &FileStore, zone: &str, opts: &Options, report: &mut Report) -> Result<bool, String> {
    if !opts.dry_run {
        match fs.make_file(zone, NEXT, FileMeta::new(), FileOpts::default()) {
            Ok(()) => report.created_next = true,
            Err(StoreError::AlreadyExists) => return Ok(false),
            Err(e) => return Err(format!("create: {e}")),
        }
        fs.make_file(zone, NEXT_TSIDX, FileMeta::new(), FileOpts::default()).map_err(|e| format!("create: {e}"))?;
    }
    Ok(true)
}

/// Copy the window counters back into the pass's report.
fn finish(report: &mut Report, b: &Build<'_>, out: Outcome) -> Outcome {
    *report = b.report.clone();
    report.bytes_after = b.new_size;
    report.lines_before = b.old_lines;
    report.lines_after = b.new_lines;
    out
}

/// The most the pass appends to a file of its own in one write, so that each hold of the writer is short.
const APPEND_STEP: usize = 1 << 20;
/// The longest a step waits for the callers ahead of it before the pass goes on anyway.
const MAX_YIELD: Duration = Duration::from_secs(2);

/// The pause between two of a pass's steps: `opts.pause`, and longer while anyone waits for the writer.
fn yield_to_others(fs: &FileStore, opts: &Options) {
    std::thread::sleep(opts.pause);
    let since = std::time::Instant::now();
    while fs.waiters() > 0 && since.elapsed() < MAX_YIELD {
        std::thread::sleep(opts.pause.max(Duration::from_millis(1)));
    }
}

/// `bytes` as runs of whole lines of at most `max` bytes; a line longer than `max` is a run of its own.
fn line_steps(mut bytes: &[u8], max: usize) -> impl Iterator<Item = &[u8]> {
    std::iter::from_fn(move || {
        if bytes.is_empty() {
            return None;
        }
        let mut end = bytes.len();
        if end > max {
            let last_in = bytes[..max].iter().rposition(|c| *c == b'\n');
            let cut = last_in.or_else(|| bytes[max..].iter().position(|c| *c == b'\n').map(|p| max + p));
            end = cut.map_or(bytes.len(), |p| p + 1);
        }
        let (step, rest) = bytes.split_at(end);
        bytes = rest;
        Some(step)
    })
}

/// Append whole lines to a file of the pass's own, a step at a time, letting other callers in between.
fn append_in_steps(fs: &FileStore, zone: &str, name: &str, bytes: &[u8], opts: &Options) -> Result<(), String> {
    for step in line_steps(bytes, APPEND_STEP) {
        fs.append_lines(zone, name, step).map_err(|e| format!("write: {e}"))?;
        yield_to_others(fs, opts);
    }
    Ok(())
}

/// Whether a whole-file exchange of a file this large has to wait (`Options::quiet_ms`). A store that cannot say is
/// taken as busy.
fn waits_for_quiet(fs: &FileStore, size: i64, opts: &Options) -> bool {
    opts.quiet_ms > 0 && size > opts.busy_swap_max && fs.output_written_within(opts.quiet_ms).unwrap_or(true)
}

/// Whether a file is too large to be exchanged whole while the server runs (`Options::max_running_swap`).
fn too_large(size: i64, opts: &Options) -> bool {
    opts.max_running_swap > 0 && size > opts.max_running_swap
}

/// Why a finished build is not swapped in: a preview swaps nothing, and a large whole-file exchange waits or, past
/// the limit, is not made.
fn held_back(fs: &FileStore, size: i64, opts: &Options, whole_file: bool) -> Option<Outcome> {
    if opts.dry_run {
        return Some(Outcome::DryRun);
    }
    if !whole_file {
        return None;
    }
    if too_large(size, opts) {
        return Some(Outcome::TooLarge);
    }
    waits_for_quiet(fs, size, opts).then_some(Outcome::Deferred)
}

/// The whole-file build and swap (the first compact pass, or a file rewritten since).
fn run_full(fs: &Arc<FileStore>, zone: &str, opts: &Options, stop: &AtomicBool, report: &mut Report, gen: String, may_keep: bool) -> Result<Outcome, String> {
    if !opts.dry_run && report.bytes_before > opts.busy_swap_max {
        if let Some(out) = keep::measure(fs, zone, opts, stop, report, &gen, may_keep)? {
            return Ok(out);
        }
    }
    if !opts.dry_run && too_large(report.bytes_before, opts) {
        return Ok(Outcome::TooLarge);
    }
    // Asked before the build, so that a file that has to wait is not built only to be thrown away.
    if !opts.dry_run && waits_for_quiet(fs, report.bytes_before, opts) {
        return Ok(Outcome::Deferred);
    }
    if !opts.dry_run && !create_next(fs, zone, opts, report)? {
        return Ok(Outcome::Busy);
    }
    let mut b = new_build(fs, zone, opts, report, gen, 0, 0, 0);
    let mut swap = |b: &mut Build<'_>, old_size: i64| {
        let base = SwapBase { gen: b.gen.clone(), size: b.pos };
        swap_with_record(fs, zone, &base, b, old_size, opts)
    };
    let out = build_windows(fs, zone, opts, stop, &mut b, &mut swap, None)?;
    Ok(finish(report, &b, out))
}

/// The in-place build (design 2): read and compact the turns since `covered`, then keep the file's
/// prefix and rewrite only its end. `covered_lines` is the prefix's counted line count.
fn run_in_place(
    fs: &Arc<FileStore>,
    zone: &str,
    opts: &Options,
    stop: &AtomicBool,
    report: &mut Report,
    gen: String,
    covered: i64,
    covered_lines: u64,
    stamps_at: i64,
) -> Result<Outcome, String> {
    if !opts.dry_run && !create_next(fs, zone, opts, report)? {
        return Ok(Outcome::Busy);
    }
    let mut b = new_build(fs, zone, opts, report, gen, covered, covered_lines, stamps_at);
    let mut swap = |b: &mut Build<'_>, old_size: i64| in_place_with_record(fs, zone, b, old_size, covered, covered_lines, stamps_at, opts);
    let out = build_windows(fs, zone, opts, stop, &mut b, &mut swap, Some(covered))?;
    // A pass that wrote nothing has no counts to report: the work it planned was thrown away.
    if matches!(out, Outcome::AlreadyCompact | Outcome::Stopped | Outcome::Stale | Outcome::PlanMismatch | Outcome::OverCap) {
        return Ok(out);
    }
    Ok(finish(report, &b, out))
}

/// Read windows until nothing that holds a settled turn is left, then hand the live window to
/// `swap`. `in_place_covered`: the boundary an in-place build rewrites from (`Some`), or `None` for
/// a whole-file build. An in-place build that compacted no window has nothing to rewrite, so the
/// zone is already compact as far as this pass can take it.
#[allow(clippy::too_many_arguments)]
fn build_windows(
    fs: &FileStore,
    zone: &str,
    opts: &Options,
    stop: &AtomicBool,
    b: &mut Build<'_>,
    swap: &mut dyn FnMut(&mut Build<'_>, i64) -> Result<SwapOutcome, String>,
    in_place_covered: Option<i64>,
) -> Result<Outcome, String> {
    let mut swaps = 0;
    loop {
        if stopped(stop) {
            return Ok(Outcome::Stopped);
        }
        let Some((size, now_gen)) = old_state(fs, zone)? else { return Ok(Outcome::Stale) };
        if now_gen != b.gen || size < b.pos {
            return Ok(Outcome::Stale);
        }
        // An in-place rewrite truncates at the boundary and appends everything the build consumed
        // after it, so turns appended while the pass runs travel through the transaction too. The
        // cap that let the pass start is rechecked here, on every stat: past it, the caller builds
        // the whole file rather than take one transaction larger than the cap allows.
        if let Some(covered) = in_place_covered {
            if size - covered > opts.max_compacted_bytes {
                tracing::info!(
                    zone = %zone,
                    bytes = size - covered,
                    cap = opts.max_compacted_bytes,
                    "history migrate: the appends grew past the in-place cap while the pass ran; building the whole file"
                );
                return Ok(Outcome::OverCap);
            }
        }
        let remaining = size - b.pos;
        let (chunk, has_boundary) = next_window(fs, zone, &b.gen, b.pos, remaining, opts)?;
        // The end of a zone nothing has been written to for the settle time holds no reply in progress: a reply
        // still without its end is a stopped agent's, and is planned as a finished stretch instead of copied raw
        // for ever (#51011).
        let settle_idle = !has_boundary && !chunk.is_empty() && idle(fs, zone, opts);
        if !has_boundary && remaining <= opts.max_tail && !settle_idle {
            // Everything that holds a finished turn is read: what is left is the live window.
            // An in-place pass that dropped nothing has nothing to rewrite (a reply still in
            // progress is left where it is; the next pass takes it once its turn settles).
            let drops_nothing = b.report.stats.dropped_fragments == 0 && b.report.stats.interrupted_lines == 0 && b.report.stats.coalesced_chunks == 0;
            if in_place_covered.is_some() && drops_nothing {
                return Ok(Outcome::AlreadyCompact);
            }
            if let Some(out) = held_back(fs, size, opts, in_place_covered.is_none()) {
                return Ok(out);
            }
            match swap(b, size)? {
                SwapOutcome::Swapped { new_gen, hold_ms, .. } => {
                    b.report.swap_hold_ms = hold_ms;
                    return Ok(Outcome::Swapped { new_gen });
                }
                SwapOutcome::Stale => return Ok(Outcome::Stale),
                SwapOutcome::PlanMismatch => return Ok(Outcome::PlanMismatch),
                SwapOutcome::NotBuilt => return Err("the built file is not counted".to_string()),
                SwapOutcome::Behind { .. } => {
                    swaps += 1;
                    if swaps >= opts.swap_attempts {
                        return Err("the file keeps growing under the swap".to_string());
                    }
                    yield_to_others(fs, opts);
                    continue;
                }
            }
        }
        if chunk.is_empty() {
            return Err(format!("no whole line at byte {} (a line longer than the window, or an unterminated end)", b.pos));
        }
        if settle_idle {
            let before = (b.report.stats.interrupted_lines, b.report.stats.dropped_fragments);
            b.window(&chunk, WindowEnd::Final)?;
            warn_stale_once(zone, before, &b.report.stats);
        } else if !has_boundary {
            // The end of the file, longer than the live window the pass may copy. A reply there
            // may still continue, so the in-place pass must not advance its boundary past it; the
            // whole-file pass compacts it as Open, as it always did.
            if in_place_covered.is_some() {
                return Ok(Outcome::AlreadyCompact);
            }
            b.window(&chunk, WindowEnd::Open)?;
        } else {
            // A safe cut: a turn boundary (where Open and Final agree), or a quiet line (§8(a),
            // where only Final closes the messages before it).
            b.window(&chunk, WindowEnd::Final)?;
        }
        yield_to_others(fs, opts);
    }
}

/// The live tail the swap copies as it is, but through the line rule of an append: a blank line in it
/// is not carried over, so the map says where those bytes were.
struct TailCopy {
    bytes: i64,
    /// The bytes an append would write (whole lines, blanks left out); the in-place rewrite uses it.
    out: Vec<u8>,
    dropped: Vec<ByteRun>,
}

/// The blank lines of the old file's end, `base.size..old_size`, as the runs the copy leaves out. A
/// tail the swap will not take (longer than `max_tail`, or not readable under `base.gen`) has none:
/// the swap answers `Behind` or `Stale` and the record is not written.
fn tail_copy(fs: &FileStore, zone: &str, base: &SwapBase, old_size: i64, opts: &Options) -> Result<TailCopy, String> {
    let bytes = old_size - base.size;
    let mut dropped = Vec::new();
    if bytes > 0 && bytes <= opts.max_tail {
        if let Some(tail) = read_old(fs, zone, &base.gen, base.size, bytes)? {
            let mut at = base.size;
            for raw in tail.split_inclusive(|b| *b == b'\n') {
                if (raw.ends_with(b"\n") && is_blank_line(raw)) || !raw.ends_with(b"\n") {
                    // A blank line is not carried over; neither is a torn last line the swap leaves out (it
                    // does that only for a file idle for `settle_ms`; otherwise the swap is `Behind`).
                    dropped.push(ByteRun { old_at: at, old_len: raw.len() as i64, new_len: 0 });
                }
                at += raw.len() as i64;
            }
        }
    }
    Ok(TailCopy { bytes, out: Vec::new(), dropped })
}

/// The swap with its record. The record names the new generation, which the new file already has
/// (it was minted when the file was made), so it is read first.
fn swap_with_record(fs: &FileStore, zone: &str, base: &SwapBase, b: &Build<'_>, old_size: i64, opts: &Options) -> Result<SwapOutcome, String> {
    let new_gen = fs
        .line_state(zone, NEXT)
        .map_err(|e| format!("read: {e}"))?
        .and_then(|s| s.counted)
        .map(|c| c.gen)
        .ok_or("the built file is not counted")?;
    let tail = tail_copy(fs, zone, base, old_size, opts)?;
    // Where the live window's receive-time records begin: the built sidecar's size before the swap
    // appends them. The next in-place pass keeps everything before it.
    let stamps_at = fs
        .line_state(zone, NEXT_TSIDX)
        .map_err(|e| format!("read: {e}"))?
        .map_or(0, |s| s.size);
    // The pane's snapshot counts lines of the old file: its position moves through the same map.
    let map = Map { gen_before: base.gen.clone(), gen_after: new_gen.clone(), runs: b.runs.clone(), byte_runs: b.byte_runs.clone() };
    let snapshot = move |bytes: &[u8]| -> Option<Vec<u8>> {
        let mut v: Value = serde_json::from_slice(bytes).ok()?;
        let hwm = v.get("highWaterMark")?.as_u64()?;
        v["highWaterMark"] = json!(map.line(hwm));
        serde_json::to_vec(&v).ok()
    };
    let plan = SwapPlan {
        next: NEXT,
        name: "output",
        renames: vec![SwapRename { from: NEXT_TSIDX, to: "output.tsidx" }],
        drop: vec!["output.idx"],
        records: vec![(CONSOL, b.record(base, &new_gen, old_size, &tail, stamps_at))],
        rewrite: vec![(SNAPSHOT, &snapshot)],
        max_tail: opts.max_tail,
        settle_ms: opts.settle_ms,
        stamps: Some(SwapStamps { old: "output.tsidx", read_to: b.stamps_from() }),
    };
    fs.swap_in_next(zone, base, &plan).map_err(|e| format!("swap: {e}"))
}

/// The in-place rewrite with its record: the compact prefix is kept and only the file's end is
/// rewritten (`SPEC_TRANSCRIPT_STORE_COMPACT_PASS_HOLD_2026_12_03.md` §4). Everything is read here,
/// off the writer; one transaction then truncates and appends.
fn in_place_with_record(
    fs: &FileStore,
    zone: &str,
    b: &Build<'_>,
    old_size: i64,
    covered: i64,
    covered_lines: u64,
    stamps_at: i64,
    opts: &Options,
) -> Result<SwapOutcome, String> {
    let base = SwapBase { gen: b.gen.clone(), size: covered };
    let next = fs.line_state(zone, NEXT).map_err(|e| format!("read: {e}"))?.and_then(|s| s.counted.map(|c| (s.size, c)));
    let Some((next_size, next_counted)) = next else { return Err("the built file is not counted".to_string()) };
    if next_size != b.new_size - covered {
        return Err(format!("the built file is {next_size} bytes, not {}", b.new_size - covered));
    }
    let compacted = if next_size > 0 { fs.read_bytes_db(zone, NEXT, 0, next_size).map_err(|e| format!("read: {e}"))? } else { Vec::new() };
    let new_gen = next_counted.gen;
    let Some((tail, tail_lines)) = normalized_tail(fs, zone, &base.gen, b.pos, old_size, opts)? else {
        return Ok(SwapOutcome::Behind { old_size });
    };
    let mut byte_runs = b.byte_runs.clone();
    byte_runs.extend(tail.dropped.iter().copied());
    let map = Map { gen_before: base.gen.clone(), gen_after: new_gen.clone(), runs: b.runs.clone(), byte_runs };
    // The receive times: the compacted window's are the build's own translation, the live window's
    // move through the map.
    let next_stamps = read_bytes_optional(fs, zone, NEXT_TSIDX)?;
    let tail_stamps = tail_stamp_records(fs, zone, b.stamps_from(), b.pos, old_size, &map)?;
    let mut stamps_append = next_stamps.clone();
    stamps_append.extend_from_slice(tail_stamps.as_bytes());
    let covered_le = (covered as u64).to_le_bytes();
    let (shorten, stamps_at_new) = shorten_plan(
        fs, zone, covered, covered_lines, stamps_at, &new_gen, &next_stamps, &stamps_append, &covered_le,
    )?;
    let record = record_in_place(b, &base, &new_gen, &map, old_size, &tail, stamps_at_new);
    let snapshot_map = map.clone();
    let snapshot = move |bytes: &[u8]| -> Option<Vec<u8>> {
        let mut v: Value = serde_json::from_slice(bytes).ok()?;
        let hwm = v.get("highWaterMark")?.as_u64()?;
        v["highWaterMark"] = json!(snapshot_map.line(hwm));
        serde_json::to_vec(&v).ok()
    };
    let plan = InPlacePlan {
        base,
        old_size,
        kept_lines: covered_lines,
        old_lines: b.old_lines + tail_lines,
        compacted: &compacted,
        tail: &tail.out,
        new_gen: &new_gen,
        shorten,
        drop: vec![NEXT, NEXT_TSIDX],
        rewrite: vec![(SNAPSHOT, &snapshot)],
        records: vec![(CONSOL, record)],
    };
    fs.compact_in_place(zone, "output", &plan).map_err(|e| format!("rewrite: {e}"))
}

/// The live window `[pos, old_size)` as an append writes it: whole lines, blank lines left out (the
/// runs that map them), and a torn last line left out once the file has been idle. `None` when the
/// window must wait (too long, or a torn line still being written). The count is the tail's counted
/// (non-blank) lines, a torn last line included, as the file counter counts them.
fn normalized_tail(
    fs: &FileStore,
    zone: &str,
    gen: &str,
    pos: i64,
    old_size: i64,
    opts: &Options,
) -> Result<Option<(TailCopy, u64)>, String> {
    let bytes = old_size - pos;
    if bytes > opts.max_tail {
        return Ok(None);
    }
    if bytes <= 0 {
        return Ok(Some((TailCopy { bytes: 0, out: Vec::new(), dropped: Vec::new() }, 0)));
    }
    let Some(tail) = read_old(fs, zone, gen, pos, bytes)? else { return Ok(None) };
    let modts = old_modts(fs, zone)?;
    let now = agentmux_common::time::now_ms();
    let mut out = Vec::with_capacity(tail.len());
    let mut dropped = Vec::new();
    let mut lines = 0u64;
    let mut at = pos;
    for raw in tail.split_inclusive(|b| *b == b'\n') {
        let whole = raw.ends_with(b"\n");
        if !is_blank_line(raw) {
            // The counter counts a torn last line too, so the whole old file's count is
            // `old_lines` (the boundary's count plus the windows read) and these.
            lines += 1;
        }
        if !whole {
            // A torn last line is still being written unless the file has been idle for the settle
            // rule; then it is a fragment nobody will finish and it is left out (with its run).
            if opts.settle_ms <= 0 || now - modts < opts.settle_ms {
                return Ok(None);
            }
            dropped.push(ByteRun { old_at: at, old_len: raw.len() as i64, new_len: 0 });
        } else if is_blank_line(raw) {
            dropped.push(ByteRun { old_at: at, old_len: raw.len() as i64, new_len: 0 });
        } else {
            out.extend_from_slice(raw);
        }
        at += raw.len() as i64;
    }
    Ok(Some((TailCopy { bytes, out, dropped }, lines)))
}

/// The receive-time records of the live window, moved to where their lines land: the sidecar's
/// records from `from` (the first the build did not consume) at or after `pos`, through `map`.
fn tail_stamp_records(fs: &FileStore, zone: &str, from: i64, pos: i64, old_size: i64, map: &Map) -> Result<String, String> {
    let Some(state) = fs.line_state(zone, "output.tsidx").map_err(|e| format!("read: {e}"))? else { return Ok(String::new()) };
    if from < 0 || from >= state.size {
        return Ok(String::new());
    }
    let raw = fs.read_bytes_db(zone, "output.tsidx", from, state.size - from).map_err(|e| format!("read: {e}"))?;
    let mut out = String::new();
    for line in String::from_utf8_lossy(&raw).lines() {
        let Ok(v) = serde_json::from_str::<Value>(line) else { continue };
        let (Some(off), Some(ms)) = (v.get("off").and_then(Value::as_i64), v.get("ms").and_then(Value::as_i64)) else { continue };
        if off < pos || off >= old_size {
            continue;
        }
        out.push_str(&format!("{{\"off\":{},\"ms\":{ms}}}\n", map.byte(off)));
    }
    Ok(out)
}

/// The derived files the in-place rewrite shortens: the line index keeps its entries for the kept
/// prefix and is relabelled; the receive-time sidecar keeps its records for the prefix and gets the
/// translated ones after them. Returns the plan and the sidecar byte of the first record for the
/// live window (the next pass starts there).
fn shorten_plan<'a>(
    fs: &FileStore,
    zone: &str,
    covered: i64,
    covered_lines: u64,
    stamps_at: i64,
    new_gen: &'a str,
    next_stamps: &'a [u8],
    stamps_append: &'a [u8],
    index_header: &'a [u8],
) -> Result<(Vec<Shorten<'a>>, i64), String> {
    use crate::backend::blockcontroller::shell::indexing::{index_prefix, IDX_GEN_META};
    let mut shorten = Vec::new();
    // The line index: every entry below `covered` still names a line start, and it is relabelled
    // for the new generation (SPEC... §8(b): truncate-and-extend, not a whole-file rebuild).
    if let Some(prefix) = index_prefix(fs, zone, covered) {
        if prefix.entries == covered_lines {
            shorten.push(Shorten::To {
                name: "output.idx",
                keep: prefix.keep,
                header: index_header,
                meta: vec![(IDX_GEN_META, json!(new_gen))],
                append: &[],
                expected_size: prefix.size,
            });
        }
    }
    // The receive-time sidecar: records for the prefix stay where they are.
    let mut stamps_at_new = 0;
    match fs.line_state(zone, "output.tsidx").map_err(|e| format!("read: {e}"))? {
        Some(state) if stamps_at >= 0 && stamps_at <= state.size => {
            stamps_at_new = stamps_at + next_stamps.len() as i64;
            shorten.push(Shorten::To {
                name: "output.tsidx",
                keep: stamps_at,
                header: &[],
                meta: Vec::new(),
                append: stamps_append,
                expected_size: state.size,
            });
        }
        // A sidecar that no longer lines up with the file is dropped: the times are optional and a
        // rebuild starts it again from the next line.
        state => {
            if state.is_some() {
                shorten.push(Shorten::Drop { name: "output.tsidx" });
            }
        }
    }
    Ok((shorten, stamps_at_new))
}

/// The record of an in-place rewrite: the map for the rewritten end and the same counts the
/// whole-file record carries.
fn record_in_place(b: &Build<'_>, base: &SwapBase, new_gen: &str, map: &Map, old_size: i64, tail: &TailCopy, stamps_at: i64) -> Vec<u8> {
    let done = json!({
        "k": "done", "v": 1, "at": agentmux_common::time::now_ms(),
        "gen_before": base.gen, "gen_after": new_gen,
        "bytes_before": old_size, "bytes_after": b.new_size, "tail_bytes": tail.bytes,
        "size_after": b.new_size + tail.out.len() as i64,
        "lines_before": b.old_lines, "lines_after": b.new_lines,
        "covered_before": base.size, "stamps_at": stamps_at, "scope": "window",
        "dropped_fragments": b.report.stats.dropped_fragments,
        "interrupted_lines": b.report.stats.interrupted_lines,
        "coalesced_chunks": b.report.stats.coalesced_chunks,
        "unproven_fragments": b.report.stats.unproven_fragments,
        "pending_fragments": b.report.stats.pending_fragments,
        "orphan_fragments": b.report.stats.orphan_fragments,
        "sequence_sha256": hex::encode(b.hash.clone().finalize()),
        "ok": true,
    });
    format!("{}\n{done}\n", map.to_json()).into_bytes()
}

/// Every byte of a file, or nothing when it is missing.
fn read_bytes_optional(fs: &FileStore, zone: &str, name: &str) -> Result<Vec<u8>, String> {
    let Some(state) = fs.line_state(zone, name).map_err(|e| format!("read: {e}"))? else { return Ok(Vec::new()) };
    if state.size <= 0 {
        return Ok(Vec::new());
    }
    fs.read_bytes_db(zone, name, 0, state.size).map_err(|e| format!("read: {e}"))
}

/// Run the pass over every zone of the store under `prefix` (`agent:`), one at a time. Returns the
/// reports; a zone's failure never stops the next.
pub fn migrate_all(fs: &Arc<FileStore>, prefix: &str, opts: &Options, stop: &AtomicBool) -> Vec<Report> {
    let mut zones = fs.zone_ids_with_prefix(prefix).unwrap_or_default();
    zones.sort();
    let mut reports = Vec::new();
    for zone in zones {
        if stopped(stop) {
            break;
        }
        if fs.stat(&zone, "output").ok().flatten().is_none() {
            continue;
        }
        let report = migrate_zone(fs, &zone, opts, stop);
        let swapped = matches!(report.outcome, Outcome::Swapped { .. });
        reports.push(report);
        // Yield between swaps, not just between windows: a writer queued behind the swap of one zone
        // gets a turn before the next zone takes the store's writer again (#49143).
        if swapped && !opts.pause.is_zero() {
            std::thread::sleep(opts.pause);
        }
    }
    reports
}

#[path = "migrate_keep.rs"]
mod keep;

#[cfg(test)]
#[path = "migrate_tests.rs"]
mod tests;
