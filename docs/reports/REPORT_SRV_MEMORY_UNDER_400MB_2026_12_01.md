# Report: srv memory under heavy use, and a plan to keep it under 400 MB

**Status:** analysis. The code read and one measurement are complete; step 0 of the plan (srv reporting its own memory) ships with this report, and the later steps are not built.

Date: 2026-12-01, measurement added 2026-12-02. The measurement gave process figures only, with no heap breakdown: it sizes the fixed part of srv and leaves one question open, which step 0 of the plan answers (sections 7 and 8).

## 1. The question

On a heavily used workstation (about 25 agents, 60 to 100 panes, conversation histories of tens of MB each) the backend process `agentmux-srv` was seen at roughly 630 to 690 MB working set and 800 to 820 MB private memory, after about 32 hours of uptime, with 187 threads and about 3,100 handles. The requirement: find what holds that memory, and say how to keep srv under 400 MB at that scale.

Two facts frame everything below:

- **Private memory is larger than the working set, by about 170 MB.** So the bulk is private commit (heap, and a little thread stack), not mapped files, and part of that commit is not even resident. The three object databases map up to 256 MB each (`mmap_size`, `srv-core/src/backend/storage/store.rs:388`), but mapped pages are shared, not private, and on that machine the three files are 6, 8 and 15 MB.
- **srv has no allocator of its own and no heap tuning outside Linux.** There is no `#[global_allocator]` in the workspace. `srv/src/malloc_arenas.rs` caps glibc at two arenas and pins the mmap threshold at 64 KB; its own notes measured a resident size of about twice the live heap without it. On Windows and macOS nothing equivalent runs, so memory that large short-lived allocations pushed the heap to can stay committed.

## 2. Method and confidence

Half A is a read of `crates/srv`, `crates/srv-core` and `crates/common`. Every constant, cap, insert site and missing eviction named here was read in the code. **Every MB figure is an estimate**, built from the caps and from assumed entry sizes (a `serde_json` object is a `BTreeMap`, about 0.6 to 1 KB before its content, because `preserve_order` is off) and from usage this read cannot see: how many subagents, Shell-tool jobs and transcript files the machine has.

Half B is one run of a build of current main on a second Windows test machine under a scripted load (section 8). It could take the process's figures but no heap breakdown, so it measures the part of srv that does not depend on long use, and bounds some rows from above. Where it and the estimates disagree, the measurement wins; where it is silent, the figure is still an estimate and is marked so.

Paths are relative to `crates/`; `core/` is short for `srv-core/src/backend/`.

## 3. Ranked causes (estimates at the scale above)

| # | Cause | Est. MB | Bound today | Confidence |
|---|---|---|---|---|
| 1 | Memory the heap keeps after large short-lived allocations (section 4.5) | 150 to 400 | none | inferred; measured on Linux in an earlier record (section 8), not on Windows |
| 2 | Subagent watcher: parsed events of every subagent, for as long as the agent's pane is open | 50 to 300 | 2,048 events per subagent; no cap on subagents | cap verified, size estimated; not loaded by the measurement |
| 3 | Event broker's kept events: Bash output, Shell-tool output, system samples, each stored twice | 50 to 200 | 1,024 per scope, plus a second copy | verified; only the system samples were loaded by the measurement |
| 4 | SQLite page caches | up to 45 | fixed by settings and by the files' sizes | verified |
| 5 | Decoded transcript frame cache | 15 to 60 | 12 frames | verified |
| 6 | Thread stacks: 187 threads | under 20 | none | bounded by the measurement: a whole srv with 150 threads held 89 MB |
| 7 | History session index: metadata of every transcript file on the machine, held twice | 10 to 15 here (5,430 files); 100 or more on a machine with tens of thousands | none (one entry per file) | structure verified, count read; the measurement with 5,004 files bounds it at 20 |
| 8 | Tool status cache that never evicts | 5 to 20 after 32 hours, growing | none | verified |
| 9 | Smaller capped items (file icons up to 32 MB, reducer event ring, live replies, per-agent queues) | 20 to 50 | capped | verified |

