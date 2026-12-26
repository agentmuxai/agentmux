# Spec: getting a conversation back after the history store is damaged

**Area:** history store

**Date:** 2026-11-19, rewritten 2026-12-25 against main `ac48e5b949`
**Author:** Opaz@charlie
**Type:** Spec (what a repair restores from, and who is told; no new copy of a conversation)
**Status:** proposed. Read from the code and one machine's store; nothing was run for it.
**Related:** `SPEC_HISTORY_COMPACT_FORM_ONLY_2026_11_23.md` (one copy, and why), `SPEC_AGENT_TRANSCRIPT_SINGLE_COPY_2026_10_19.md`, `scripts/recover-shared-transcripts/` (the offline tool).

## 1. In short

The first version of this spec asked for a cheap second source **before** each line was written only once. That order has been overtaken: since 0.60.46 a line is written once, with no setting, and since 0.60.65 the old second copies are removed by default. No second source was built.

So the question is no longer when to turn write-once on. It is: **the store is damaged tomorrow; what comes back?** Today: every row that can still be read, and nothing for the rows that can't.

The recommendation is smaller than before:

1. **A repair also reads the provider's own session files.** They already hold every session that has not ended, outside the store, at no extra writing.
2. **Damage that the regular check finds is reported and repaired**, not only logged.
3. **The notices say what is true now.**

The 48-hour journal is dropped, and no backup of finished conversations is made (§6).

## 2. What is written today

| What | Written | Kept |
|---|---|---|
| A defined agent's lines | once, to its zone in the shared store | for good |
| The same line in the channel's own store | only when the shared store refused it; it is sent on once the store takes lines again | until then |
| A reply in progress | `output.live`, in the shared store | until the reply is complete |
| The provider's session file (Claude Code) | by the provider itself, as a file of its own | until the session ends: a fresh start, an archive, a delete, or 7 days idle. It is removed only after a proof that the store holds it |
| Session files of the other harnesses | by the provider | not removed by AgentMux |
| A quick-launch pane (no agent) | twice, as before | as before |

**Is the compact form a second source? No.** It takes the place of the raw file, in the same database, in one transaction. The old file is gone after it. The same holds for the way very large files are handled in PR 11404: it decides when a file is rewritten, and adds no copy.

## 3. What protects the one copy today

Built since the first version:

- The SQLite bug that most likely caused the damage of October is fixed (SQLite 3.51.3 on 2026-10-20; 3.55.0 now).
- An acknowledged line survives a crash (`synchronous=FULL`).
- The store checks its structure at start and every 30 minutes (`PRAGMA quick_check`).
- A damaged zone gets no more writes. New lines go to the channel's own store, so they are not lost.
- **The app repairs the store by itself** at the next start with no other AgentMux running (`filestore/repair.rs`): it copies every readable row to a new file, checks it, swaps it in, and keeps the damaged file if any row was lost.

What is missing:

- **The repair restores lost rows from the per-channel copies only** (`restore_damaged`). Those copies are no longer written, and existing ones are removed. On the machine that was read, no channel store is larger than 1.8 MB. Where an old copy still exists it can give back old lines; for anything written since 0.60.46 there is no source.
- **A problem found by the 30-minute check goes to the log and nowhere else.** Nothing reads its result outside the tests: no notice, no repair. Damage is acted on only when a read or an append happens to hit it.
- **The notice promises too much.** It says the history views read this version's own copy. That copy now holds only the lines since the damage was found.

## 4. Sizes, and what one bad page costs

One developer machine, 2026-12-25, five agents with a history (a second, busier one holds 7.1 GB on disk):

| | |
|---|---:|
| Store on disk | 2.6 GB |
| Text in it | 6.8 GB, in 7,025 compressed frames |
| Largest conversations | 3.4 GB, 0.9 GB, 0.8 GB |
| Not yet compressed | 1.4 MB |
| Growth of the two busy conversations | about 2 MB of text an hour each |
| Provider session files outside the store | 143 files, 706 MB |

A frame holds about 1 MB of conversation in about 370 KB on disk, some 90 database pages, under one checksum. **One bad page therefore costs about 1 MB of conversation**, where before compression it cost 64 KB. This is the main reason not to leave things as they are.

## 5. The change

### 5.1 A repair reads the session files

After a repair that lost rows of an agent's conversation, for each session that the agent's own records name and whose file is still there:

