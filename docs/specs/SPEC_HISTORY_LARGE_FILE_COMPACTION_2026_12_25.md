# Large conversations and the compaction pass

**Status:** active — the wait for a quiet store shipped in PR #11259; sections 3 and 5 come with this document's change; section 4 is not built.

## 1. Problem

The compaction pass swaps a rebuilt conversation in with one write transaction on the shared history store (`FileStore::swap_in_next`). It deletes the old rows (with `secure_delete=ON`, so freed pages are [overwritten with zeros](https://sqlite.org/pragma.html#pragma_secure_delete)), renames the new rows and commits with `synchronous=FULL`. It takes longer the larger the file, and there is [one writer at a time](https://sqlite.org/wal.html), so appends queue behind it.

So a file over 8 MiB is swapped only when nothing was written in the last 30 s (`waits_for_quiet`). With many working agents each pass can find a recent write.

## 2. What was waiting, on one computer with many agents

From the store's own tables. "Gives back" is the stored bytes of the fragment lines a rebuild would drop.

| File | Size (MB) | Stored (MB) | Gives back (MB) | Why it needed a whole-file build |
|---|---|---|---|---|
| A | 9.7 | 2.1 | 0 | no pass had recorded it |
| B | 15.3 | 3.4 | 0 | no pass had recorded it |
| C | 50.4 | 15.1 | 0 | no pass had recorded it |
| D | 87.3 | 34.7 | 0 | no pass had recorded it |
| E | 114.3 | 25.9 | about 1.5 | more than 16 MiB since the last record |
| F | 494.1 | 114.8 | under 0.1 | a reply that never finished, in the older part |
| **All** | **771** | **196** | **about 1.5** | |

Rewriting all six would have written 196 MB of stored data to give back about 1.5 MB. And while any file waits, the pass is not settled, so Claude's own session files stay at the longest retention (`transcript_retention_days`).

## 3. What the pass does now

For a whole-file build of a file over 8 MiB:

1. **Measure first.** The file is built without writing: every window is read, planned and checked exactly as for a swap (`compact::verify`).
2. **Keep it when the rewrite would give back little:** under a tenth of what was read, and under 32 MiB. The tenth keeps a rewrite for files that are mostly fragments; the byte limit keeps a very large file, whose tenth is a lot of disk, counted as worth rewriting. Nothing is rewritten. A done record, written only while the file is still the generation that was read, says it is compact **up to its last turn boundary**, so the next pass reads everything after that. No positions move, so there is no map. What the rewrite would have dropped before the boundary stays in the file. An unfinished reply too long to be left as the live tail is read too, so the boundary is past its fragments; the record counts them as pending, and the whole file is measured again once it changes.
3. A file is not kept when the planner could not prove a fragment, or right after an in-place plan disagreed with the file's line counter (the rewrite recounts it).
4. **While the server runs, a whole file over 64 MiB is never swapped,** however quiet the store is. Such a file does not count against the pass being settled: it was read and checked, and the store holds it whole. A file that only waits for a quiet moment still counts.
5. A file that is worth rewriting and left is noted, so later passes do not read it again until it grows by more than 16 MiB or is rewritten.

A file over 64 MiB that is worth rewriting therefore stays as it is while the server runs.

## 4. Later, if a large file with a real gain needs it

Compact it at server start, before the store opens for writing and only when no other server uses it, as the one-time space reclaim does (`reclaim::run_at_start`).

- A start is never made more than about 15 s longer without being asked; start with a small size limit and raise it from logged times.
- Never on a start that follows an upgrade, a crash, or a restart an agent asked for.
- One file per start, smallest first. Skip without free disk of three times the file's size.
- Anything larger only on request, from History > Storage, showing its size, the expected wait and the space it gives back, and saying that it runs at the next start.

A swap that copies no data (the file's row pointing at its data) was rejected: it changes a schema that several versions share, and an older build would read the moved parts as missing.

## 5. Tests

- A large file with no fragment is recorded as compact with no data written, keeps its generation, and the next pass calls it compact; a later turn with fragments is compacted in place.
- A file that ends in the fragments of an unfinished reply is recorded only up to the last turn boundary, and they are dropped once the reply finishes.
- A large file with little to drop in its last turn is kept byte for byte.
- A file kept while it ends in a long unfinished reply records its fragments as pending, and is measured again and rewritten once the reply finishes.
- A file over the running limit is left, is not read again, and is swapped once there is no limit.