**What the measurement fixed.** A new srv with 25 agent panes, a session index of 5,004 files and 150 threads holds 89 to 99 MB of private memory (section 8). So the number of agents and panes, the session index, the thread stacks, the SQLite caches and the process's own base (rows 4, 6, 7 and most of 9) are together **about 100 MB of the 800**. The other 700 MB comes from what builds up with use and uptime: rows 1, 2, 3, 5 and 8.

**What is still open.** How that 700 MB splits between structures that are alive (rows 2, 3, 5, 8: 120 to 580 MB by the estimates, about 350 at their central values) and memory the heap keeps after it was freed (row 1: the rest, so also about 350 at the central values). The measurement had no heap breakdown and could not say. If the live part is near 600 MB, row 1 is small and rows 2 and 3 are larger than estimated here; step 0 of the plan reads this on the machine itself.

A separate risk, not part of this figure: a window whose connection stops reading can hold 50 to 400 MB in its outbound queue (section 4.3). It did not happen in this case: the machine's log has no `lane full` line since srv started.

## 4. Inventory

### 4.1 Agent side

| Structure | Holds | Grows with | Bound | Est. MB |
|---|---|---|---|---|
| `SubagentState.events` (`core/subagent_watcher/types.rs:251`, pushed at `jsonl_change_steps.rs:435`, trimmed at `:439`) | One parsed event per line of a subagent's transcript. Assistant text and progress text are kept whole; tool inputs and results are cut to 500 characters (`parse.rs:25`, `:29`) | Subagents per agent session, over time | 2,048 events per subagent (`MAX_SUBAGENT_EVENTS`). A backfill reads the 200 newest files (`types.rs:258`); subagents seen live are not capped. Dropped only when the agent is unwatched or its pane is pruned (`mod.rs:782`, `:874`) | 50 to 300 |
| Codex app-server `SessionState.items` (`core/blockcontroller/app_server_protocol.rs:272`) | Every completed item of the thread as a JSON object | Turns in one thread | none: cleared on a new thread only | 0 unless an agent uses that controller; then 10 to 100 each |
| Live reply state (`core/transcript/live.rs:141`) | The fragments and rebuilt text of the reply being streamed | Size of the streaming message | reset at each turn; two 16 MB fallbacks fill only if the shared store write fails (`live.rs:54`) | 1 to 10 |
| Controller queues (`core/blockcontroller/persistent/mod.rs:398`, `:412`; `subprocess/mod.rs:182`) | Whole stdin lines, including images | Messages arriving during a start or stop | deferred 64; pending and subprocess queues uncapped | about 0 at rest |

### 4.2 Event broker

`Broker.persist_map` (`core/mps.rs:367`) keeps the last N events of an event name per scope, so a window that reconnects can replay them. `persist_event` (`mps.rs:620`) stores each event **once per scope and once more under a global scope**, as a full clone, and reserves room for N entries when a scope is first seen (`Vec::with_capacity(num_persist)`, `mps.rs:633`).

| Kept event | N | Scope lifetime | Est. MB |
|---|---|---|---|
| Bash tool output (`bashwrap/src/mps_client.rs:62`, `srv/src/server/container_tool_chunk.rs:40`) | 1,024 per agent pane | until the pane closes (`srv/src/sagas/close_pane.rs:471`) | 25 to 130 |
| Shell-tool output (`core/shell_node.rs:754`) | 1,024 per shell | **outlives the agent's pane**: only the cap of 512 exited shells evicts (`shell_node.rs:97`); running shells are not capped. About 115 KB is reserved per shell even for one line | 5 to 60 typical, far more with heavy Shell use |
| System samples (`core/sysinfo.rs:27`, `:1291`) | 1,024, about once a second, each a JSON object with a key per CPU core | forever | 12 to 20 |
| Install output (`srv/src/server/install_task.rs:68`) | 1,024 per install session | no purge found | a few |

Terminal output is **not** kept here (it is published with a keep-count of 0, `core/blockcontroller/shell/file_ops.rs:138`), and terminal history is not held in memory at all: it lives in the file store on disk.

### 4.3 Panes, windows and network