1. Match the file's records against the repaired zone, with the matcher that already proves a session before its file is removed (`transcript/provider.rs`).
2. Put every record the zone lacks into the agent's own zone, as the end of a session does today (`import/<session>/…`), with secrets masked as there. Nothing is removed.
3. Say in the repair's result, per agent: what was lost, what came back, and from where.

**What this gives:** every line of a session that has not ended comes back, though beside the conversation and not at its old place in it: the session file has another line format, and nothing turns it back into the store's lines.

**It has to be shown, and today it would not be.** Nothing reads an agent's imported records: they are compressed and counted in the size of the history, and that is all. So it is already for what the end of a session imports, 625 files on the machine of §4. The reader that lists sessions from Claude Code's own files (`history/claude_adapter.rs`) understands this format, but looks only at files on disk. The change gives it the imported ones too: History shows each as a session of its agent, read-only, and names it by what it is: "From the session file" for what the end of a session imported, which was never lost, and "Recovered" only for what a repair brought back.

**What it does not give:** a finished session whose file has been removed; and harnesses other than Claude Code, for which there is no matcher.

**Order that must hold:** the hourly removal of ended sessions waits while the store is damaged, its repair is not finished, or it has not been checked yet since the start, and skips an agent whose own zone is marked damaged, so the file isn't removed while it may be the only source. A failed proof already removes nothing; this makes it certain.

### 5.2 What the check finds is acted on

When `quick_check` reports a problem, the store does what it does for a failed read: one notice, and a request for a repair at the next start. When the last repair failed and was given up, the check asks for another only a week later: it would find the same damage, and hold up every start. That wait holds back the check's request only. A read or an append that fails on an agent's history still raises that agent's notice and asks for a repair at once. The check names only the first problem it meets, so it can't tell new damage from the old; its notice says that no repair comes soon. A check that could not run (busy, interrupted) still says nothing.

### 5.3 The words

- While a conversation is damaged: new messages are kept; earlier ones may be missing until the repair; restart AgentMux with every window closed to repair it.
- After a repair (with the second pull request): how much came back, from where, and how much did not. No modal.
- The damaged file is kept whenever something was lost, as now.

### 5.4 Cost

No extra write while an agent works, and no extra disk. A repair takes longer by one read of the affected agents' session files.

## 6. Decided: no backup of finished conversations

After §5, one loss remains: a finished session on a damaged page, about 1 MB for each bad page. Decided: none is made, and one copy is kept. This agrees with `SPEC_HISTORY_COMPACT_FORM_ONLY_2026_11_23.md` §6.4.

| | Option | Writes | Disk | Leaves |
|---|---|---|---|---|
| **1** | **No backup** (chosen) | none | none | the loss above |
| 2 | Copy each frame when it is made, to a file beside the store | about 0.4 times the text: under 2 MB an hour at the growth above; a whole file again when a pass rewrites it whole | the store again: 2.6 GB there | almost nothing |
| 3 | A checked copy of the whole store every day | the whole store each day: 2.6 GB there | one to two stores | up to a day |

Neither 2 nor 3 helps when the disk itself fails; only a backup elsewhere does. If damage is ever reported again, option 2 is the one to look at first.

## 7. What was dropped, and why

- **The 48-hour journal.** It would write every line a second time to protect the last hours. The session file already holds those hours for Claude Code, and the first version's own rule was to avoid a second write. For harnesses with no matcher, a matcher is worth more than a journal.
- **The daily backup as a default.** See §6.
- **The setting, its two retention settings and the order of releases.** Write-once has no setting any more.

## 8. Build

Two pull requests.

**The first** needs nothing of §5.1's reading, and its words promise nothing from session files:

1. The check's finding raises the notice and the repair request (§5.2), with a test on a store with a damaged page.
2. The removal of ended sessions skips a damaged or half-repaired agent (§5.1), with a test.
3. The words (§5.3).

**The second:** the repair reads the session files, and History shows them (§5.1). Tests: a lost frame in an open session comes back once, not twice; a finished session is reported as not recoverable; a session of another agent is not touched; a crash between the repair and the import does the import at the next start.

**Before each merges:** one try in the running app, on a copy of a store with a deliberately damaged page (the second also with the session file beside it).

## 9. Not covered

A failed disk; a store deleted by hand; matchers for harnesses other than Claude Code; putting recovered lines back at their old place in the conversation.
