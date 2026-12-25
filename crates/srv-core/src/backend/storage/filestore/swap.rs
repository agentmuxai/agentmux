// Copyright 2025-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The swap that ends a transcript's migration to the compact form
//! (`SPEC_HISTORY_COMPACT_FORM_ONLY_2026_11_23.md` section 9), and the in-place rewrite the hourly
//! pass uses after it (`SPEC_TRANSCRIPT_STORE_COMPACT_PASS_HOLD_2026_12_03.md` section 4).
//!
//! **The first compact pass builds beside the old file.** A worker builds the compact transcript in
//! the same zone as `output.next` (with its own sidecars). The old file keeps being appended to
//! while the build runs. [`FileStore::swap_in_next`] then does the whole change in ONE transaction:
//! it checks the old file is still what the build read, copies what was appended since (a few
//! lines, as they are), deletes the old file's rows, and renames the built files' rows to the old
//! names. Nothing is copied but that tail: the rows of the new file move, so the write lock is held
//! for the tail and the renames, not for the file.
//!
//! **Every later pass rewrites only the end, in place.** The done record names the byte `output` is
//! compact to; the pass reads from there, compacts the turns that have settled, and
//! [`FileStore::compact_in_place`] keeps that prefix byte for byte, truncates the file at it,
//! appends the compacted turns and the still-raw live window, shortens the derived files for the
//! prefix, and bumps the generation — all in ONE transaction. So a file's bytes may change under
//! one generation's readers only by a later generation: they see the old file or the new one,
//! never a mixture, exactly as for a swap.
//!
//! In both paths the new file keeps a counted epoch (`gen`) that is never the old file's, so a
//! reader holding the old `gen` gets a mismatch and opens again from the tail (`blockfile:read_range`
//! `expect_gen`). A crash before the commit leaves the old file (and, for a build, a half-built
//! `next`, which the worker discards or continues).
//!
//! Everything that reads a file for another purpose — a fork's copy (`copy.rs`), a store repair
//! (`repair.rs`), an archive — reads a committed state, so an in-place rewrite is to them a file
//! that changed between two transactions under a new generation, exactly like a swap. They never
//! see half of one.

use rusqlite::{params, OptionalExtension};

use super::core::FileStore;
use super::counter::AppendMode;
use crate::backend::storage::error::StoreError;

/// The old file as the build last read it. The swap happens only if the file is still this.
#[derive(Debug, Clone)]
pub struct SwapBase {
    /// The old file's counted generation when the build read it.
    pub gen: String,
    /// The byte the build covered up to: where the next line would start. It is a line boundary.
    pub size: i64,
}

/// One file the swap renames over another: `from` becomes `to` and the old `to` is deleted.
#[derive(Debug, Clone, Copy)]
pub struct SwapRename<'a> {
    pub from: &'a str,
    pub to: &'a str,
}

/// What a swap asks for beyond the main file.
#[derive(Default)]
pub struct SwapPlan<'a> {
    /// The built file that becomes the old one (`output.next` for `output`).
    pub next: &'a str,
    /// The file that is replaced.
    pub name: &'a str,
    /// Sidecars renamed over their old ones in the same transaction (`output.next.tsidx` over
    /// `output.tsidx`). A missing `from` just deletes the old `to`.
    pub renames: Vec<SwapRename<'a>>,
    /// Derived files deleted with the old one (`output.idx`: a rebuildable cache of it).
    pub drop: Vec<&'a str>,
    /// Lines appended, raw, to a file of the zone (created if missing) in the same transaction:
    /// the record of what was done (`output.consol`).
    pub records: Vec<(&'a str, Vec<u8>)>,
    /// The most bytes appended to the old file since the build read it that the swap copies. More
    /// than this returns [`SwapOutcome::Behind`] and the worker reads on.
    pub max_tail: i64,
    /// How long, in ms, the old file must have gone unwritten for an unterminated last line to count as a
    /// torn write nobody will finish: the swap then leaves that fragment out of the copy instead of
    /// answering `Behind` for ever. 0 or less: never (an unterminated end is always `Behind`).
    pub settle_ms: i64,
    /// Small files of the zone that hold a position in the old file (the pane's snapshot), each
    /// rewritten in the same transaction by the function: given the bytes it has now, it returns the
    /// bytes to put, or `None` to leave the file. A file that is missing is skipped.
    pub rewrite: Vec<(&'a str, &'a dyn Fn(&[u8]) -> Option<Vec<u8>>)>,
    /// Where the receive times of the copied tail are: the old sidecar and the byte of it the worker
    /// has read up to. Its records for the copied lines move to their new offsets; with none, one
    /// record at the first copied line says it was seen at the swap.
    pub stamps: Option<SwapStamps<'a>>,
}