| Structure | Bound | Est. MB |
|---|---|---|
| Per-window outbound lanes (`core/eventbus.rs:49`, `:53`) and the connection's own pending list (`srv/src/server/websocket.rs:86`) | 8,192 priority events and 256 background events, counted in events, not bytes. A terminal burst is one event of up to 256 KB raw (`core/blockcontroller/shell/pty.rs:38`), larger once base64 in a JSON value | 0 to 5 healthy; **50 to 400 per stalled window** |
| RPC reply queue (`core/rpc/engine.rs:220`) | **unbounded channel** | about 0 healthy |
| Tool status cache `DockSnapshotCache` (`core/dock_snapshot.rs:68`) | **none**. The one-hour age limit runs only when an entry is read (`:90`), and `evict_block` (`:126`) has no caller outside tests | 5 to 60 after days, growing with every tool call |
| Reducer event ring (`common/src/event_log.rs:63`) and broadcast channel (`srv/src/bootstrap/plumbing.rs:35`) | 4,096 and 1,024 events; a layout event carries a whole layout tree | 3 to 15 |
| Agent terminal line buffer (`core/blockcontroller/shell/translation.rs:13`) | cleared above 1 MiB but keeps its capacity | 2 to 25 |
| Paired-device feeds (`core/viewer/feed.rs:30`) | 1 MiB each, 16 feeds | 0 to 16 |
| LAN caches, message de-duplication, held notes, nonces | capped or tiny | under 5 together |

### 4.4 Stores, indexes and caches

**SQLite.** Three object stores each keep one connection with `cache_size=-8000` (8 MB) and `mmap_size` 256 MB (`core/storage/store.rs:383`). Three small stores keep one connection at the default 2 MB. Each of the two file stores keeps a writer, a checkpointer and up to four idle readers at the default (`core/storage/filestore/core.rs:132`). Worst case about 54 MB of page cache; on the machine in question the three object stores are 6, 8 and 15 MB and its file store 144 MB, so **at most about 45 MB**. There is no in-memory database and no full-text index.

**History session index** (`core/history/index.rs:548`). One `SessionMeta` per transcript file on the machine, about 1 KB, held in `sessions` and again in `meta_cache`, plus id lists by working directory and by identity. A code comment records 63 thousand sessions on a heavy machine; the machine in question has 5,430 (its start-up log lines). A refresh builds the new maps beside the old ones and writes the cache file from one whole serialized buffer, so its peak is about twice the steady size. Estimate **10 to 15 MB** steady here, and 100 MB or more at tens of thousands of sessions.

**Decoded frame cache** (`core/storage/filestore/frames.rs:169`). 12 frames, each the raw frame (1 MiB, up to 4 MiB for older frames) and its compressed bytes. **15 to 60 MB.**

**Other caches.** File icons, 32 MB LRU (`core/file_icons/cache.rs:16`). Withheld-secrets matcher, a few MB normally. Editor line index, token ledger, git facts: under 10 MB together. The file store's 128 MB "cache" (`core/storage/filestore/core.rs:36`) holds file metadata only and is under 1 MB in practice.

**Reducer state** holds ids, tab lists and layout trees only, and drops deleted objects: under 1 MB.

### 4.5 Large short-lived allocations

These are freed again, but each one pushes the heap up, and without heap tuning the peak can stay committed.

| Path | Held at once | Peak |
|---|---|---|
| Opening or searching a past conversation: `parse_file` (`core/history/claude_adapter.rs:661`) reads the whole transcript, then holds a slice per line, a parsed value per line, the message list and the serialized answer | whole file, several times over | 150 to 300 MB for a 100 MB transcript |
| Loading a terminal's history (`srv/src/server/files.rs`, `srv/src/server/http_pty_shell.rs`) | the whole stored output, 2 to 3 copies | 50 to 150 MB at the 50 MB per-terminal cap |
| Session index refresh (4.4) | old and new maps, plus the serialized cache file | 2 to 2.5 times the index |
| One agent output line (`core/blockcontroller/persistent/stdout_reader.rs`) | the line, its parsed value, a normalized copy, a base64 event | about 5 times the line; 50 MB for a 10 MB tool result |
| Progress watcher (`core/reactive/progress_watcher.rs:54`) | up to 4 MB read per active agent every 3 s | about 20 MB with five active agents |
| `get_all::<Block>()` on periodic paths (147 `get_all` call sites) | every block's meta decoded | small each, constant churn |

