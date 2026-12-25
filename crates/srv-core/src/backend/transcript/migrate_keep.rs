// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What a pass does with a large file before rewriting it: it is read, planned and checked as for a swap, without
//! writing, and kept as it stands when the rewrite would give back little
//! (`SPEC_HISTORY_LARGE_FILE_COMPACTION_2026_12_25.md` section 3).

use super::*;

/// A rewrite gives back little when what it would drop is under one part in `KEEP_PART` of what it read, and under
/// `KEEP_UNDER` bytes: not worth writing the whole file again and holding the store's writer for as long as that
/// takes. The byte limit keeps a very large file, whose tenth is a lot of disk, counted as worth rewriting.
const KEEP_PART: i64 = 10;
const KEEP_UNDER: i64 = 32 << 20;

/// What an earlier pass noted about a file it measured, found worth rewriting and left: the fragments its planner
/// could not prove. `None` when there is no note, the file was rewritten since, or it grew by more than one
/// in-place pass would take.
fn measured_before(fs: &FileStore, zone: &str, gen: &str, size: i64, opts: &Options) -> Option<usize> {
    let note = last_entry(fs, zone, "wait")?;
    let at = note.get("size").and_then(Value::as_i64)?;
    if note.get("gen").and_then(Value::as_str) != Some(gen) || size < at || size - at > opts.max_compacted_bytes {
        return None;
    }
    note.get("unproven_fragments").and_then(Value::as_u64).map(|n| n as usize)
}

/// Decide what to do with a file whose exchange is costly, before it is rewritten. `None`: build it and swap it.
/// Otherwise how the zone's pass ends.
pub(super) fn measure(fs: &Arc<FileStore>, zone: &str, opts: &Options, stop: &AtomicBool, report: &mut Report, gen: &str, may_keep: bool) -> Result<Option<Outcome>, String> {
    let size = report.bytes_before;
    if let Some(unproven) = measured_before(fs, zone, gen, size, opts) {
        if !too_large(size, opts) {
            return Ok(None);
        }
        report.stats.unproven_fragments = unproven;
        return Ok(Some(Outcome::TooLarge));
    }
    // The build a swap would make: every window read, planned and checked, nothing written.
    let dry = Options { dry_run: true, ..opts.clone() };
    let mut b = new_build(fs, zone, &dry, report, gen.to_string(), 0, 0, 0);
    let mut no_swap = |_: &mut Build<'_>, _: i64| Err::<SwapOutcome, String>("a measure does not swap".to_string());
    let out = build_windows(fs, zone, &dry, stop, &mut b, &mut no_swap, None)?;
    if out != Outcome::DryRun {
        return Ok(Some(out));
    }
    let given_back = b.pos - b.new_size;
    let unproven = b.report.stats.unproven_fragments;
    let base = SwapBase { gen: gen.to_string(), size: b.pos };
    if may_keep && unproven == 0 && given_back < KEEP_UNDER && given_back.saturating_mul(KEEP_PART) < b.pos {
        let Some((now_size, _)) = old_state(fs, zone)? else { return Ok(Some(Outcome::Stale)) };
        let record = b.kept_record(gen, now_size);
        if !fs.record_if_unchanged(zone, "output", &base, CONSOL, &record).map_err(|e| format!("record: {e}"))? {
            return Ok(Some(Outcome::Stale));
        }
        report.windows = b.report.windows;
        report.bytes_after = size;
        report.lines_before = b.old_lines;
        report.lines_after = b.old_lines;
        return Ok(Some(Outcome::Kept));
    }
    report.stats.unproven_fragments = unproven;
    let waits = if too_large(size, opts) {
        Outcome::TooLarge
    } else if waits_for_quiet(fs, size, opts) {
        Outcome::Deferred
    } else {
        return Ok(None);
    };
    // So that the passes while it waits do not read the whole file again.
    let note = format!("{}\n", json!({ "k": "wait", "gen": gen, "size": size, "unproven_fragments": unproven }));
    fs.record_if_unchanged(zone, "output", &base, CONSOL, note.as_bytes()).map_err(|e| format!("record: {e}"))?;
    Ok(Some(waits))
}

impl Build<'_> {
    /// The done record of a file left as it stands (generation `gen`, `size` bytes): no map, as no position moves.
    /// It is compact up to `pos`, the end of what was planned, so the next pass looks at everything after it. What a
    /// rewrite would have dropped before it stays. A long reply that has not finished is planned too, so `pos` can be
    /// past its fragments: they are recorded as pending, as a swap records them, and the whole file is measured again
    /// once it changes.
    fn kept_record(&self, gen: &str, size: i64) -> Vec<u8> {
        let done = json!({
            "k": "done", "v": 1, "at": agentmux_common::time::now_ms(),
            "gen_before": gen, "gen_after": gen,
            "bytes_before": size, "bytes_after": self.pos, "tail_bytes": size - self.pos, "size_after": size,
            "lines_before": self.old_lines, "lines_after": self.old_lines,
            "stamps_at": self.stamps_from(),
            "dropped_fragments": 0, "interrupted_lines": 0, "coalesced_chunks": 0,
            "unproven_fragments": 0, "orphan_fragments": 0,
            "pending_fragments": self.report.stats.pending_fragments,
            "kept": true,
            "would_drop_fragments": self.report.stats.dropped_fragments,
            "ok": true,
        });
        format!("{done}\n").into_bytes()
    }
}