/// The old receive-time sidecar, for the lines the swap copies.
#[derive(Debug, Clone, Copy)]
pub struct SwapStamps<'a> {
    pub old: &'a str,
    pub read_to: i64,
}

/// How a swap ended. Everything but `Swapped` changes nothing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SwapOutcome {
    /// Done. `tail` is the bytes of the old file's end that were copied across, `old_size` the
    /// size the old file had, `new_gen` the counted generation the file now has, and `hold_ms` how
    /// long the call waited for and held the store's writer (the number the hourly pass budgets:
    /// #49143).
    Swapped { old_size: i64, tail: i64, new_gen: String, hold_ms: u64 },
    /// The old file is not what the build read: another generation (it was rewritten, repaired,
    /// trimmed or swapped), or it shrank. The build is out of date and is thrown away.
    Stale,
    /// The old file grew by more than `max_tail`, or its end is not a whole line yet: read on.
    Behind { old_size: i64 },
    /// The pass's own line count does not agree with the file's counter (see
    /// [`InPlacePlan::old_lines`]): the in-place plan cannot be trusted, so the whole file must be
    /// built again. Nothing was written.
    PlanMismatch,
    /// `next` is missing or has no valid counted epoch: it is not a finished build.
    NotBuilt,
}

impl FileStore {
    /// Delete `names` of a zone in one transaction, unless the first of them was written to within
    /// `fresh_ms` (a build another pass is still making). Returns whether they are gone, which is
    /// the case when they were deleted or were not there.
    #[track_caller]
    pub fn discard_unless_fresh(&self, zone_id: &str, names: &[&str], fresh_ms: i64) -> Result<bool, StoreError> {
        let now = agentmux_common::time::now_ms();
        let gone = self.write_txn(|tx| {
            if let Some(first) = names.first() {
                if let Some(row) = super::counter::read_row(tx, zone_id, first)? {
                    if now - row.modts < fresh_ms {
                        return Ok(false);
                    }
                }
            }
            for name in names {
                delete_rows(tx, zone_id, name)?;
            }
            Ok(true)
        })?;
        if gone {
            self.forget_cached(zone_id, names);
        }
        Ok(gone)
    }

    /// Append `record` to `record_name` only while `name` is still the generation `base.gen`, is at least
    /// `base.size` bytes and ends a line there: one transaction, so the record never describes a file that changed.
    /// `false` when it is not.
    #[track_caller]
    pub fn record_if_unchanged(&self, zone_id: &str, name: &str, base: &SwapBase, record_name: &str, record: &[u8]) -> Result<bool, StoreError> {
        let now = agentmux_common::time::now_ms();
        let opts_json = serde_json::to_string(&super::FileOpts::default())?;
        let written = self.write_txn(|tx| {
            let Some(old) = super::counter::read_row(tx, zone_id, name)? else { return Ok(false) };
            let Some((gen, _)) = old.counter() else { return Ok(false) };
            if gen != base.gen || base.size < 0 || old.size < base.size {
                return Ok(false);
            }
            if base.size > 0 && super::counter::read_bytes_exact(tx, zone_id, name, base.size - 1, 1)?.as_deref() != Some(b"\n") {
                return Ok(false);
            }
            ensure_counted_file(tx, zone_id, record_name, now, &opts_json)?;
            Self::append_in_tx(tx, zone_id, record_name, record, AppendMode::Raw, now)?;
            Ok(true)
        })?;
        if written {
            self.forget_cached(zone_id, &[record_name]);
        }
        Ok(written)
    }

