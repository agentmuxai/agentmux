# SPEC: the compact pass stops holding the transcript writer for seconds — flip or compact in place

**Status:** implemented — shipped in PR #9012 (approved by the operator, relayed by AgentY: "yes, looks good on all the first 4"), 2026-12-04.
**Date:** 2026-12-03.
**Author:** Deephar.
**Review:** Clamk (owner of this area per `git log`: 6 of the 8 commits in `transcript/migrate.rs`, and 5 in the filestore core), Agent5 (filestore core: 5 commits; 21 and 10 commits respectively across `storage/filestore` and `transcript` since August).
**Written against:** `origin/main` at `46989e95aa`; the measurements of section 8 on `c3208857f2` (transcript and filestore unchanged in between). The holds are measured on a synthetic zone; the zone sizes are from narko's own pass summaries.
**Related:** `SPEC_HISTORY_COMPACT_FORM_ONLY_2026_11_23.md` (section 9, the compact form and its swap); the stall finding of 2026-12-03; PR #8985 (reads, instrument, yield — the parts that are not in this spec); `SPEC_FILESTORE_STORE_CALLS_OFF_WORKERS_2026_10_19.md` (`off_worker` exists; it does not shorten a hold).

## 1. The problem, measured

`FileStore::swap_in_next` does the whole change of a zone's `output` in one transaction: it deletes
the old file's rows (`db_file_data`, `db_file_frame`, `db_wave_file`) and renames the built file's
rows onto the old name. Both rewrite every payload page they name, so the transaction is linear in
the bytes it moves:

| old + built (moved) | hold (debug build, temp DB) |
|---|---|
| 8 + 8 MiB | 113 ms |
| 64 + 64 MiB | 916 ms |
| 128 + 128 MiB | 2.06 s |

