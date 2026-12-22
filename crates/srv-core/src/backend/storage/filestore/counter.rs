// Copyright 2025-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Per-file line counter and generation (Phase 5a-2,
//! SPEC_AGENT_PANE_BOUNDED_LIVE_WINDOW_MIGRATION_2026_09_23.md §6.3.7).
//!
//! A counted file's row carries `gen`, a random nonce, and `lines`, its line
//! count under the reader's rule (`lines.rs`), so `(gen, line)` addresses a
//! transcript record: the same line index never names different content
//! under the same `gen`.
//!
//! The five columns (`gen`, `lines`, `lines_size`, `lines_tail`,
//! `lines_modts`) are one **epoch**: all valid, or all NULL. An epoch starts
//! with a fresh `gen` whenever this code can vouch for the count from byte 0:
//! `make_file` (empty), `write_file` (counts the data) and
//! [`FileStore::init_line_counter`] (scans a file that has none). Appends
//! advance it in the same transaction as the write.
//!
//! Older builds share the global transcript store and write without
//! maintaining the epoch. What they can't avoid is the database's own
//! triggers (`run_filestore_migrations`): any write that changes bytes
//! already in a file — by any connection, any build — bumps `rev`, while
//! appends don't. An epoch records the `rev` it was counted at
//! (`lines_rev`) and the size it covers (`lines_size`):
//!
//! - **Rewritten** (`rev` moved): the counted bytes may have changed. The
//!   epoch is dropped (NULL), never patched, so the next one gets a new `gen`
//!   and no line index is ever reused for different content.
//! - **Only appended to** (`rev` unchanged, the size grew; or just `modts`
//!   moved): the counted bytes are provably the same — anything else would
//!   have bumped `rev` — so the epoch is **caught up**: only the bytes from
//!   the start of its last open line are counted, and `gen` is kept. Every
//!   line keeps its index. This is the normal case while builds are mixed:
//!   an agent running in an older build appends to its shared zone all the
//!   time, and without catching up each of its appends cost a newer reader a
//!   re-count of the whole file and a new `gen` (its index rebuilt with it).
//!
//! (`lines_modts` alone can't prove anything — two writes can share a
//! millisecond, Codex on #3631 — so it only marks an epoch as needing a
//! check.)

use std::sync::Mutex;

use rusqlite::{params, Connection, OptionalExtension, Transaction};

use super::core::{FileStore, PART_DATA_SIZE};
use super::lines::{append_blanks_open_line, count_append, is_blank_line, LineCount};
use crate::backend::storage::error::StoreError;

/// A fresh generation nonce: 16 hex digits (64 random bits).
pub(super) fn new_gen() -> String {
    let mut s = uuid::Uuid::new_v4().simple().to_string();
    s.truncate(16);
    s
}

/// Where a counted file stands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Counted {
    pub gen: String,
    /// Line count; the next complete line appended gets this index.
    pub lines: u64,
}

/// A file's size and, if it is counted, its epoch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LineState {
    pub size: i64,
    pub counted: Option<Counted>,
}

/// Where an append landed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppendPos {
    /// Byte offset of the first appended byte.
    pub offset: i64,
    /// Byte offset where the appended records start: `offset`, or one past
    /// it when [`FileStore::append_lines`] first wrote a `\n` to close a torn
    /// last line. The records themselves are [`normalized_records`] of the
    /// input, so a reader holding those bytes knows exactly where they sit.
    pub records_offset: i64,
    /// `None` when the file is not counted (see the module doc).
    pub counted: Option<CountedAppend>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CountedAppend {
    pub gen: String,
    /// Raw appends: index of the line the first appended byte belongs to
    /// (it may continue an unterminated line). [`FileStore::append_lines`]:
    /// index of the first appended record.
    pub first_line: u64,
    /// Line count after the append.
    pub lines: u64,
}

/// How [`FileStore::append_inner`] treats the data.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum AppendMode {
    /// Append the bytes as given.
    Raw,
    /// Complete, non-blank, `\n`-terminated lines only; a torn tail is closed
    /// first (see [`FileStore::append_lines`]).
    Lines,
}

/// A `db_wave_file` row's size and counter columns.
pub(super) struct Row {
    pub size: i64,
    pub modts: i64,
    /// Random per-row identity (insert trigger); differs across a delete +
    /// re-create even when every other column matches.
    incarnation: Option<Vec<u8>>,
    /// Bumped by every write that rewrites existing bytes (not appends).
    rev: i64,
    gen: Option<String>,
    lines: Option<i64>,
    lines_size: Option<i64>,
    lines_tail: Option<i64>,
    lines_modts: Option<i64>,
    lines_rev: Option<i64>,
}

impl Row {
    /// The epoch, if it is valid: present, and the file has not been written
    /// since by anything that doesn't maintain it.
    pub fn counter(&self) -> Option<(String, LineCount)> {
        let gen = self.gen.clone()?;
        let (lines, tail) = (self.lines?, self.lines_tail?);
        if self.lines_size != Some(self.size)
            || self.lines_rev != Some(self.rev)
            || self.lines_modts != Some(self.modts)
        {
            return None;
        }
        if lines < 0 || tail < 0 || tail > self.size {
            return None;
        }
        Some((gen, LineCount { lines: lines as u64, tail_start: tail as u64 }))
    }

    /// An epoch that is behind but still describes the file's start: nothing
    /// rewrote a byte since it was counted (`rev` unchanged), and the file
    /// only grew past `lines_size`. Such an epoch is caught up, not dropped
    /// (see the module doc). `None` for a missing, torn or rewritten epoch.
    pub fn behind(&self) -> Option<Behind> {
        let gen = self.gen.clone()?;
        let (lines, tail, lines_size) = (self.lines?, self.lines_tail?, self.lines_size?);
        if self.lines_rev != Some(self.rev) {
            return None;
        }
        if lines < 0 || tail < 0 || tail > lines_size || lines_size > self.size {
            return None;
        }
        Some(Behind { gen, count: LineCount { lines: lines as u64, tail_start: tail as u64 }, lines_size })
    }