    /// Swap a built `next` file in for `name` in one transaction (see the module doc).
    #[track_caller]
    pub fn swap_in_next(&self, zone_id: &str, base: &SwapBase, plan: &SwapPlan<'_>) -> Result<SwapOutcome, StoreError> {
        debug_assert!(plan.next != plan.name && !plan.drop.contains(&plan.name) && !plan.drop.contains(&plan.next));
        let now = agentmux_common::time::now_ms();
        let opts_json = serde_json::to_string(&super::FileOpts::default())?;
        // The number the hourly pass budgets: from here until the writer is free again (the lock's
        // wait, the body, and the commit). #49143.
        let started = std::time::Instant::now();
        let outcome = self.write_txn(|tx| {
            let Some(old) = super::counter::read_row(tx, zone_id, plan.name)? else { return Ok(SwapOutcome::Stale) };
            // `counter()` is the epoch only while nothing has rewritten the file's bytes.
            let Some((gen, _)) = old.counter() else { return Ok(SwapOutcome::Stale) };
            if gen != base.gen || old.size < base.size || base.size < 0 {
                return Ok(SwapOutcome::Stale);
            }
            // The build must end on a line boundary of the old file.
            if base.size > 0 {
                let last = super::counter::read_bytes_exact(tx, zone_id, plan.name, base.size - 1, 1)?;
                if last.as_deref() != Some(b"\n") {
                    return Ok(SwapOutcome::Stale);
                }
            }
            let Some(next_row) = super::counter::read_row(tx, zone_id, plan.next)? else { return Ok(SwapOutcome::NotBuilt) };
            if next_row.counter().is_none() {
                return Ok(SwapOutcome::NotBuilt);
            }
            let Some(tail) = copy_tail_in_tx(tx, zone_id, plan, base, old.size, old.modts, now, &opts_json)? else {
                return Ok(SwapOutcome::Behind { old_size: old.size });
            };
            // Deletes first, then renames: a rename onto a name that still exists would collide.
            let mut gone: Vec<&str> = vec![plan.name];
            gone.extend(plan.drop.iter().copied());
            gone.extend(plan.renames.iter().map(|r| r.to));
            for name in &gone {
                delete_rows(tx, zone_id, name)?;
            }
            rename_rows(tx, zone_id, plan.next, plan.name)?;
            for r in &plan.renames {
                rename_rows(tx, zone_id, r.from, r.to)?;
            }
            for (name, f) in &plan.rewrite {
                let Some(row) = super::counter::read_row(tx, zone_id, name)? else { continue };
                let Some(bytes) = super::counter::read_bytes_exact(tx, zone_id, name, 0, row.size)? else { continue };
                if let Some(new) = f(&bytes) {
                    Self::replace_content_in(tx, zone_id, name, &new, now)?;
                }
            }
            for (name, bytes) in &plan.records {
                ensure_counted_file(tx, zone_id, name, now, &opts_json)?;
                Self::append_in_tx(tx, zone_id, name, bytes, AppendMode::Raw, now)?;
            }
            keep_write_time(tx, zone_id, plan.name, old.modts)?;
            let new_gen = super::counter::read_row(tx, zone_id, plan.name)?
                .and_then(|r| r.counter())
                .map(|(gen, _)| gen)
                .ok_or_else(|| StoreError::Other(format!("{zone_id}/{}: no counted epoch after the swap", plan.name)))?;
            // `hold_ms` is filled in below, once the writer is free again: inside the transaction
            // there is nothing to measure it with.
            Ok(SwapOutcome::Swapped { old_size: old.size, tail, new_gen, hold_ms: 0 })
        })?;
        let hold_ms = started.elapsed().as_millis() as u64;
        let outcome = match outcome {
            SwapOutcome::Swapped { old_size, tail, new_gen, .. } => {
                SwapOutcome::Swapped { old_size, tail, new_gen, hold_ms }
            }
            other => other,
        };
        if matches!(outcome, SwapOutcome::Swapped { .. }) {
            let mut forget: Vec<&str> = vec![plan.name, plan.next];
            forget.extend(plan.drop.iter().copied());
            forget.extend(plan.renames.iter().flat_map(|r| [r.from, r.to]));
            forget.extend(plan.records.iter().map(|(n, _)| *n));
            forget.extend(plan.rewrite.iter().map(|(n, _)| *n));
            self.forget_cached(zone_id, &forget);
        }
        Ok(outcome)
    }
}