About 7 ms/MiB (delete ~256 MB/s, rename ~84 MB/s). In the field the pass's body was 6.9–9.4 s and
the writer held up to 33.2 s (with the wait for another process's lock), with up to 26 workers
queued behind it.

The store on narko is ~13.3 GB over 114 zones, and the **same 5 zones swap every hour**: the busiest
zones, ~285 MB compact each, re-compacted wholesale to absorb a few MB of appends. A size cap stops
the stall by never compacting them, which is why #8985 ships without one.

## 2. The guarantee either design must keep

| # | Requirement | Test |
|---|---|---|
| R1 | One pass's writer hold is under 250 ms, whatever the zone's size. | A zone far over today's cap ends the pass with a compact `output`; the hold it reports is under the budget. |
| R2 | Readers see the old file or the new one, never a mixture or a missing file. | A reader holding the old generation gets `Stale` and reopens; a fresh reader sees the new bytes. |
| R3 | A crash at any point leaves a readable zone that the next pass can finish. | Kill at each step; the zone reads old or new, and the next pass completes. |
| R4 | No single transaction holds the writer over the budget, including cleanup. | The #8985 instrument, per transaction. |
| R5 | `output` answers what it answers today for a given `gen`. | The existing filestore, counter, frames, trim, copy and transcript suites pass unchanged. |
| R6 | Hours in which a zone did not change cost nothing. | A pass over an idle store reports no swap and no hold. |

## 3. Design 1 — an atomic metadata flip, then chunked reclamation

**The alias.** `db_wave_file` gains a nullable `data_name TEXT` (NULL = the name itself). The
`output` row keeps the name, size, gen, line count and metadata; `data_name` says which name holds
its parts and frames. Every part or frame read and write resolves the name through the row first.

**The build** goes into a generation-unique name (`output.next.<nonce>`, plus its
`output.next.<nonce>.tsidx`), so it can never collide with a name a live row is aliased to; crash
leftovers are discarded by freshness, as today.

**The flip** (the only writer hold): re-check `gen`/`base.size`; append the tail and its stamps to
the built file (≤ `max_tail`, as today); read the built row; update the `output` row from it — size,
gen, lines, modts, `data_name = built` — and delete the built *row*, not its parts; commit. Nothing
is deleted or renamed.

**The reclaim** (no atomicity needed): the previous `data_name`'s parts and frames are unreachable;
a resumable pass deletes them in chunks (~32 MiB per transaction, under the budget) and can be
interrupted anywhere.

**Cost.** One row update and a bounded tail per flip; the reclaim is chunked. **Price:** a schema
migration (`ALTER TABLE`, store version bump, older srv refuse the newer store through the existing
`SchemaTooNew` gate) and alias resolution at every read/write site in `parts.rs`, `frames.rs`,
`counter.rs`, `offset_ops.rs`, `replace.rs`, `trim.rs`, `copy.rs` (cached per `(zone, name)`).

## 4. Design 2 — incremental compaction in place

**Why it is attractive.** The pass rebuilds the whole compact file to absorb an hour's appends, then
swaps it. If the compact file's existing bytes are left alone and only the new tail is compacted and
appended, most of the 1.4 GB hourly rewrite and the whole row move disappear, with no schema change.

**The correction to the naive version.** An append-only compaction of "the new tail" would duplicate
it: the completed turn's bytes are already in `output` (they were appended live, raw). The compact
form must replace them, so the real shape is a **bounded rewrite at the end of the file**:

1. The done record names the compact boundary: `covered` bytes of `output` are in compact form, and
   the map (`output.consol`) translates old positions into them.
2. The next pass reads from `covered` (off the writer, on the read pool), compacts the complete turns
   there, and verifies the result as it does today.
3. One transaction: truncate `output` at `covered` (and `output.tsidx` at the same offset), append
   the compacted complete turns, append the still-raw live window, update the map, stamps and the
   pane snapshot, set the new size, and bump `gen`.
4. Commit; readers holding the old gen reopen (today's rule).

The bytes rewritten are the appends since the last pass — a few MB per hot zone per hour, not 285 MB
— so the hold is the truncate plus that region, under 250 ms if the live window is bounded (it is:
`max_tail` and the pass's own `already_compact` tail rule).

**Conditions for soundness (all testable).**
- **Per-window determinism:** a compacted window's bytes must not depend on a later window. The pass
  already cuts windows at turn boundaries; a turn's compaction must be stable once the turn is
  complete. A property test: compact in windows vs compact whole, byte-identical (measured for turn
  boundaries and corrected for quiet cuts in section 8).
- **The prefix is what a full compaction would produce**, by induction from the first pass. Any
  compaction rule that revises earlier lines (for example, an event kind proven only later, as in
  #8757) must not apply to bytes already before `covered` — or this design is out.
- **One transaction for truncate + append + map + stamps + snapshot + size/gen**, so a crash leaves
  the previous state.
- **The sidecar and index follow:** `output.tsidx` truncates at the byte its map covers;
  `output.idx` is invalidated by the gen bump and rebuilt (see cost below).

**Cost.** The build and the reads are off the writer; the writer sees a few MB. **Price:** the
transcript file is now edited in place, which breaks the module's "the old file is never edited"
invariant (`swap.rs` module doc) — the transaction keeps it atomic for readers, but backups/repair
paths that assume immutable generations must be checked. A gen bump each pass invalidates
`output.idx`, and its rebuild is O(file) (the comments record 3.1 s mean rebuilds on a 759 MB
transcript); that is CPU, not a writer hold, and section 8 measures it: 1.5 s for 285 MB, and
avoidable — the index can be truncated and relabelled for the prefix the rewrite leaves intact
instead of rebuilt.

## 5. How they compare

| | 1: flip + reclaim | 2: compact in place |
|---|---|---|
| Writer hold per pass | one row update + bounded tail | truncate + a few MB |
| Hourly rewrite | none | only the appends since the last pass |
| Schema | migration + `data_name` everywhere | none |
| Readers | must resolve the alias | unchanged (gen bump, as today) |
| Existing invariant | old file never edited; rows move | old file edited in place, atomically |
| New risks | missing one alias site reads stale data | earlier-line revisions, index rebuild, sidecar truncation |
| Reach for | if the store must keep immutable generations | if per-window determinism holds |

**Recommendation.** Build design 2: it removes the hold and the hourly rewrite without a
migration, and the pass's existing windowing is already most of the mechanism. The two-part
measurement this decision needed is in section 8: (a) windowed compaction is byte-identical to
whole-file compaction, at turn boundaries and — with one rule correction — at quiet cuts, and (b) an
hour's appends cost the writer 60 ms on a 285 MB zone, where the same zone's swap today costs
seconds. The index rebuild after the gen bump is real (1.5 s of CPU at 285 MB) but is not a writer
hold and is avoided by keeping the index's prefix. Design 1 stays the fallback for the two conditions
section 8 names: the quiet-cut rule correction, and the "the old file is never edited" invariant that
design 2 breaks.

## 6. Interim: swap only while nothing live is on the zone

Once reads are on the read-only pool (#8985), a long writer hold mostly blocks appends. Swapping a
big zone while no agent is mid-turn and no pane is streaming moves the hold off live work. It needs
an activity signal from `srv` (`server/host_control.rs` summarises working panes) into the pass in
`srv-core` — `Options` carries an `Arc<dyn Fn() -> bool + Send + Sync>` ("quiet now"), checked per
zone before the build; a zone over a byte budget and not quiet is reported exactly as a skipped zone
would be (named, counted, warned — the reporting #8985 already does). It does not satisfy R1 and is
not a replacement.

## 7. Alternatives considered and rejected

- **Move the old rows to a dead name, then rename the built rows in** — the same two full row moves,
  in the other order.
- **Copy the compact bytes into a new file under the final name first** — the name is occupied by the
  old file until it is deleted, and deleting it is half the cost.
- **Part-index base instead of an alias** — the built file's part range must be reserved above the
  live file's while it keeps growing, and every partidx computation gains the base. Larger and more
  error-prone than a name alias for the same win.
- **Swap only below a size** — #8985's cap, dropped: it leaves raw exactly the zones compaction is
  for.

## 8. The two measurements (#49150, 2026-12-03)

Run against `origin/main` at `c3208857f2`: the compaction and filestore code measured is unchanged
since `46989e95aa` (the test tree also carried PR #8985, whose read-pool and instrument changes are
not on the measured paths). Debug build, a temp store on narko, no data from the live store. The
scaffolding was a `#[cfg(test)]` module in `filestore` — the unit test and the bench this task asked
for; it was the run's only copy and it is not in the tree (wire it back as `mod research_49150;` to
repeat it).

### (a) Windowed compaction is byte-identical to whole-file compaction

**Method.** `compact::compact_lines` per window, concatenated, compared with a single compaction of
the same region; every window also passes `compact::verify`. Corpus: 24 synthetic transcripts mixing
every line kind the reducer meets (complete text replies with their fragments, tool calls and
results, thinking with a signature, citations, unknown block and delta kinds, replies cut off at a
boundary, fragments that do not match their complete line, subagent streams, orphans, replays,
non-JSON lines), plus the repo's real Claude stream
(`docs/specs/evidence/tool-wait-frame-order-claude-2.1.280.txt`). Two cut rules, as the pass has:

- **Turn boundaries:** every partition where there were at most 8 boundaries, 24 random subsets
  otherwise, each window compacted with `Open` and with `Final` (at a boundary the two are the same
  answer).
- **Quiet lines** (`compact::last_quiet_line`): every quiet line, and 16 random subsets of them,
  each window compacted with `Final`, compared with one window to the same last cut.

**Result.** Byte-identical in every case, at both cut rules. The design-2 induction holds: the
compact prefix is what a single compaction of it would produce.

**The one rule that needs correcting, at a quiet cut.** `fate` answers `Pending` for a message whose
fragments do not match its complete line, or that a newer message took the stream from, because it
tests `!m.closed && end == WindowEnd::Open`, and the quiet rule does not set `closed`. Compacted
`Open`, that window keeps the fragments where a whole-file compaction closes the message at the next
boundary and writes an interrupted line in their place. Two tests reproduce it (the mismatched
complete line, and the superseded reply). Compacted `Final`, every window matches the single-window
result across the whole battery — and at a turn boundary `Open` and `Final` are the same, because
every message is `closed` there.

**Consequence for design 2.** Advance `covered` at a cut where no reply is in flight — a turn
boundary, or a quiet line — and compact that window as final for the messages before it:
`WindowEnd::Final` in place of `Open` at `run_zone`'s `b.window(&chunk, WindowEnd::Open)`. The `Open`
that `window_text` passes around a line that is not UTF-8 stays: there a reply may continue past the
cut. This is a rule correction either way — today's pass, which passes `Open` everywhere, can leave
the fragments of a settled message in a zone it then reports compact.

### (b) What an hour's appends cost, on a synthetic 285 MB zone

**Method.** A temp store, 285,000,000 bytes of 300-byte lines (950,000 lines, a realistic line size
that also sets the index's size), debug build. The design-2 transaction is the real one:
`truncate_parts_in` at the compact boundary, the generation bumped with the prefix's line count, and
the compacted hour appended (`AppendMode::Lines`) in the same transaction. Then what a reader finds
after the gen bump.

| | measured |
|---|---|
| design-2 writer transaction, ~5.0 MB of appends (truncate at 280.0 MB, append 4,999,800 B) | **60 ms** |
| the append alone, same bytes, one transaction | 41 ms (16 ms at 2 MB, 138 ms at 10 MB) |
| so the truncate's share of the 5 MB transaction | ≈19 ms (a delete rate of ≈260 MB/s) |
| a full `output.idx` rebuild after the gen bump | **1527 ms** for 950,000 lines (7.4 MB index); the first build was 1579 ms |

The rebuild is 1.5 s of CPU for 285 MB — the same order as the 3.1 s mean recorded on a 759 MB
transcript — and it is not the swap's row move: its only write is the index's publish, one
transaction of ≈7.4 MB (≈90–115 ms by the append measurements above), itself under the 250 ms
budget. Five hot zones an hour therefore spend ≈7.6 s of CPU and ≈0.5 s of writer time on rebuilds —
not the 2 s a swap of one such zone holds today.

**And it need not spend even that.** Design 2 rewrites only the end, so the bytes before `covered`
are unchanged and every `output.idx` entry up to `covered` is still the offset of a line start in the
new file. Truncating the index at `covered` and labelling it with the new generation in the same
commit — a guarded derived-file truncate-and-patch, `patch_derived_if`'s shape but shortening — then
extending it, costs the tail, not the file. That is one filestore primitive, not a design change.
The transaction also has to truncate `output.tsidx` and append the map and the pane snapshot; the
sidecar's records are throttled to one a second, so an hour of them is ≈100 KB, and the map and
snapshot are smaller — a few ms at the parts rates measured above, and not included in the 60 ms.

### Verdict

**Design 2 is sound, and it is the one to build.** (a) holds byte for byte at turn boundaries, and
at quiet lines with one correction — a cut window must be compacted as final for the messages before
it, which is the `fate`/`Pending` rule above — so the boundary can advance at either kind of cut. (b) puts an hour's appends at 60 ms of writer time against the 250 ms budget, where today's
swap of the same zone is seconds (2.06 s was measured at 128 + 128 MiB), so R1 is met with no alias,
no migration and no size cap.

Two conditions stay attached, both from design 2's own list. The quiet-cut rule correction above.
And the invariant design 2 breaks: the transcript file is edited in place, so `swap.rs`'s "the old
file is never edited" and the backup, repair and copy paths that assume an immutable generation must
be checked before the transaction is written.

Design 1 remains the fallback, and the only thing it still buys is immutable generations; its alias
is also the plan if the index's prefix cannot be kept (the measurement above then stands at 1.5 s of
CPU a pass, which is affordable but pointless to pay).

## 9. Build notes (2026-12-03, #49171)

- **The first pass is still the whole-file build and swap.** A zone with no done record (a legacy
  file, or one rewritten since) builds `output.next` and swaps it, as section 9 of
  `SPEC_HISTORY_COMPACT_FORM_ONLY_2026_11_23.md` describes. Every later pass uses section 4: it is
  selected by the done record's `bytes_after`/`lines_after` and a generation match, the same proof
  `already_compact` used. This keeps the first, expensive pass off the writer and bounds the
  in-place transaction to the appends since the last pass.
- **`covered` is the old boundary.** The index keeps the entries below it (their offsets are line
  starts in the new file), is relabelled `for_gen = new generation` and its header is set to the
  boundary; the extension that follows costs the tail. The receive-time sidecar is truncated at the
  byte it recorded (`stamps_at`) and the translated records follow. Both are shortened in the same
  transaction as the file.
- **A pass that would drop nothing does not rewrite.** If the only raw bytes are a reply still in
  progress (no turn boundary, no quiet line), the zone is reported already compact and left alone:
  the rule is "nothing to drop, nothing to write", so a hot zone is not rewritten once an hour for
  its live window alone.
- **Final-at-cut** is in `run_zone`: every compacted window passes `WindowEnd::Final` (§8(a)); the
  `Open` around a line that is not UTF-8 stays.
- **A gap larger than `max_compacted_bytes` is built whole (2026-12-05, #49179).** The in-place
  transaction truncates `output` at the boundary and appends the compacted turns *and* everything
  after them, so its size is the appends since the last pass, and it cannot be split: advancing the
  boundary by one chunk would still carry the rest of the gap through the same transaction. One in-place
  pass therefore rewrites at most `Options::max_compacted_bytes` (16 MiB); a larger gap (passes skipped
  or failing for days, a store opened after a long pause) is built whole and swapped, as every pass
  was before this design, in one bounded-buffer pass, and the next pass is in place again. That is the
  cap: the in-place rewrite and its `output.next` buffer never grow past the limit. A hard bound of the
  pass's writer hold for the oversized case would need design 1's flip and chunked reclaim (§3), which
  the whole-file fallback stands in for.
- **The invariant audit.** The file is edited in place, atomically and under a new generation.
  Copy (`copy.rs`), repair (`repair.rs`) and the archive read one committed state, so they see the
  old file or the new one; a reader holding the old generation gets `Stale`. The archive now reads
  `output` and `output.tsidx` in one snapshot, so a rewrite between two reads cannot leave it with
  stamps for bytes it did not archive. Tests: an in-place copy takes the new generation, and the
  primitive's stale/behind guards pin the transaction.