**Threads.** The runtime is tokio's default (`srv/src/main.rs:50`): one worker per logical CPU, up to 512 blocking threads, and about 26 named long-lived threads. The machine in question runs 187 threads. Stacks are reserved and committed as they are used. The measurement bounds the committed part: a whole srv with 150 threads held 89 MB of private memory, so 187 threads cannot account for more than about 20 MB.

## 5. Held twice

| Data | Copies |
|---|---|
| Every kept broker event | its scope's list and the global list (4.2) |
| Session metadata | `sessions` and `meta_cache` (4.4) |
| A cached transcript frame | raw and compressed (4.4) |
| Bash and Shell-tool output | the broker's kept events and the transcript on disk |
| An event on its way to a window | cloned per subscribed connection (`mps.rs:592`), wrapped again, then serialized |
| A streaming reply | the raw fragments, the rebuilt text, and the live file |
| Reducer events | the event ring and the broadcast channel's slots |

## 6. What reports memory today

- Every 30 s on Windows: the log line `commit attribution` (target `mem_attribution`, `core/sysinfo.rs:518`). Its `agentmux_mb` is the sum over all of the install's processes, not srv alone.
- At start: `history: index built` (with `discovered`), `history: loaded the saved metadata cache` (with `entries`), and `boot_timing`.
- A full outbound lane logs `ws egress ... lane full` (`core/eventbus.rs:350`).
- The `tower.sample` call returns each process's private working set and an hour of history.

**Nothing logs or exposes srv's own heap, or the size or count of any structure in section 4.** That gap is step 0 of the plan.

## 7. Plan to stay under 400 MB

Savings are estimates at the scale of section 1 and are not additive where they overlap. Order is by saving against cost.

| Step | Change | Expected saving | Cost |
|---|---|---|---|
| 0 | A periodic log line and a debug call with srv's own private memory, the bytes srv has allocated and not freed (srv counts its own allocations; the system's allocator stays), its thread and handle counts, and the count and estimated bytes of the structures that decide the split: the broker's kept events by event name, the subagent watcher's events, the tool status cache and the frame cache | none; answers the open question of section 3 on the machine that has the problem, and makes every later step measurable and regressions visible | three counter updates per allocation, and one walk of the counted structures every five minutes, whose duration the line reports |
| 1 | Subagent watcher: cut assistant and progress text as tool text already is, keep full events only for subagents that are running or open in a pane, and reload an older one from its file when it is opened | 50 to 250 MB | a file read of some ms when an old subagent is opened |
| 2 | Heap: a modern allocator for srv on Windows and macOS (or the Windows segment heap), judged by step 0's allocated bytes against private memory | up to 150 to 400 MB of retained memory | a new dependency; CPU within a few percent on the Linux measurement |
| 3 | Read transcripts as a stream or by range instead of whole: the history view and search, terminal history, the progress watcher | removes peaks of 50 to 300 MB each, and with them most of what step 2 has to release | paging latency on very long sessions; more disk reads |
| 4 | Event broker: one stored copy per event (the global list refers to it), payload kept as serialized bytes, a byte cap per scope in place of 1,024 events, no reserve up front, Shell-tool scopes purged with their pane, system samples kept for two minutes | 40 to 150 MB | a shorter replay of Bash output when a window reconnects |
| 5 | Session index: one copy of the metadata, shared strings for working directory and identity, refresh in place, cache file written as a stream | about 5 MB here, 50 MB or more on a machine with tens of thousands of transcripts, and the refresh peak | none visible |
| 6 | Tool status cache: age out on insert, evict with the pane | 5 to 20 MB after a day, and the growth | none |
| 7 | Outbound lanes and the RPC reply queue: cap by bytes; a window that exceeds it is disconnected and resyncs | removes the 50 to 400 MB spike | a stalled window reloads its state |
| 8 | Frame cache: keep the raw frame only, cap by bytes | 10 to 40 MB | recompressing or rereading a frame in the rare path that needs the compressed form |
| 9 | SQLite: default page cache for the three object stores, two idle readers per file store | about 20 MB | slightly more disk reads |
| 10 | File icon cache: 8 MB | up to 24 MB | more icon reads from disk |