    /// Whether any counter column is set — an epoch to drop when invalid.
    pub fn has_epoch_columns(&self) -> bool {
        self.gen.is_some()
            || self.lines.is_some()
            || self.lines_size.is_some()
            || self.lines_tail.is_some()
            || self.lines_modts.is_some()
            || self.lines_rev.is_some()
    }

    pub(super) fn state(&self) -> LineState {
        LineState {
            size: self.size,
            counted: self.counter().map(|(gen, c)| Counted { gen, lines: c.lines }),
        }
    }
}

/// The least time between two records of a file's receive-time sidecar
/// (`output.tsidx`). Lines arrive in bursts of hundreds a second, and a replayed
/// line's time has no use below a second ("Batch granularity is deliberate").
const STAMP_MIN_INTERVAL_MS: i64 = 1000;

/// A transcript's counted state as one reader snapshot sees it: where its
/// complete lines end, how many there are, and the epoch they were counted in.
/// What `agent:open_tail` positions a slice by, without writing anything.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TailState {
    pub gen: String,
    pub size: i64,
    pub modts: i64,
    /// Byte offset just past the last complete line (the start of an
    /// unterminated last line, if the file ends in one).
    pub complete_end: i64,
    /// Complete non-blank lines in `[0, complete_end)`.
    pub lines: u64,
}

/// [`TailState`] for `zone_id`/`name`, read-only: a valid epoch is used as it
/// is, and one that is only behind (the file grew past it) is caught up in
/// memory over at most `max_catch_up` bytes, never written back. `None` when
/// there is no usable epoch, the catch-up is longer than that, or it would
/// need a new generation (that is for a writer to mint).
pub(super) fn tail_state_in(
    conn: &Connection,
    zone_id: &str,
    name: &str,
    max_catch_up: i64,
) -> Result<Option<TailState>, StoreError> {
    let Some(row) = read_row(conn, zone_id, name)? else { return Ok(None) };
    if let Some((gen, c)) = row.counter() {
        return Ok(Some(TailState { gen, size: row.size, modts: row.modts, complete_end: c.tail_start as i64, lines: c.lines }));
    }
    let Some(behind) = row.behind() else { return Ok(None) };
    if row.size - behind.count.tail_start as i64 > max_catch_up {
        return Ok(None);
    }
    match catch_up(conn, zone_id, name, &row, &behind)? {
        Some((count, true)) => Ok(Some(TailState {
            gen: behind.gen,
            size: row.size,
            modts: row.modts,
            complete_end: count.tail_start as i64,
            lines: count.lines,
        })),
        _ => Ok(None),
    }
}

/// An epoch that can be caught up ([`Row::behind`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Behind {
    pub gen: String,
    /// The count at `lines_size`.
    pub count: LineCount,
    pub lines_size: i64,
}

/// Whether catching an epoch up over `appended` bytes keeps every counted
/// line's content, so it may keep its generation. Not when the counted
/// prefix ends in an unterminated, counted line that the bytes continue: that
/// line's index would name different content (`abc` → `abcdef`), and if the
/// continuation makes it blank (a split UTF-8 sequence completed into
/// whitespace) the line vanishes and its index is reused for a later record
/// (Codex on #3663). The count is still caught up — under a new generation.
fn catch_up_keeps_gen(open: &[u8], appended: bool) -> bool {
    !appended || open.is_empty() || is_blank_line(open)
}

/// The generation an epoch goes on under after this build appends `data` to a file whose open last line is `open`.
/// A raw append may extend the counted open line, and its position says which line that is. It must not make that
/// line vanish: a cut UTF-8 sequence completed into whitespace turns it blank, and the next record would take the
/// index it had. The count is still exact, so it goes on under a new generation, as a catch-up does over the same
/// bytes ([`catch_up_keeps_gen`]).
fn gen_after_append(gen: &str, open: &[u8], data: &[u8]) -> String {
    if append_blanks_open_line(open, data) {
        new_gen()
    } else {
        gen.to_string()
    }
}

/// The epoch `behind` caught up to `row`'s size, counting only the bytes from
/// its last open line on, and whether it may keep its generation
/// ([`catch_up_keeps_gen`]). `None` if some of those bytes aren't stored yet
/// (a build without transactions is mid-write): nothing is counted from bytes
/// that would only read as zeros.
fn catch_up(conn: &Connection, zone_id: &str, name: &str, row: &Row, behind: &Behind) -> Result<Option<(LineCount, bool)>, StoreError> {
    let tail = behind.count.tail_start as i64;
    let Some(bytes) = read_bytes_exact(conn, zone_id, name, tail, row.size - tail)? else { return Ok(None) };
    let (open, appended) = bytes.split_at((behind.lines_size - tail) as usize);
    let keeps_gen = catch_up_keeps_gen(open, !appended.is_empty());
    Ok(Some((count_append(behind.count, open, behind.lines_size as u64, appended), keeps_gen)))
}

/// Most bytes an append catches an epoch up by inline, in its own write
/// transaction. More than this (an older build appended a lot since this
/// build last counted) is left to [`FileStore::init_line_counter`], which
/// scans outside the lock.
const INLINE_CATCH_UP_MAX: i64 = 1 << 20;

pub(super) fn read_row(conn: &Connection, zone_id: &str, name: &str) -> Result<Option<Row>, StoreError> {
    Ok(conn
        .query_row(
            "SELECT size, modts, gen, lines, lines_size, lines_tail, lines_modts, incarnation, rev, lines_rev
             FROM db_wave_file WHERE zoneid = ?1 AND name = ?2",
            params![zone_id, name],
            |r| {
                Ok(Row {
                    size: r.get(0)?,
                    modts: r.get(1)?,
                    gen: r.get(2)?,
                    lines: r.get(3)?,
                    lines_size: r.get(4)?,
                    lines_tail: r.get(5)?,
                    lines_modts: r.get(6)?,
                    incarnation: r.get(7)?,
                    rev: r.get::<_, Option<i64>>(8)?.unwrap_or(0),
                    lines_rev: r.get(9)?,
                })
            },
        )
        .optional()?)
}