/// The in-place rewrite's plan: the file's compact prefix is kept and its end replaced
/// (`SPEC_TRANSCRIPT_STORE_COMPACT_PASS_HOLD_2026_12_03.md` section 4, design 2).
pub struct InPlacePlan<'a> {
    /// The file as the pass read it: its generation and the byte its compact prefix ends at.
    pub base: SwapBase,
    /// The size the pass read everything from. The file must still be this (nothing appended in
    /// between), or the rewrite answers [`SwapOutcome::Behind`] and the pass reads its tail again.
    pub old_size: i64,
    /// Counted lines before `base.size`: the kept prefix's line count.
    pub kept_lines: u64,
    /// The pass's own count of the whole old file: `kept_lines` plus every counted line from the
    /// boundary to `old_size`, as the pass read the end. The rewrite seeds the counter with
    /// `kept_lines`, so it must equal the file counter's `lines` exactly; a mismatch (a bug in the
    /// pass, or a boundary record that no longer describes the file) is [`SwapOutcome::PlanMismatch`].
    pub old_lines: u64,
    /// The compact bytes of the turns settled since the last pass, complete lines.
    pub compacted: &'a [u8],
    /// The live window, complete lines; a blank line in it is dropped as every line append drops
    /// one, and is in the caller's map.
    pub tail: &'a [u8],
    /// The generation the file gets.
    pub new_gen: &'a str,
    /// Derived files to shorten for the kept prefix (the line index, the receive-time sidecar).
    pub shorten: Vec<Shorten<'a>>,
    /// Files to remove in the same transaction (the pass's half-built `output.next`).
    pub drop: Vec<&'a str>,
    /// Small files whose content follows the map (the pane's snapshot).
    pub rewrite: Vec<(&'a str, &'a dyn Fn(&[u8]) -> Option<Vec<u8>>)>,
    /// The record of this pass (`output.consol`).
    pub records: Vec<(&'a str, Vec<u8>)>,
}

