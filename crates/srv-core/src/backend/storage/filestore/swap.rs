// Copyright 2025-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The swap that ends a transcript's migration to the compact form
//! (`SPEC_HISTORY_COMPACT_FORM_ONLY_2026_11_23.md` section 9).
//!
//! A worker builds the compact transcript beside the old one, in the same zone, as `output.next`
//! (with its own sidecars). The old file is never edited in place and keeps being appended to
//! while the build runs. [`FileStore::swap_in_next`] then does the whole change in ONE
//! transaction: it checks the old file is still what the build read, copies what was appended
//! since (a few lines, as they are), deletes the old file's rows, and renames the built files'
//! rows to the old names. Nothing is copied but that tail: the rows of the new file move, so the
//! write lock is held for the tail and the renames, not for the file.
//!
//! The new file keeps the counted epoch (`gen`) it was built under, which is never the old file's,
//! so a reader holding the old `gen` gets a mismatch and opens again from the tail
//! (`blockfile:read_range` `expect_gen`), exactly as for any replaced file. A crash before the
//! commit leaves the old file and a half-built `next`, which the worker discards or continues.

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
#[derive(Debug, Default)]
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
}

/// How a swap ended. Everything but `Swapped` changes nothing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SwapOutcome {
    /// Done. `tail` is the bytes of the old file's end that were copied across, `old_size` the
    /// size the old file had, and `new_gen` the counted generation the file now has.
    Swapped { old_size: i64, tail: i64, new_gen: String },
    /// The old file is not what the build read: another generation (it was rewritten, repaired,
    /// trimmed or swapped), or it shrank. The build is out of date and is thrown away.
    Stale,
    /// The old file grew by more than `max_tail`, or its end is not a whole line yet: read on.
    Behind { old_size: i64 },
    /// `next` is missing or has no valid counted epoch: it is not a finished build.
    NotBuilt,
}

impl FileStore {
    /// Swap a built `next` file in for `name` in one transaction (see the module doc).
    #[track_caller]
    pub fn swap_in_next(&self, zone_id: &str, base: &SwapBase, plan: &SwapPlan<'_>) -> Result<SwapOutcome, StoreError> {
        debug_assert!(plan.next != plan.name && !plan.drop.contains(&plan.name) && !plan.drop.contains(&plan.next));
        let now = agentmux_common::time::now_ms();
        let opts_json = serde_json::to_string(&super::FileOpts::default())?;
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
            let tail = old.size - base.size;
            if tail > plan.max_tail {
                return Ok(SwapOutcome::Behind { old_size: old.size });
            }
            if tail > 0 {
                let bytes = super::counter::read_bytes_exact(tx, zone_id, plan.name, base.size, tail)?
                    .ok_or_else(|| StoreError::Other(format!("{zone_id}/{}: tail {}..{} not stored", plan.name, base.size, old.size)))?;
                if bytes.last() != Some(&b'\n') {
                    // An unterminated last line is still being written.
                    return Ok(SwapOutcome::Behind { old_size: old.size });
                }
                let (pos, _) = Self::append_in_tx(tx, zone_id, plan.next, &bytes, AppendMode::Lines, now)?;
                // The copied lines take the time they were seen to, to the second, from now: their
                // own records go with the old sidecar. One record is enough for a few lines.
                if let Some(rename) = plan.renames.iter().find(|r| r.to.ends_with(".tsidx")) {
                    ensure_counted_file(tx, zone_id, rename.from, now, &opts_json)?;
                    let stamp = format!("{{\"off\":{},\"ms\":{now}}}\n", pos.offset.max(0));
                    Self::append_in_tx(tx, zone_id, rename.from, stamp.as_bytes(), AppendMode::Raw, now)?;
                }
            }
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
            for (name, bytes) in &plan.records {
                ensure_counted_file(tx, zone_id, name, now, &opts_json)?;
                Self::append_in_tx(tx, zone_id, name, bytes, AppendMode::Raw, now)?;
            }
            let new_gen = super::counter::read_row(tx, zone_id, plan.name)?
                .and_then(|r| r.counter())
                .map(|(gen, _)| gen)
                .ok_or_else(|| StoreError::Other(format!("{zone_id}/{}: no counted epoch after the swap", plan.name)))?;
            Ok(SwapOutcome::Swapped { old_size: old.size, tail, new_gen })
        })?;
        if matches!(outcome, SwapOutcome::Swapped { .. }) {
            let mut forget: Vec<&str> = vec![plan.name, plan.next];
            forget.extend(plan.drop.iter().copied());
            forget.extend(plan.renames.iter().flat_map(|r| [r.from, r.to]));
            forget.extend(plan.records.iter().map(|(n, _)| *n));
            self.forget_cached(zone_id, &forget);
        }
        Ok(outcome)
    }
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