/// SQL fragment clearing the epoch, for writes that can't maintain it.
pub(super) const DROP_EPOCH_SQL: &str =
    "gen = NULL, lines = NULL, lines_size = NULL, lines_tail = NULL, lines_modts = NULL, lines_rev = NULL";

/// Bytes `[offset, offset + len)` of a file, straight from its parts (never
/// the cache). A missing part reads as zeros, as `append_data_at` pads it,
/// except where it is lost content ([`super::parts::lost_reads_blank`]): blank.
pub(super) fn read_bytes(
    conn: &Connection,
    zone_id: &str,
    name: &str,
    offset: i64,
    len: i64,
) -> Result<Vec<u8>, StoreError> {
    Ok(read_bytes_covered(conn, zone_id, name, offset, len)?.0)
}

/// [`read_bytes`], but `None` if any byte of the range is not actually
/// stored — a part missing inside the size the file claims. That is a file
/// mid-write by a build without transactions (it raises `size` before
/// inserting parts, Codex on #3631); the counter must never count bytes that
/// read as zeros only because they aren't there yet. In the shared store's
/// transcript text no such build can write, so a missing part there is lost
/// and reads as blank instead ([`super::parts::lost_reads_blank`]).
pub(super) fn read_bytes_exact(
    conn: &Connection,
    zone_id: &str,
    name: &str,
    offset: i64,
    len: i64,
) -> Result<Option<Vec<u8>>, StoreError> {
    let (bytes, covered) = read_bytes_covered(conn, zone_id, name, offset, len)?;
    Ok((covered == len.max(0) as usize).then_some(bytes))
}

/// A blob column's bytes, borrowed from the row (`row.get::<Vec<u8>>` copies them).
fn blob_ref<'a>(row: &'a rusqlite::Row<'_>, idx: usize) -> rusqlite::Result<&'a [u8]> {
    row.get_ref(idx)?
        .as_blob()
        .map_err(|e| rusqlite::Error::FromSqlConversionFailure(idx, rusqlite::types::Type::Blob, Box::new(e)))
}

/// The tail part an append extends, reused from one append to the next. An
/// append reads the last (partly filled) part, adds to it and writes it back;
/// a fresh 64 KB `Vec` for each of those, thousands of times a minute, was
/// most of the srv heap's churn (SPEC_FILESTORE_APPEND_WITHOUT_COPIES_2026_10_18.md).
/// Appends run one at a time under the connection lock, so one buffer is enough.
static TAIL_SCRATCH: Mutex<Vec<u8>> = Mutex::new(Vec::new());

/// The bytes, and how many of them came from stored parts. A damaged part
/// reads as blank and counts as stored (parts.rs), for every reader here:
/// the snapshot reader, and the counter catching up before it reads.
fn read_bytes_covered(
    conn: &Connection,
    zone_id: &str,
    name: &str,
    offset: i64,
    len: i64,
) -> Result<(Vec<u8>, usize), StoreError> {
    // Rows and frames are read in one snapshot (frames.rs `in_snapshot`).
    super::frames::in_snapshot(conn, || {
        let read = |fill: u8| match read_bytes_covered_rows(conn, zone_id, name, offset, len, fill) {
            Err(StoreError::Sqlite(e)) if super::parts::is_corrupt(&e) => {
                super::parts::read_covered_past_damage(conn, zone_id, name, offset, len, fill)
            }
            other => other,
        };
        let (bytes, covered) = read(0)?;
        let want = len.max(0) as usize;
        if covered == want || !super::parts::lost_reads_blank(conn, name)? {
            return Ok((bytes, covered));
        }
        // Lost content (module doc of `parts.rs`): read again with the gaps blank.
        super::parts::note_lost(zone_id, name);
        Ok((read(b' ')?.0, want))
    })
}

/// [`read_bytes_covered`] in one range query, failing on a damaged part.
fn read_bytes_covered_rows(
    conn: &Connection,
    zone_id: &str,
    name: &str,
    offset: i64,
    len: i64,
    fill: u8,
) -> Result<(Vec<u8>, usize), StoreError> {
    if len <= 0 {
        return Ok((Vec::new(), 0));
    }
    let pds = PART_DATA_SIZE as i64;
    let (first, last) = ((offset / pds) as i32, ((offset + len - 1) / pds) as i32);
    let mut out = vec![fill; len as usize];
    let mut covered = 0usize;
    let mut stmt = conn.prepare_cached(
        "SELECT partidx, data FROM db_file_data
         WHERE zoneid = ?1 AND name = ?2 AND partidx BETWEEN ?3 AND ?4",
    )?;
    let mut rows = stmt.query(params![zone_id, name, first, last])?;
    let mut seen = std::collections::HashSet::new();
    while let Some(row) = rows.next()? {
        let idx: i32 = row.get(0)?;
        seen.insert(idx);
        // Borrowed from SQLite's row, not copied: the caller wants a few bytes
        // (a torn-line check reads one) out of a part that can be 64 KB.
        let data = blob_ref(row, 1)?;
        let part_start = idx as i64 * pds;
        // Overlap of this part's bytes with the requested range.
        let from = offset.max(part_start);
        let to = (offset + len).min(part_start + data.len() as i64);
        if from < to {
            out[(from - offset) as usize..(to - offset) as usize]
                .copy_from_slice(&data[(from - part_start) as usize..(to - part_start) as usize]);
            covered += (to - from) as usize;
        }
    }
    drop(rows);
    // Parts with no row may be in a compressed frame (frames.rs).
    covered += super::frames::fill_range(conn, zone_id, name, offset, &mut out, first, last, &seen)?;
    Ok((out, covered))
}