/// A derived file's part in an in-place rewrite: its records for the kept prefix are still true.
pub enum Shorten<'a> {
    /// Keep `keep` bytes, write `header` (if any) at offset 0, set `meta`, then append `append` —
    /// only if the file is still `expected_size` bytes.
    To {
        name: &'a str,
        keep: i64,
        header: &'a [u8],
        meta: Vec<(&'a str, serde_json::Value)>,
        append: &'a [u8],
        expected_size: i64,
    },
    /// Remove it: it cannot be shortened, and it is derived (a rebuildable cache).
    Drop { name: &'a str },
}

impl FileStore {
    /// Rewrite the end of `zone_id`'s `name` in place, in one transaction (see the module doc):
    /// truncate it at `plan.base.size`, append the compacted turns and the live window, shorten or
    /// drop the derived files in `plan.shorten`, rewrite the small files in `plan.rewrite`, and
    /// append `plan.records`. The file gets `plan.new_gen`.
    #[track_caller]
    pub fn compact_in_place(&self, zone_id: &str, name: &str, plan: &InPlacePlan<'_>) -> Result<SwapOutcome, StoreError> {
        let now = agentmux_common::time::now_ms();
        let started = std::time::Instant::now();
        let outcome = self.write_txn(|tx| {
            let Some(old) = super::counter::read_row(tx, zone_id, name)? else { return Ok(SwapOutcome::Stale) };
            let Some((gen, count)) = old.counter() else { return Ok(SwapOutcome::Stale) };
            if gen != plan.base.gen || plan.base.size < 0 || plan.base.size > old.size {
                return Ok(SwapOutcome::Stale);
            }
            // What the pass read is no longer the file's end: it reads its tail again.
            if old.size != plan.old_size {
                return Ok(SwapOutcome::Behind { old_size: old.size });
            }
            // The kept prefix ends a whole line, and holds at least the lines the pass was told.
            if plan.base.size > 0 {
                let last = super::counter::read_bytes_exact(tx, zone_id, name, plan.base.size - 1, 1)?;
                if last.as_deref() != Some(b"\n") {
                    return Ok(SwapOutcome::Stale);
                }
            }
            // The counter seeds the kept prefix with `kept_lines`, so it must be the prefix's exact
            // line count. Splitting the file's count at an arbitrary byte would mean reading the
            // prefix, the bytes this rewrite exists to leave alone; instead the pass counted on from
            // the boundary, and its total must be the counter's. A mismatch means the boundary
            // record the plan came from is wrong, and the whole file is built instead.
            if count.lines != plan.old_lines {
                return Ok(SwapOutcome::PlanMismatch);
            }
            Self::in_place_body_in_tx(tx, zone_id, name, plan, now)?;
            keep_write_time(tx, zone_id, name, old.modts)?;
            Ok(SwapOutcome::Swapped { old_size: old.size, tail: plan.tail.len() as i64, new_gen: plan.new_gen.to_string(), hold_ms: 0 })
        })?;
        let hold_ms = started.elapsed().as_millis() as u64;
        let outcome = match outcome {
            SwapOutcome::Swapped { old_size, tail, new_gen, .. } => SwapOutcome::Swapped { old_size, tail, new_gen, hold_ms },
            other => other,
        };
        if matches!(outcome, SwapOutcome::Swapped { .. }) {
            let mut forget: Vec<&str> = vec![name];
            forget.extend(plan.drop.iter().copied());
            forget.extend(plan.rewrite.iter().map(|(n, _)| *n));
            forget.extend(plan.records.iter().map(|(n, _)| *n));
            for s in &plan.shorten {
                match s {
                    Shorten::To { name, .. } | Shorten::Drop { name } => forget.push(name),
                }
            }
            self.forget_cached(zone_id, &forget);
        }
        Ok(outcome)
    }

    /// [`FileStore::compact_in_place`] after the base is verified: shorten or drop the derived files,
    /// truncate the file at the boundary, seed its counter with the kept prefix's count, append the
    /// compacted turns and the live window, then write the small files and records that follow it.
    fn in_place_body_in_tx(
        tx: &rusqlite::Transaction<'_>,
        zone_id: &str,
        name: &str,
        plan: &InPlacePlan<'_>,
        now: i64,
    ) -> Result<(), StoreError> {
        for s in &plan.shorten {
            match s {
                Shorten::To { name: derived, keep, header, meta, append, expected_size } => {
                    let applied = super::replace::shorten_derived_in_tx(
                        tx, zone_id, derived, *keep, header, meta, name, &plan.base.gen, Some(*expected_size),
                    )?;
                    if applied {
                        if !append.is_empty() {
                            Self::append_in_tx(tx, zone_id, derived, append, AppendMode::Raw, now)?;
                        }
                    } else {
                        // The derived file changed under the pass (its size) or no longer describes
                        // this file. Keeping it would leave records for bytes the rewrite replaced,
                        // and the done record's `stamps_at` would name a sidecar layout that no
                        // longer exists. It is a derived cache: drop it and let its reader rebuild it
                        // (the line index) or restart it at the next append (the receive times).
                        super::replace::delete_file_rows_in_tx(tx, zone_id, derived)?;
                    }
                }
                Shorten::Drop { name: derived } => {
                    super::replace::delete_file_rows_in_tx(tx, zone_id, derived)?;
                }
            }
        }
        super::replace::truncate_parts_in(tx, zone_id, name, plan.base.size)?;
        // Seed the epoch for the kept prefix; the ordinary line append then advances it, so the
        // count, the open line and the `rev` guard are the ones every other writer keeps.
        tx.execute(
            "UPDATE db_wave_file SET size = ?1, modts = ?2, gen = ?3, lines = ?4, lines_size = ?1,
                 lines_tail = ?1, lines_modts = ?2, lines_rev = COALESCE(rev, 0)
             WHERE zoneid = ?5 AND name = ?6",
            params![plan.base.size, now, plan.new_gen, plan.kept_lines as i64, zone_id, name],
        )?;
        let mut appended = Vec::with_capacity(plan.compacted.len() + plan.tail.len());
        appended.extend_from_slice(plan.compacted);
        appended.extend_from_slice(plan.tail);
        let (_, new_size) = Self::append_in_tx(tx, zone_id, name, &appended, AppendMode::Lines, now)?;
        if new_size != plan.base.size + appended.len() as i64 {
            return Err(StoreError::Other(format!(
                "{zone_id}/{name}: the in-place append wrote {} bytes, not {}",
                new_size - plan.base.size,
                appended.len()
            )));
        }
        for (fname, f) in &plan.rewrite {
            let Some(row) = super::counter::read_row(tx, zone_id, fname)? else { continue };
            let Some(bytes) = super::counter::read_bytes_exact(tx, zone_id, fname, 0, row.size)? else { continue };
            if let Some(new) = f(&bytes) {
                Self::replace_content_in(tx, zone_id, fname, &new, now)?;
            }
        }
        for (rname, bytes) in &plan.records {
            ensure_counted_file(tx, zone_id, rname, now, &serde_json::to_string(&super::FileOpts::default())?)?;
            Self::append_in_tx(tx, zone_id, rname, bytes, AppendMode::Raw, now)?;
        }
        for gone in &plan.drop {
            super::replace::delete_file_rows_in_tx(tx, zone_id, gone)?;
        }
        Ok(())
    }
}

/// Copy what the old file gained since the build onto `next`, with the receive-time records of those
/// lines. `Ok(Some(tail))` is the old file's bytes past `base.size`; `Ok(None)` means the swap must
/// wait (`Behind`: more than `max_tail`, or an unterminated last line still being written).
fn copy_tail_in_tx(
    tx: &rusqlite::Transaction<'_>,
    zone_id: &str,
    plan: &SwapPlan<'_>,
    base: &SwapBase,
    old_size: i64,
    old_modts: i64,
    now: i64,
    opts_json: &str,
) -> Result<Option<i64>, StoreError> {
    let tail = old_size - base.size;
    if tail > plan.max_tail {
        return Ok(None);
    }
    let mut bytes = if tail > 0 {
        super::counter::read_bytes_exact(tx, zone_id, plan.name, base.size, tail)?
            .ok_or_else(|| StoreError::Other(format!("{zone_id}/{}: tail {}..{} not stored", plan.name, base.size, old_size)))?
    } else {
        Vec::new()
    };
    if bytes.last().is_some_and(|b| *b != b'\n') {
        // An unterminated last line is still being written, unless the file has not been written to for
        // `settle_ms`: then it is a torn write nobody will finish, and it is left out of the copy.
        if plan.settle_ms <= 0 || now - old_modts < plan.settle_ms {
            return Ok(None);
        }
        let whole = bytes.iter().rposition(|b| *b == b'\n').map_or(0, |i| i + 1);
        bytes.truncate(whole);
    }
    if !bytes.is_empty() {
        let (pos, _) = FileStore::append_in_tx(tx, zone_id, plan.next, &bytes, AppendMode::Lines, now)?;
        if let Some(rename) = plan.renames.iter().find(|r| r.to.ends_with(".tsidx")) {
            // A tail with no record of its own keeps the time of the record before it, which is how
            // an unstamped line is read; a time is made up only for a file with no records at all.
            let covered = super::counter::read_row(tx, zone_id, rename.from)?.is_some_and(|r| r.size > 0);
            let stamps = tail_stamps(tx, zone_id, plan.stamps, base.size, &bytes, pos.offset, now, covered)?;
            if !stamps.is_empty() {
                ensure_counted_file(tx, zone_id, rename.from, now, opts_json)?;
                FileStore::append_in_tx(tx, zone_id, rename.from, stamps.as_bytes(), AppendMode::Raw, now)?;
            }
        }
    }
    Ok(Some(tail))
}

/// The receive-time records for the lines copied across: the old sidecar's records from `read_to`
/// that fall in the copied bytes, moved to the offset their line has in the new file (the last
/// record of each line wins). With none, and no record before them in the new sidecar (`covered`), one
/// record at the first copied line, at `now`; with none and a record before, nothing.
/// `tail` holds the bytes copied, which began at `old_at` in the old file and now start at `new_at`.
fn tail_stamps(
    tx: &rusqlite::Transaction<'_>,
    zone_id: &str,
    stamps: Option<SwapStamps<'_>>,
    old_at: i64,
    tail: &[u8],
    new_at: i64,
    now: i64,
    covered: bool,
) -> Result<String, StoreError> {
    // Where each counted line of the tail starts, in the old file and in the new one (blank lines go).
    let mut starts: Vec<(i64, i64)> = Vec::new();
    let (mut old_off, mut new_off) = (old_at, new_at.max(0));
    for raw in tail.split_inclusive(|b| *b == b'\n') {
        let line = raw.strip_suffix(b"\n").unwrap_or(raw);
        if !super::lines::is_blank_line(line) {
            starts.push((old_off, new_off));
            new_off += raw.len() as i64;
        }
        old_off += raw.len() as i64;
    }
    let mut out: Vec<(i64, i64)> = Vec::new();
    if let Some(SwapStamps { old, read_to }) = stamps {
        let size = super::counter::read_row(tx, zone_id, old)?.map_or(0, |r| r.size);
        if read_to >= 0 && size > read_to {
            let raw = super::counter::read_bytes_exact(tx, zone_id, old, read_to, size - read_to)?.unwrap_or_default();
            for line in String::from_utf8_lossy(&raw).lines() {
                let Ok(v) = serde_json::from_str::<serde_json::Value>(line) else { continue };
                let (Some(off), Some(ms)) = (v.get("off").and_then(|v| v.as_i64()), v.get("ms").and_then(|v| v.as_i64())) else { continue };
                if off < old_at {
                    continue;
                }
                let i = starts.partition_point(|s| s.0 <= off);
                let Some(&(_, at)) = i.checked_sub(1).and_then(|i| starts.get(i)) else { continue };
                match out.last_mut() {
                    Some(last) if last.0 == at => last.1 = ms,
                    _ => out.push((at, ms)),
                }
            }
        }
    }
    if out.is_empty() && !covered {
        out.push((starts.first().map_or(new_at.max(0), |s| s.1), now));
    }
    Ok(out.iter().map(|(off, ms)| format!("{{\"off\":{off},\"ms\":{ms}}}\n")).collect())
}

/// An empty counted file if `name` is missing, as `make_file` makes one.
fn ensure_counted_file(tx: &rusqlite::Transaction<'_>, zone_id: &str, name: &str, now: i64, opts_json: &str) -> Result<(), StoreError> {
    tx.execute(
        "INSERT OR IGNORE INTO db_wave_file (zoneid, name, size, createdts, modts, opts, meta,
             gen, lines, lines_size, lines_tail, lines_modts, lines_rev)
         VALUES (?1, ?2, 0, ?3, ?3, ?4, '{}', ?5, 0, 0, 0, ?3, 0)",
        params![zone_id, name, now, opts_json, super::counter::new_gen()],
    )?;
    Ok(())
}

