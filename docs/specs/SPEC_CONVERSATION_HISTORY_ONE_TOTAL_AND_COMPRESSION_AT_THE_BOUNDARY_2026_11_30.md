# SPEC: conversation history: one total, space that comes back by itself, compression at the boundary

**Area:** history store, status bar panel
**Date:** 2026-11-30
**Status:** active — approved by direction on 2026-11-30 (no review round); built in parts, the first being the framer change for every stream (Kanban #48888, #48890).
**Author:** Agent5 (history store). Panel look: Jory.
**Task:** Kanban #48889 (this spec), #48890 (build), #48888 (raw streams).
**Follows:** `SPEC_HISTORY_STORE_COMPRESSION_AND_COMPACTION_2026_10_21.md` (frames), `SPEC_HISTORY_STORE_RECLAIM_SPACE_2026_10_23.md` (reclaim), `SPEC_HISTORY_COMPACT_FORM_ONLY_2026_11_23.md` (one copy).

Decisions and open choices only. The earlier specs say how frames, the reclaim and the compact form work; this one changes what they are asked to do.

## 1. Requirements

1. The status bar panel shows **one total: the conversation history**, broken down by kind of content. Every label says "conversation history", never "pane history".
2. No reclaimable space, old copies, raw versus compressed, store list or archive list in the panel. Freed space returns to the disk by itself.
3. A block is compressed **when it leaves the live conversation**, not in a later pass. Nothing raw outlives its display, whatever the stream.

## 2. The panel

**The total** is what it is today: the data in use in the shared conversation store (`HistoryUsage.total_bytes`, the `pane-history` store alone, since #8553). Its meaning does not change; its label does ("Conversation history").

**The breakdown** is by kind of line, from the transcript's own line types:

| Kind shown | Lines |
|---|---|
| Messages | the person's text; the agent's text |
| Jekts | a user line that carries a jekt marker |
| Thinking | `assistant` with a `thinking` block |
| Tool calls | `assistant` with a `tool_use` block |
| Tool results | `user` with a `tool_result` block |
| Other | `system`, `result`, `command_lifecycle`, `rate_limit_event`, progress and any line kind not named here |

Shares on a sample of live transcripts: tool results about 37 %, `system` about 20 %, thinking about 13 %, tool calls about 11 %, so the breakdown is not dominated by one bucket and is worth showing. A new line kind lands in Other, never lost.

**How it is computed, without a full scan.** Decision: **a count per file, kept forward by the srv that owns the store.** Each zone keeps a small sidecar `output.kinds` (JSON): for each line-oriented file (the transcript, the provider's copy, the session files imported whole) the logical bytes of each kind up to a byte offset, and a fingerprint of the 64 bytes before that offset. The owner's background loop moves the offsets forward a budget of bytes at a time (a file is read once, then only what was appended since), at low priority; a file whose fingerprint no longer matches or that is shorter than its offset (the compact form replaced it) is counted again from its start. Until a file is counted its bytes show as Other, and the panel shows nothing about this. This replaces the first draft's counter updated inside the append transaction: it gives the same exact numbers without adding any work to the write path, and an offset and a fingerprint cannot drift from the file the way a counter can when the file is rewritten. Rejected: a scan on every request (decodes gigabytes), and the line index (`output.idx` has no kind).

**How exact.** The counters are exact in logical bytes. The panel shows stored bytes: each kind's logical share is applied to the stored total, so the kinds add up to the total. A frame mixes kinds, and kinds compress differently (tool results compress better than thinking), so a kind's stored size is **approximate**, proportional to its logical size. The panel says "about" and nothing more.

**Per agent.** The largest-histories list leaves the panel: it is neither the one total nor one of its components. The per-agent numbers stay reachable where they already are (the Audit pane's Storage section); no new surface. Still one number per host.

**Problems.** The panel shows a line only when a person can fix something. Today that is one case: compression held off by a running build ("Compression is waiting: ...", #8572). It stays, as the single optional `problem` field. Nothing about how history is kept otherwise.

**RPC.** `HistoryUsage` becomes `{ total_bytes, kinds: [{ key, bytes }], agents, computed_at_ms, problem? }` (`agents` stays in the reply for the Audit pane). Removed: `stores`, `reclaimable_bytes`, `compression` (its counts), and with them the panel's "Not in the total" group and the free-space row; the Audit pane's Storage table loses the same rows. The 5-minute server cache and the 60-second poll are unchanged. A frontend built before this change reading the new reply shows the total and no breakdown (the old fields are optional in its type); the reverse (new frontend, old srv) shows the total alone.

**Migration.** The total the person saw after #8553 is the total they see now. What leaves the panel: the CLI's session files, archives, the audit trail, each version's old copy, the free-space row and the compression counts. None of it is conversation history; deleting old copies and session files is the cleanup (#48526), not this panel, and nothing is deleted by this change.

## 3. Space comes back by itself

On a store that is already incremental (`auto_vacuum=2`), freed pages go back in small steps after each pass and delete, already (`reclaim_free_pages`, reclaim spec §5). That stays and also runs after every boundary frame batch (section 4).

A store made before that setting needs one conversion, and SQLite has no in-place conversion: it takes a rewrite (`VACUUM INTO`, then swap), which the reclaim spec built and measured at about 42 s for a 15 GB store, run at an srv's start before the store opens, only when no other srv runs, crash-safe by its three-state recovery. Today it runs only when a person asks from History > Storage. **Decision:** srv asks for it itself. When any srv opens the shared store and finds `auto_vacuum` not incremental and free pages of at least 1 GiB or 10 % of the file, it writes the existing marker `filestore.db.reclaim` (`requested_by: "auto"`); the next srv start that finds no other srv running does the rewrite exactly as today (disk check, verification, rollback, the launcher's "migrating" notice). No button, no dialog, nothing in the panel. Rejected: converting while running (a full `VACUUM` holds the write lock for the whole rewrite and stalls every agent; a copy made while running misses what is written after it).

**Open choice 1 (changes what the person sees once).** The conversion cannot be both "no restart" and "no long lock". As decided it happens at the next srv start, which every upgrade already causes, and that one start is longer by the rewrite time (tens of seconds on a large store; to be measured on the copy). The alternative, a restart on demand, is worse. Default: as decided.

## 4. Compress at the boundary

**Answer: yes.** A group of parts can be framed the moment it is wholly behind the live tail; nothing needs to wait for a pass.

**Why the margins existed.** The 8 MiB byte margin kept the last part, which takes appends, and a window of recent lines that tail reads touch, out of frames. The 24-hour margin has no reason in the spec beyond "a transcript being written is untouched", and the code shows nothing that needs it: a write into a framed range unframes it in the same transaction (frame spec §4), the compact-form swap replaces a whole file (its frames go with the old file), and a truncate or replace is rare. The cost of framing early is only churn when such a write comes later. On a real store the 24-hour margin held back at most about 6 % of the raw `output` bytes; the byte margin and the whole-group rule held the rest.

**Decisions.**

1. **No time margin.** `MARGIN_MS` is removed from the boundary rule.
2. **A shorter live tail.** `MARGIN_BYTES` goes from 8 MiB to **1 MiB**, so the raw part of a live conversation is at most the tail plus one open group (about 2 MiB). Tail reads start from a 256 KiB window and a frame decodes in milliseconds with the decode cache, so a read that reaches into a frame is cheap; the A/B on a copy of a real store (section 7) confirms it, and the fall-back is 2 MiB.
3. **Event driven.** When an append moves the end of a file so that a whole 1 MiB group lies behind the tail, the appender hands `(zone, file, group)` to the framer's worker over a channel and returns; the worker frames that one group with the existing transaction (write the frame, read it back, compare every byte, only then remove the rows). One group at a time per srv, coalesced (a group already queued is not queued again), with the 40 ms pause between groups kept. The hourly pass stays as a sweeper for what an event missed (a srv that was blocked, a crash, data from before this change).
4. **Files nobody is appending to.** A file whose last line was received more than 10 minutes ago is final for this purpose: the sweeper frames it up to its last part with no tail, in whole groups of 16 and then a smaller last group (down to one part). A smaller frame compresses somewhat worse; the A/B measures it.
5. **Every stream, not only `output`.** The same rule covers `output.provider`, `output.tsidx`, `output.consol`, `output.idx`, `continuity.state.jsonl` and the other append-only files of a zone (codec 1, plain zstd; codec 2 and 3 stay for `output`). The imported session files (`import/<session>/<file>`) are written once, at the end of a provider session, and read back and compared before the provider's file is removed: they are framed whole, all but the last part, right after that read-back, by the same transaction. On a real store they were about half of the raw bytes and none was framed. Nothing is dropped as derived: `output.provider` and the import entries hold what the provider's files held, and the files they came from are gone; `output.idx` and `output.tsidx` are small and read by every history read, so they are compressed, not dropped.
6. **Gate unchanged.** The worker asks the same question as a pass: does any running srv lack a readers file (`who_blocks`)? The answer is cached for 60 seconds per srv so an event does not scan processes. A build that starts later refuses the store (the version stamp), as today. An srv on a home of its own is not counted (#8572).

**Failure cases.**
- *A frame fails or is interrupted:* the transaction rolls back, the raw rows stay, the group is skipped in memory for this process and tried again by the sweeper at the next pass. Nothing is lost and nothing is half written.
- *A crash between write and delete:* the frame and the delete are one transaction; after a crash there is the raw rows or the frame, never neither and never an unreadable mix.
- *Another srv version that cannot read the new frames:* the readers file gate (above). Codec 1 and 2 and 3 are already read by every build that reads frames at all, so a new stream in codec 1 needs no new gate.
- *A pane showing history never sees a gap:* readers use a snapshot and read logical bytes; a frame replaces its rows in one commit, so a read sees the rows or the frame. A read that crosses the line between them is already the existing path.
- *Write cost on a busy window:* one frame is about a 1 MiB compress, a write, a decode and a compare, once per 1 MiB appended. Measured on the copy (section 7) as milliseconds of write lock per group and the number of groups a busy hour makes. The typing budgets of `SPEC_TYPING_INSTANT_AND_NO_LONG_STALLS` apply: the worker runs off the write path and never holds the lock across a group.

## 5. Gates

- Content: every frame is compared byte for byte before its rows go (existing); `history_guarantee_tests` stay green; new tests: a pane open, a resume and a history read return the same bytes after a group is framed at the boundary, with the tail at its new size, and after an import entry is framed.
- Size: raw bytes at rest after a busy hour are about the live tails only (target: at most about 2 MiB per live conversation, and nothing else raw but files under one group).
- Speed: no key-to-paint regression (checked on the A/B copy and on a busy window in a task dev build).
- The panel's old fields are removed from the RPC types and tests; any visible change gets macOS and Linux look checks.

## 6. Open choices

1. The one-time conversion at the next srv start (section 3): longer first start by the rewrite time. *Decided (AgentY, 2026-11-30):* fine; the changeset says so, the panel shows nothing.
2. *Decided (AgentY, 2026-11-30):* the largest-histories list is dropped from the panel (section 2); the Audit pane keeps the per-agent numbers.
3. The live tail at 1 MiB (fall-back 2 MiB) and the quiet time of 10 minutes (section 4) are set from the A/B and may change by the measured numbers; neither changes what the person sees.

## 7. Build order

The size win comes first, so each PR ships on a measured win: (1) the framer: boundary events, no time margin, the 1 MiB tail, every stream, import entries framed on import (#48888's PR; before and after sizes on a copy of a real store); (2) the automatic reclaim request (section 3); (3) the kind counters, their one-time fill and the RPC change; (4) the panel and the Storage table (Jory's look; macOS and Linux checks). The A/B copy is one copy of the store file, worked on only there.