/// The records [`FileStore::append_lines`] writes for `data`: its complete,
/// non-blank lines, each ending in `\n` (the reader's rule). What a caller
/// publishes alongside an append, so the bytes match what landed at
/// [`AppendPos::records_offset`].
pub fn normalized_records(data: &[u8]) -> Vec<u8> {
    normalize_lines(data, false)
}

/// `data` as complete, non-blank lines, each ending in `\n`; prefixed with a
/// `\n` when `close_tail`, so it can't continue a torn last line.
fn normalize_lines(data: &[u8], close_tail: bool) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len() + 2);
    for line in data.split(|&b| b == b'\n') {
        if !is_blank_line(line) {
            out.extend_from_slice(line);
            out.push(b'\n');
        }
    }
    if close_tail && !out.is_empty() {
        out.insert(0, b'\n');
    }
    out
}

/// How much of a scan's tail [`FileStore::init_line_counter`] re-checks
/// before trusting it.
const INIT_FINGERPRINT_BYTES: i64 = 64;
/// Scan window for [`FileStore::init_line_counter`]; the connection lock is
/// held for one window at a time.
const INIT_SCAN_WINDOW: i64 = 1 << 20;

impl FileStore {
    /// The append behind `append_data_at` and [`Self::append_lines`]: writes
    /// the parts, the size and the counter in one transaction.
    #[track_caller]
    pub(super) fn append_inner(
        &self,
        zone_id: &str,
        name: &str,
        data: &[u8],
        mode: AppendMode,
        now: i64,
    ) -> Result<(AppendPos, i64), StoreError> {
        let (pos, new_size) = self.write_txn(|tx| Self::append_in_tx(tx, zone_id, name, data, mode, now))?;
        // After the commit: a group that is now behind the live tail is the framer's to take (transcript/framer.rs).
        crate::backend::transcript::framer::appended(zone_id, name, pos.offset, new_size);
        Ok((pos, new_size))
    }