**Where it lands.** The fixed part is about 100 MB (measured). The use-driven live structures are about 350 MB at the central estimates and come to roughly 100 to 150 MB with steps 1 and 4. The retained part should fall to tens of MB with step 2 or 3. That is **250 to 350 MB in total**, under the target. Steps 5 to 10 add margin, stop the slow growth and remove the spike.

**Order of building.**

1. **Step 0 first, on its own.** After a day of ordinary use on the heavily used machine, its log gives the split the measurement could not: private memory minus the allocated bytes is row 1 (with the fixed part of section 8.5), and the per-structure bytes are rows 2, 3, 5 and 8. That is a log read, not a test run. The line is `srv memory` (target `srv_mem`), and `muxspect memory` gives the same reading on demand. The session index is not in it: its count is already logged at start, and the measurement bounded it.
2. **Steps 1, 4 and 6 can be built at the same time as that read.** They bound structures that have no bound today, and they are right whichever way the split falls.
3. **Step 2 or step 3 is chosen by step 0's numbers.** If private memory is far above the allocated bytes, step 2 is the large saving and step 3 follows to remove the peaks that feed it. If the two are close, step 2 saves little, and the weight moves to steps 1 and 4.
4. **If allocated bytes are far above the sum of the counted structures**, something this read did not find is holding memory. Step 0 shows that as an unaccounted remainder, and the next step is an allocation-site profile of that build on a test machine that has the debugging tools.

In the case of point 4 this plan does not yet reach 400 MB, and says so: steps 1 and 4 together save 90 to 400 MB by their estimates, and only the upper half of that range is enough if nothing is retained.

## 8. Half B: the measurement

### 8.1 What was run

One run on a second Windows test machine, not the heavily used one: a `task dev` build of main at `2ee823c7d` (srv 0.60.50) on its own empty data home, 9.5 minutes from the window coming up, inside a 30-minute cap. The load:

- 25 scripted agents (`scripts/ui-screenshots/fake-claude`, no model), each playing one turn with three Bash tool calls of 4,000, 3,000 and 12,000 lines of output.
- Two terminals, each printing a large file twenty times.
- A session index of 5,004 transcript files: 3 real ones, 5,000 synthetic three-turn sessions and one synthetic session of about 15 MB. No real history was copied to the machine.
- One conversation of 471 KB opened in the conversations view and closed again.

### 8.2 What was not run

- **No heap breakdown.** The machine has no Windows debugging tools and the run had no elevated shell, so there are no allocation stacks and no allocated-against-committed figures: only the process's own figures.
- **No subagents and no Bash wrapper.** The scripted agent writes its tool results straight into its output stream. It starts no subagents, and its Bash output does not pass through the wrapper that publishes kept events. So the subagent watcher (row 2) and the broker's kept Bash and Shell-tool output (row 3) were not loaded. No real agent ran beside the scripted ones, for lack of model quota.
- **No long conversation.** The synthetic transcripts belong to no agent, so the 15 MB one could not be opened from the conversations list. Question 3 below was tried with 471 KB only.
- **No long uptime.** The process lived ten minutes; the case in section 1 is 32 hours.

### 8.3 The figures

Private memory and working set in MB of 2^20 bytes.

| Snapshot | Private | Working set | Handles | Threads |
|---|---|---|---|---|
| First process: 25 agent panes idle, index of 3 files | 69 | 108 | 1,129 | 124 |
| The same, 40 s later, after the 25 turns and the terminals | 82 | 123 | 1,233 | 131 |
| Second process (a restart, so that the index read the 5,004 files; the 25 agents restored, idle), 2 minutes after the window came up | 89 | 128 | 1,291 | 150 |
| After the 25 turns and the terminals | 93 | 133 | 1,333 | 150 |
| The 471 KB conversation open | 96 | 136 | 1,341 | 148 |
| 2 minutes after closing it | 99 | 139 | 1,528 | 149 |

### 8.4 What it answers

The four questions half A left for the measurement:

1. **Live heap against private memory: not answered.** It needs the heap's allocated and committed bytes, which this run could not take.
2. **Live bytes under the subagent watcher, the session index and the broker: not answered for the watcher and the broker** (not loaded). The session index is bounded: the process that started with 5,004 files held 89 MB against 69 to 82 MB for the one with 3 files, so the index is at most 20 MB, in line with the estimate of 10 to 15.
3. **Whether opening and closing a long conversation leaves private memory higher: not answered for a long one.** With a 471 KB conversation private memory rose 2.6 MB while it was open and another 2.4 MB in the two minutes after it closed. That is the same pace as the creep before it (see below), so it shows no effect of its own, and a transcript a hundred times larger is a different case.
4. **Threads and committed stack: answered as a bound.** A whole srv with 124 to 150 threads holds 69 to 99 MB, so the stacks commit little. The 187 threads of the heavily used machine cannot account for more than about 20 MB.

### 8.5 Findings

- **The fixed part of srv is about 100 MB.** 25 agents, their panes, a session index of 5,000 files, 150 threads, the databases and the process's base fit in 89 to 99 MB of private memory. An idle scripted agent costs under 3 MB (69 MB over 25 agents, counting the base as zero), in fact less.
- **So the 800 MB is not a cost per agent or per pane.** The heavily used machine runs about the same number of agents and holds eight times as much. The difference is what the run did not load: 32 hours of real turns, subagents, Bash and Shell-tool output through the wrapper, long transcripts read whole, and whatever the heap keeps after all of that.
- **A turn's tool output costs little while it is live.** 25 turns of 19,000 output lines each added 13 MB in the first process and 5 MB in the second.
- **A slow creep, not explained.** The second process grew about 10 MB in under nine minutes, 5 MB of it in the last six with almost nothing happening. Two known candidates: the broker's system-sample list, which fills over the first 17 minutes (12 to 20 MB by the estimate of section 4.2), and heap retention under the periodic reads of section 4.5. The run was too short to see whether it flattens.
- **Handles rose by 187 in three idle minutes** (1,341 to 1,528). Handles are not memory, and the heavily used machine has about 3,100 after 32 hours, so this does not continue at that pace. Step 0 should log the handle count so that it can be read against time.

### 8.6 An earlier measurement that bears on row 1

`docs/specs/SPEC_SRV_MALLOC_ARENA_CAP_2026_10_18.md` records a Linux run of the same kind of scripted load: 12 agents for 60 rounds took srv from 38 to 111 MB while its live heap stayed at 38 to 46 MB, and the memory glibc held free grew from 3 to 43 MB. The cause named there is large short-lived buffers (transcript parts, serialized frames) leaving holes between long-lived allocations. That is row 1, measured, on one platform. The remedy that followed is compiled for Linux with glibc only; the same record says no before and after of the Windows heap was made. This run did not make one either.

### 8.7 Verdict

The measurement rules out agent count, pane count, the session index and thread stacks as the cause: together they are about 100 MB. It does not split the remaining 700 MB between live structures and retained heap. A second scripted run would not close that either, because no script reproduces a day and a half of real subagents, tool output and history reads. Step 0 of the plan does, on the machine that has the problem, from its log.

Already read from the heavily used machine, with no run: 5,430 transcript files in the session index; no `lane full` line since srv started; 187 threads and about 3,100 handles; database files of 6, 8, 15 and 144 MB. Those reads moved the session index down the ranking and ruled out a stalled window. The `commit attribution` line was no help: its figure covers every AgentMux process together.

## 9. Not determined

- How many subagent transcripts and Shell-tool jobs the machine has; whether any agent uses the Codex app-server controller. These decide rows 2 and 3.
- How the 700 MB that builds up with use splits between live structures and retained heap (sections 3 and 8.7).
- Whether the 3,100 handles point at something this read missed. Handles are not memory; the measurement saw 1,100 to 1,500 on a new process and a rise of 187 in three idle minutes, with no cause found.
- Whether the slow creep of section 8.5 flattens once the system-sample list is full.
- How the Windows heap behaves under this load. Everything in row 1 is inference from the Linux measurement and the allocation pattern; the measurement here had no heap figures.
- The remote-pane history ring described in the remote panes spec: no implementation was found in srv outside tests, so it is not counted.