fn delete_rows(tx: &rusqlite::Transaction<'_>, zone_id: &str, name: &str) -> Result<(), StoreError> {
    tx.execute("DELETE FROM db_wave_file WHERE zoneid = ?1 AND name = ?2", params![zone_id, name])?;
    tx.execute("DELETE FROM db_file_data WHERE zoneid = ?1 AND name = ?2", params![zone_id, name])?;
    super::frames::delete_frames(tx, zone_id, Some(name))?;
    Ok(())
}

/// Put `name`'s write time back to `modts`, the one it had before a compaction rewrote it: the rewrite says nothing new.
/// `modts` is read as the conversation's last activity, and [`FileStore::output_written_within`] holds large exchanges
/// back while one is recent. `lines_modts` moves with it, so the line count stays valid.
fn keep_write_time(tx: &rusqlite::Transaction<'_>, zone_id: &str, name: &str, modts: i64) -> Result<(), StoreError> {
    tx.execute(
        "UPDATE db_wave_file SET modts = ?1, lines_modts = CASE WHEN lines_modts = modts THEN ?1 ELSE lines_modts END
         WHERE zoneid = ?2 AND name = ?3",
        params![modts, zone_id, name],
    )?;
    Ok(())
}

/// Rename a file's rows (parts, frames, row) without copying them. A missing `from` does nothing.
fn rename_rows(tx: &rusqlite::Transaction<'_>, zone_id: &str, from: &str, to: &str) -> Result<(), StoreError> {
    let exists = tx
        .query_row("SELECT 1 FROM db_wave_file WHERE zoneid = ?1 AND name = ?2", params![zone_id, from], |_| Ok(()))
        .optional()?
        .is_some();
    if !exists {
        return Ok(());
    }
    tx.execute("UPDATE db_file_data SET name = ?1 WHERE zoneid = ?2 AND name = ?3", params![to, zone_id, from])?;
    tx.execute("UPDATE db_file_frame SET name = ?1 WHERE zoneid = ?2 AND name = ?3", params![to, zone_id, from])?;
    tx.execute("UPDATE db_wave_file SET name = ?1 WHERE zoneid = ?2 AND name = ?3", params![to, zone_id, from])?;
    Ok(())
}