    /// One append inside a caller's transaction: parts, size and counter.
    /// Returns where it landed and the new size (equal to the offset when
    /// nothing was written).
    pub(super) fn append_in_tx(
        tx: &Transaction<'_>,
        zone_id: &str,
        name: &str,
        data: &[u8],
        mode: AppendMode,
        now: i64,
    ) -> Result<(AppendPos, i64), StoreError> {
        let row = read_row(tx, zone_id, name)?.ok_or(StoreError::NotFound)?;
        let size = row.size;
        // An epoch another build only appended past is caught up here, in
        // this transaction, and keeps its generation (module doc).
        // Further behind than that is left for `init_line_counter`: this
        // append leaves such an epoch alone (it stays behind, not invalid),
        // rather than dropping what a later scan can still catch up.
        let mut keep_behind = false;
        let counter = match row.counter() {
            Some(c) => Some(c),
            None => match row.behind() {
                Some(b) if size - b.lines_size <= INLINE_CATCH_UP_MAX => match catch_up(tx, zone_id, name, &row, &b)? {
                    Some((count, true)) => Some((b.gen.clone(), count)),
                    // It needs a new generation: left behind for
                    // `init_line_counter`, which starts one — this append
                    // stays uncounted rather than extend the old epoch.
                    Some((_, false)) => {
                        keep_behind = true;
                        None
                    }
                    None => None,
                },
                Some(_) => {
                    keep_behind = true;
                    None
                }
                None => None,
            },
        };

        let normalized;
        let (data, records_offset): (&[u8], i64) = match mode {
            AppendMode::Raw => (data, size),
            AppendMode::Lines => {
                let torn = size > 0 && read_bytes(tx, zone_id, name, size - 1, 1)?[0] != b'\n';
                normalized = normalize_lines(data, torn);
                // The closing `\n` (if any) precedes the records.
                let skip = i64::from(torn && !normalized.is_empty());
                (&normalized, size + skip)
            }
        };
        if data.is_empty() {
            let counted = counter.map(|(gen, c)| CountedAppend { gen, first_line: c.lines, lines: c.lines });
            return Ok((AppendPos { offset: size, records_offset: size, counted }, size));
        }

        // The counter needs the unterminated last line before the append
        // (normally empty: transcript lines end in `\n`).
        // If those bytes aren't all stored (a build without transactions
        // is mid-write), the count can't be advanced: the epoch is
        // dropped below, like any write it can't vouch for.
        let counted_before = match &counter {
            Some((gen, c)) => {
                read_bytes_exact(tx, zone_id, name, c.tail_start as i64, size - c.tail_start as i64)?
                    .map(|open| (gen_after_append(gen, &open, data), *c, open))
            }
            None => None,
        };

        let new_size = size + data.len() as i64;
        // Only line-oriented appends (a transcript, its stamps, a jsonl log) keep
        // slack in the tail row; a raw append stores exactly what it was given.
        let slack = matches!(mode, AppendMode::Lines);
        let start_part = (size / PART_DATA_SIZE as i64) as i32;
        let offset_in_part = (size % PART_DATA_SIZE as i64) as usize;
        let mut data_offset = 0usize;
        let mut current_part = start_part;
        if offset_in_part > 0 {
            // The last part is never framed (frames.rs), but a file's tail
            // must be a row before it is extended, whatever left it otherwise.
            super::frames::unframe(tx, zone_id, name, start_part, start_part)?;
            let to_copy = (PART_DATA_SIZE - offset_in_part).min(data.len());
            // A line-oriented file keeps its tail row longer than its content
            // (parts.rs `tail_capacity`) and takes the new bytes in place: the
            // pages those bytes lie on are written, not the whole part.
            if slack && super::parts::write_in_place(tx, zone_id, name, start_part, offset_in_part, &data[..to_copy])? {
                data_offset = to_copy;
                current_part += 1;
            } else {
            // Keep only the bytes the size covers: anything past it (a
            // torn append by a build without transactions) is not content.
            let mut scratch = TAIL_SCRATCH.lock().unwrap_or_else(|e| e.into_inner());
            let part: &mut Vec<u8> = &mut scratch;
            part.clear();
            // The stored bytes are copied once, into the reused buffer (no row
            // leaves `part` empty, as `unwrap_or_default` did).
            tx.query_row(
                "SELECT data FROM db_file_data WHERE zoneid = ?1 AND name = ?2 AND partidx = ?3",
                params![zone_id, name, start_part],
                |r| {
                    part.extend_from_slice(blob_ref(r, 0)?);
                    Ok(())
                },
            )
            .optional()?;
            // Bytes the size covers but no part holds: in the shared store's
            // transcript they are lost and stay blank, not zeros (a run of NULs
            // reads as one long garbage line).
            let pad = if part.len() < offset_in_part && super::parts::lost_reads_blank(tx, name)? { b' ' } else { 0 };
            part.resize(offset_in_part, pad);
            part.extend_from_slice(&data[..to_copy]);
            data_offset = to_copy;
            if slack && part.len() < PART_DATA_SIZE {
                // Room for the next appends, in place.
                part.resize(super::parts::tail_capacity(part.len()), b' ');
            }
            super::parts::put_tail_part(tx, zone_id, name, current_part, &part[..])?;
            // A part that was stored longer than a part (a torn append) must not
            // leave a big buffer behind.
            if part.capacity() > 2 * PART_DATA_SIZE {
                part.shrink_to(PART_DATA_SIZE);
            }
            current_part += 1;
            }
        }
        while data_offset < data.len() {
            let end = (data_offset + PART_DATA_SIZE).min(data.len());
            if slack && end - data_offset < PART_DATA_SIZE {
                // The new tail of a line-oriented file, with room to grow.
                let mut tail = Vec::with_capacity(super::parts::tail_capacity(end - data_offset));
                tail.extend_from_slice(&data[data_offset..end]);
                tail.resize(tail.capacity(), b' ');
                super::parts::put_part(tx, zone_id, name, current_part, &tail)?;
            } else {
                super::parts::put_part(tx, zone_id, name, current_part, &data[data_offset..end])?;
            }
            data_offset = end;
            current_part += 1;
        }

        let counted = match counted_before {
            Some((gen, before, open)) => {
                let after = count_append(before, &open, size as u64, data);
                let open_counted = !open.is_empty() && !is_blank_line(&open);
                tx.execute(
                    "UPDATE db_wave_file SET size = ?1, modts = ?2, gen = ?7,
                         lines = ?3, lines_size = ?1, lines_tail = ?4, lines_modts = ?2,
                         lines_rev = COALESCE(rev, 0)
                     WHERE zoneid = ?5 AND name = ?6",
                    params![new_size, now, after.lines as i64, after.tail_start as i64, zone_id, name, gen],
                )?;
                // Raw: the first byte may continue the open line. Lines:
                // any open line was closed first (it keeps its index, or
                // was blank and has none), so the first record gets the
                // next index.
                let first_line = match mode {
                    AppendMode::Raw => before.lines - u64::from(open_counted),
                    AppendMode::Lines => before.lines,
                };
                Some(CountedAppend { gen, first_line, lines: after.lines })
            }
            None => {
                if row.has_epoch_columns() && !keep_behind {
                    tracing::warn!(
                        zone = %zone_id, name = %name,
                        "line counter dropped: the file was written, or is mid-write, by a build that doesn't maintain it"
                    );
                    tx.execute(
                        &format!(
                            "UPDATE db_wave_file SET size = ?1, modts = ?2, {DROP_EPOCH_SQL}
                             WHERE zoneid = ?3 AND name = ?4"
                        ),
                        params![new_size, now, zone_id, name],
                    )?;
                } else {
                    tx.execute(
                        "UPDATE db_wave_file SET size = ?1, modts = ?2 WHERE zoneid = ?3 AND name = ?4",
                        params![new_size, now, zone_id, name],
                    )?;
                }
                None
            }
        };
        Ok((AppendPos { offset: size, records_offset, counted }, new_size))
    }

    /// [`Self::append_lines`], plus one receive-time record appended to
    /// `stamp_file` (`output.tsidx`: `{"off":<offset>,"ms":<now>}`), in the
    /// SAME transaction — one commit where the line and its stamp took two
    /// (Phase 5a-3: a transcript event now waits for its writes, so each
    /// commit is latency). No stamp when nothing was appended.
    #[track_caller]
    pub fn append_lines_stamped(
        &self,
        zone_id: &str,
        name: &str,
        data: &[u8],
        stamp_file: &str,
    ) -> Result<AppendPos, StoreError> {
        self.append_lines_stamped_at(zone_id, name, data, stamp_file, agentmux_common::time::now_ms())
    }

    /// Whether a record is due for this sidecar at `now`: none yet from this
    /// store, the last one is old enough, or the clock went backwards.
    fn stamp_due(&self, zone_id: &str, stamp_file: &str, now: i64) -> bool {
        let last = self.last_stamp.lock().unwrap_or_else(|e| e.into_inner());
        match last.get(&(zone_id.to_string(), stamp_file.to_string())) {
            Some(at) => now < *at || now - *at >= STAMP_MIN_INTERVAL_MS,
            None => true,
        }
    }

    /// A record's transaction failed: forget the time noted for it.
    fn forget_stamped(&self, zone_id: &str, stamp_file: &str) {
        self.last_stamp.lock().unwrap_or_else(|e| e.into_inner()).remove(&(zone_id.to_string(), stamp_file.to_string()));
    }

    /// A record was written, in a transaction about to commit, at `now`.
    fn note_stamped(&self, zone_id: &str, stamp_file: &str, now: i64) {
        let mut last = self.last_stamp.lock().unwrap_or_else(|e| e.into_inner());
        if last.len() > 4096 {
            last.clear(); // bounded: the next record per file is simply due
        }
        last.insert((zone_id.to_string(), stamp_file.to_string()), now);
    }

    /// [`Self::append_lines_stamped`] at a given time (tests drive the clock).
    ///
    /// The sidecar gets a record only when the last one for this file is at
    /// least [`STAMP_MIN_INTERVAL_MS`] old (or this store hasn't stamped it yet,
    /// or the line is the file's first, or the sidecar is missing or empty). A line without its own record takes the newest record at or
    /// before it, which `stamps_for` already does, so it is at most that
    /// interval early. A record costs a rewrite of the sidecar's last part
    /// (up to 64 KB) however small it is, which made the sidecar as costly as
    /// the transcript itself.
    #[track_caller]
    pub fn append_lines_stamped_at(
        &self,
        zone_id: &str,
        name: &str,
        data: &[u8],
        stamp_file: &str,
        now: i64,
    ) -> Result<AppendPos, StoreError> {
        let opts_json = serde_json::to_string(&super::FileOpts::default())?;
        // Decided and recorded inside the transaction, which runs under the
        // writer connection: two threads appending to the same sidecar (blocks of
        // one agent share its global zone) cannot both find it due.
        let noted = std::cell::Cell::new(false);
        let written = self.write_txn(|tx| {
            let (pos, new_size) = Self::append_in_tx(tx, zone_id, name, data, AppendMode::Lines, now)?;
            if new_size == pos.offset {
                return Ok((pos, new_size, None));
            }
            // The first line of a file is always stamped, and so is any line
            // when the sidecar is missing or empty (it was deleted or replaced
            // with the transcript): the in-memory clock knows nothing of that.
            let sidecar_empty = read_row(tx, zone_id, stamp_file)?.map_or(true, |r| r.size == 0);
            if !self.stamp_due(zone_id, stamp_file, now) && pos.offset > 0 && !sidecar_empty {
                return Ok((pos, new_size, None));
            }
            // The sidecar is created on first use, like `make_file` (an empty
            // counted file); an existing one is left alone.
            tx.execute(
                "INSERT OR IGNORE INTO db_wave_file (zoneid, name, size, createdts, modts, opts, meta,
                     gen, lines, lines_size, lines_tail, lines_modts, lines_rev)
                 VALUES (?1, ?2, 0, ?3, ?3, ?4, '{}', ?5, 0, 0, 0, ?3, 0)",
                params![zone_id, stamp_file, now, opts_json, new_gen()],
            )?;
            let stamp = format!("{{\"off\":{},\"ms\":{now}}}\n", pos.offset.max(0));
            let (_, stamp_size) = Self::append_in_tx(tx, zone_id, stamp_file, stamp.as_bytes(), AppendMode::Raw, now)?;
            self.note_stamped(zone_id, stamp_file, now);
            noted.set(true);
            Ok((pos, new_size, Some(stamp_size)))
        });
        // A transaction that did not commit wrote no record: the next line is due.
        let (pos, new_size, stamp_size) = match written {
            Ok(v) => v,
            Err(e) => {
                if noted.get() {
                    self.forget_stamped(zone_id, stamp_file);
                }
                return Err(e);
            }
        };
        if new_size > pos.offset {
            self.note_appended(zone_id, name, new_size, now);
        }
        if let Some(size) = stamp_size {
            self.note_appended(zone_id, stamp_file, size, now);
        }
        Ok(pos)
    }

    /// [`Self::append_lines`] with receive-time records the caller already knows, in the same
    /// transaction: each `(off, ms)` is written to `stamp_file` as `{"off":<where the data landed + off>,
    /// "ms":<ms>}`, so the lines of a conversation moved here keep the times they were received at.
    /// `data` must be whole newline-terminated lines (as moved from another file), so the offsets hold.
    ///
    /// Only if no zone of the conversation holds a line yet: `zone_id`, and every zone whose name starts with
    /// `archive_prefix`, are looked at in the transaction that writes. `Ok(None)`: one does, nothing was written. Seeds an agent's conversation from a copy without
    /// landing inside one that another srv began, or two copies both seeding it.
    #[track_caller]
    pub fn append_lines_with_stamps_if_unused(
        &self,
        zone_id: &str,
        name: &str,
        data: &[u8],
        stamp_file: &str,
        stamps: &[(i64, i64)],
        archive_prefix: &str,
    ) -> Result<Option<AppendPos>, StoreError> {
        let now = agentmux_common::time::now_ms();
        let written = self.write_txn(|tx| {
            let used: i64 = tx.query_row(
                "SELECT COUNT(*) FROM db_wave_file WHERE name = ?1 AND size > 0
                   AND (zoneid = ?2 OR substr(zoneid, 1, length(?3)) = ?3)",
                params![name, zone_id, archive_prefix],
                |r| r.get(0),
            )?;
            if used > 0 {
                return Ok(None);
            }
            Ok(Some(Self::append_stamped_in_tx(tx, zone_id, name, data, stamp_file, stamps, now)?))
        })?;
        Ok(self.noted_after_stamped_append(zone_id, name, stamp_file, written, now))
    }

    /// The append and its records, inside a caller's transaction.
    fn append_stamped_in_tx(
        tx: &Transaction<'_>,
        zone_id: &str,
        name: &str,
        data: &[u8],
        stamp_file: &str,
        stamps: &[(i64, i64)],
        now: i64,
    ) -> Result<(AppendPos, i64, Option<i64>), StoreError> {
        let (pos, new_size) = Self::append_in_tx(tx, zone_id, name, data, AppendMode::Lines, now)?;
        if new_size == pos.offset || stamps.is_empty() {
            return Ok((pos, new_size, None));
        }
        let opts_json = serde_json::to_string(&super::FileOpts::default())?;
        tx.execute(
            "INSERT OR IGNORE INTO db_wave_file (zoneid, name, size, createdts, modts, opts, meta,
                 gen, lines, lines_size, lines_tail, lines_modts, lines_rev)
             VALUES (?1, ?2, 0, ?3, ?3, ?4, '{}', ?5, 0, 0, 0, ?3, 0)",
            params![zone_id, stamp_file, now, opts_json, new_gen()],
        )?;
        let records: String = stamps.iter().map(|(off, ms)| format!("{{\"off\":{},\"ms\":{ms}}}\n", pos.offset.max(0) + off)).collect();
        let (_, stamp_size) = Self::append_in_tx(tx, zone_id, stamp_file, records.as_bytes(), AppendMode::Raw, now)?;
        Ok((pos, new_size, Some(stamp_size)))
    }

    /// What the cache is told after a stamped append committed.
    fn noted_after_stamped_append(
        &self,
        zone_id: &str,
        name: &str,
        stamp_file: &str,
        written: Option<(AppendPos, i64, Option<i64>)>,
        now: i64,
    ) -> Option<AppendPos> {
        let (pos, new_size, stamp_size) = written?;
        if new_size > pos.offset {
            self.note_appended(zone_id, name, new_size, now);
        }
        if let Some(size) = stamp_size {
            self.note_appended(zone_id, stamp_file, size, now);
        }
        Some(pos)
    }

    /// Append transcript lines. `data` is normalized to complete, non-blank,
    /// `\n`-terminated lines (the reader's rule), and if the file ends
    /// mid-line (a torn record) a `\n` closes it first: the torn line keeps
    /// its index instead of fusing with the new record, which would make both
    /// unparseable. On a counted file, `first_line` is the first appended
    /// line's index and `lines - first_line` how many were appended.
    #[allow(dead_code)] // wired into the transcript writers in 5a-3
    #[track_caller]
    pub fn append_lines(&self, zone_id: &str, name: &str, data: &[u8]) -> Result<AppendPos, StoreError> {
        let now = agentmux_common::time::now_ms();
        let (pos, new_size) = self.append_inner(zone_id, name, data, AppendMode::Lines, now)?;
        // Blank-only input normalizes to nothing: no write, no cache update.
        if new_size > pos.offset {
            self.note_appended(zone_id, name, new_size, now);
        }
        Ok(pos)
    }

    /// A file's size and epoch, from the database (never the cache).
    #[allow(dead_code)] // read by the transcript RPCs in 5a-3
    #[track_caller]
    pub fn line_state(&self, zone_id: &str, name: &str) -> Result<Option<LineState>, StoreError> {
        self.read_conn(|conn| Ok(read_row(conn, zone_id, name)?.map(|r| r.state())))
    }

    /// Start an epoch for a file that has none (written before this code, or
    /// by an older build): count it from byte 0 and mint a fresh `gen`.
    ///
    /// The scan takes the connection lock one window at a time, so appends
    /// continue meanwhile; the final transaction counts what they added. It
    /// gives up (`Ok(None)`, the file stays uncounted) if the scanned bytes
    /// may have changed underneath it, and returns the existing epoch if
    /// another writer started one first. Cost: one read of the file, once per
    /// epoch.
    #[allow(dead_code)] // called by the transcript RPCs in 5a-3
    #[track_caller]
    pub fn init_line_counter(&self, zone_id: &str, name: &str) -> Result<Option<LineState>, StoreError> {
        match self.init_scan(zone_id, name)? {
            InitScan::Done(state) => Ok(state),
            InitScan::Scanned(scan) => self.init_finish(zone_id, name, scan),
        }
    }

    /// A file's size and epoch, catching up an epoch that is only behind
    /// (another build appended since it was counted; cheap — the appended
    /// bytes) but never starting one from byte 0: a file without a usable
    /// epoch is returned uncounted. For read paths that must not pay a
    /// whole-file scan, but should see the generation an append by an older
    /// build didn't change.
    #[track_caller]
    pub fn catch_up_line_counter(&self, zone_id: &str, name: &str) -> Result<Option<LineState>, StoreError> {
        // The scan decides on the row it reads under its own lock: a separate
        // check first could see an epoch behind, then a rewrite land before
        // the scan reads the row again, and the scan would count from byte 0
        // (ReAgent on #3663).
        match self.init_scan_from(zone_id, name, ScanFrom::CatchUpOnly)? {
            InitScan::Done(state) => Ok(state),
            InitScan::Scanned(scan) => match self.init_finish(zone_id, name, scan)? {
                Some(state) => Ok(Some(state)),
                // Moved or rewritten during the scan: as it is now, uncounted
                // if it can't be caught up.
                None => self.line_state(zone_id, name),
            },
        }
    }

    /// Phase 1 of [`Self::init_line_counter`]: the windowed scan — from byte 0,
    /// or, for an epoch that is only behind, from the start of its last open
    /// line.
    #[track_caller]
    pub(super) fn init_scan(&self, zone_id: &str, name: &str) -> Result<InitScan, StoreError> {
        self.init_scan_from(zone_id, name, ScanFrom::Anywhere)
    }

    /// [`Self::init_scan`], or with [`ScanFrom::CatchUpOnly`] only an epoch
    /// that is behind is scanned; anything else is returned as it is,
    /// uncounted, without reading the file.
    #[track_caller]
    pub(super) fn init_scan_from(&self, zone_id: &str, name: &str, from: ScanFrom) -> Result<InitScan, StoreError> {
        // Read-only, on a pooled reader: the pane line count calls this on every poll while an
        // epoch is behind, and it must not queue behind the history pass's long write (#49143).
        // Each read is its own snapshot, as it was under the connection mutex; the final
        // `init_finish` transaction validates `rev`/`incarnation` before it counts anything.
        let Some(row) = self.read_conn(|conn| read_row(conn, zone_id, name))? else { return Ok(InitScan::Done(None)) };
        if row.counter().is_some() {
            return Ok(InitScan::Done(Some(row.state())));
        }
        let behind = row.behind();
        if behind.is_none() && from == ScanFrom::CatchUpOnly {
            return Ok(InitScan::Done(Some(row.state())));
        }
        // The open line's bytes, which the appended ones continue.
        let open = match &behind {
            Some(b) => {
                let tail = b.count.tail_start as i64;
                self.read_conn(|conn| read_bytes_exact(conn, zone_id, name, tail, b.lines_size - tail))?
            }
            None => Some(Vec::new()),
        };
        let Some(open) = open else { return Ok(InitScan::Done(None)) };
        let base = behind;
        // Kept to decide, once the final size is known, whether the epoch may
        // keep its generation (`catch_up_keeps_gen`).
        let base_open = open.clone();
        let scan_to = row.size;
        let (mut count, mut open, mut pos) = match &base {
            Some(b) => (b.count, open, b.lines_size),
            None => (LineCount { lines: 0, tail_start: 0 }, open, 0i64),
        };
        while pos < scan_to {
            let len = INIT_SCAN_WINDOW.min(scan_to - pos);
            let chunk = self.read_conn(|conn| read_bytes_exact(conn, zone_id, name, pos, len))?;
            // Bytes the file claims but doesn't store yet: not countable.
            let Some(chunk) = chunk else { return Ok(InitScan::Done(None)) };
            count = count_append(count, &open, pos as u64, &chunk);
            match chunk.iter().rposition(|&b| b == b'\n') {
                Some(nl) => open = chunk[nl + 1..].to_vec(),
                None => open.extend_from_slice(&chunk),
            }
            pos += len;
        }
        let fp_len = INIT_FINGERPRINT_BYTES.min(scan_to);
        let fingerprint = self.read_conn(|conn| read_bytes_exact(conn, zone_id, name, scan_to - fp_len, fp_len))?;
        let Some(fingerprint) = fingerprint else { return Ok(InitScan::Done(None)) };
        Ok(InitScan::Scanned(ScanResult {
            scan_to,
            count,
            open,
            fingerprint,
            incarnation: row.incarnation,
            rev: row.rev,
            base,
            base_open,
        }))
    }

    /// Phase 2 of [`Self::init_line_counter`]: validate the scan against the
    /// row as it is now, count what was appended since, and start the epoch,
    /// all in one transaction.
    #[track_caller]
    pub(super) fn init_finish(&self, zone_id: &str, name: &str, scan: ScanResult) -> Result<Option<LineState>, StoreError> {
        let ScanResult { scan_to, count, open, fingerprint, incarnation, rev, base, base_open } = scan;
        let fp_len = fingerprint.len() as i64;
        self.write_txn(|tx| {
            let Some(row) = read_row(tx, zone_id, name)? else { return Ok(None) };
            if row.counter().is_some() {
                return Ok(Some(row.state()));
            }
            // The scanned bytes must still be the file's bytes: the same row
            // (its random incarnation — not deleted and re-created, even
            // within one millisecond, Codex on #3631) and nothing rewritten since the
            // scan began — `rev` is bumped by the database's triggers for any
            // writer, older builds included (review of #3631). Appends don't
            // bump it, and are counted below. The size and tail checks are
            // redundant with `rev`, kept as a second line of defence.
            if row.incarnation != incarnation
                || row.rev != rev
                || row.size < scan_to
                || read_bytes_exact(tx, zone_id, name, scan_to - fp_len, fp_len)?.as_ref() != Some(&fingerprint)
            {
                return Ok(None);
            }
            // Catching up: the epoch scanned from must still be the row's —
            // another instance may have dropped it, or started or caught up
            // one of its own, meanwhile.
            if let Some(b) = &base {
                if row.behind().as_ref() != Some(b) {
                    return Ok(None);
                }
            }
            let Some(appended) = read_bytes_exact(tx, zone_id, name, scan_to, row.size - scan_to)? else {
                return Ok(None);
            };
            let count = count_append(count, &open, scan_to as u64, &appended);
            // A caught-up epoch keeps its generation when every counted line
            // kept its content (`catch_up_keeps_gen`); otherwise, and for a
            // count from byte 0, a new one.
            let gen = match base {
                Some(b) if catch_up_keeps_gen(&base_open, row.size > b.lines_size) => b.gen,
                _ => new_gen(),
            };
            tx.execute(
                "UPDATE db_wave_file SET gen = ?1, lines = ?2, lines_size = ?3, lines_tail = ?4, lines_modts = ?5,
                     lines_rev = COALESCE(rev, 0)
                 WHERE zoneid = ?6 AND name = ?7",
                params![gen, count.lines as i64, row.size, count.tail_start as i64, row.modts, zone_id, name],
            )?;
            Ok(Some(LineState { size: row.size, counted: Some(Counted { gen, lines: count.lines }) }))
        })
    }
}

/// Where [`FileStore::init_scan_from`] may start counting.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ScanFrom {
    /// From byte 0 if need be ([`FileStore::init_line_counter`]).
    Anywhere,
    /// Only by catching up an epoch that is behind
    /// ([`FileStore::catch_up_line_counter`]): never a whole-file scan.
    CatchUpOnly,
}

/// Outcome of [`FileStore::init_scan`].
pub(super) enum InitScan {
    /// Nothing to scan: the file is missing, or already counted.
    Done(Option<LineState>),
    Scanned(ScanResult),
}

/// A finished scan, and the row identity it was taken against.
pub(super) struct ScanResult {
    scan_to: i64,
    count: LineCount,
    open: Vec<u8>,
    fingerprint: Vec<u8>,
    incarnation: Option<Vec<u8>>,
    rev: i64,
    /// The epoch the scan caught up from, if it didn't start at byte 0.
    base: Option<Behind>,
    /// That epoch's open (unterminated) last line, as counted.
    base_open: Vec<u8>,
}
