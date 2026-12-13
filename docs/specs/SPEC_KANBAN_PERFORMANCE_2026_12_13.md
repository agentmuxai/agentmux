# Spec: Kanban performance, very snappy, efficient, and no slowdown anywhere else

**Status:** active — slice 1 step 1 (the list sends an excerpt of the long texts) is in PR #9993; one shared follower, no per-task stringify, the hidden-window gate and sections 2 to 7 remain. Verified 2026-12-13.
**Date:** 2026-12-13. Repository: agentmux.

## 0. Why

A person typing in an agent's composer feels a delay, and the host log traces part of it to the Kanban. Over 55 hours of
logged runtime on a busy install, `kanban.list` (the whole board, every board) answered 12,893 times slow (40 ms or more):
5.1 MB on average, a mean 116 ms and a maximum 1,019 ms blocked in the window's websocket handler, 1,494 s in all, which is
27 s of blocked main thread every hour (about 234 slow answers an hour; they arrive about seven times a minute, often three
within 400 ms). It is the largest single cost in that log, and 13% of the slow composer keystrokes fall within a second of
one of these answers. Most blocked time overall (82%) was in frames of a window that was not focused, and the board's
reads are part of it: a window nobody is looking at keeps reading and rendering the Kanban.

Rendering is already windowed (`kanban-window.tsx`, overscan 800 px), so the cost is the data path: how much srv sends,
how often, how many copies of the board a window holds, and what the window does with each answer. Section 1 is the
smallest slice that removes the delay. Sections 2 to 8 are the full design.

## 1. The smallest safe first slice (approve this first)

Four changes, in this order. Each one is a PR on its own and each one is worth shipping alone.

1. **Summary rows on the wire.** `kanban.list` stops sending a task's long texts. Its `payload` (up to 100,000
   characters), `result` and `card.request_text` (up to 4,000) are cut to a short excerpt (400 characters); the drawer
   already fetches the whole task with `kanban.task` and reads those fields from that answer. The cut is a few lines in
   `kanban.rs` (`task_json` stays whole for `kanban.task`). Whatever else the card does not paint is found by the field
   audit in section 6 and cut the same way. This is the biggest change in bytes, and it needs no protocol change.
2. **One follower of the queue, one fetch per burst.** Every window view that shows the board today subscribes to
   `workqueue:changed` and fetches on its own: the pane (`kanban-model.ts`), the agent chips and the badge
   (`kanban-held.tsx`), the task index the links use (`kanban-task-feed.ts`), and the Atlas, which builds a second
   `KanbanModel` of its own (`atlas-work-store.ts`). One module subscribes once, waits for the end of a burst (300 ms),
   reads at most once a second, and hands the same answer to every follower. Nothing is subscribed when nobody follows.
3. **No whole-board JSON comparison per refresh.** `keepUnchanged` (`kanban-model.ts`) runs `JSON.stringify` on every old
   and every new task to find the unchanged ones: on a 5 MB answer that is about 10 MB of stringify on the UI thread,
   on top of the parse. It compares a row version instead (section 2.3).

Expected effect, to be confirmed by the measurement in section 6 before the PR claims it: the answer shrinks by the share
the long texts held (not yet measured: the field audit is the first thing the build does), a burst costs one read
instead of three or four, and the per-refresh stringify goes away. The bar is the budget table in section 3.

4. **Nobody looking, no reading.** While the window is hidden or not focused, the followers stop reading and the pane
   stops applying changes; one read when the window is focused again (the "is anyone looking" gate the round shares with the
   ticker and the spinners, used here, not built here).

What the first slice does not do: incremental changes, the index tier, srv-side cost, Done pagination. They follow in
the order of section 7.

## 2. Data design

### 2.1 Three tiers, so each consumer pays for what it shows

| Tier | What it holds | Who needs it | When it is loaded |
|---|---|---|---|
| Index | per task: id, board, number, title, state, holder, needs-the-person flag, version | link resolver, agent chips, the badge, the Swarm | while any such view exists (a few hundred bytes a task) |
| Rows | the summary row a card paints, for the board shown | the Kanban pane, the Atlas | only while a pane is visible |
| Card | the whole task: payload, result, history, tokens detail, media | the drawer | when a card is opened; cached while open |

A hidden or closed Kanban therefore holds only the index. The links layer and the agent chips need numbers, titles,
states and who holds what; none of them need a card's text.

### 2.2 One store per window, one subscription

A single module owns the board for the window: the index map, the rows of the shown board, the agents, the boards list.
Every consumer reads from it through signals; none calls `kanban.list` itself. The consumers today are the pane
(`kanban-model.ts`), the Atlas (`atlas-work-store.ts`, a second `KanbanModel`), the chips and badge (`kanban-held.tsx`),
the link index (`kanban-task-feed.ts`), the tower's token view (`tower-tokens.tsx`, which only wants the boards list) and
the People share panel (`person-share-action.tsx`, the same). The last two read the boards list from the store and no
longer fetch the whole board for it. Every window has its own store (each window is its own page); the number of
windows multiplies the work, which is a reason to keep each store small.

The agents' live state (working, idle, signed out) comes with the agents list, once, and a row refers to its holder by
id. Today every task row carries a full copy of its holder object.

### 2.3 Incremental changes, with a sequence and a resync

- srv keeps a change sequence number (`seq`, monotonic, starting at a random epoch on each srv start) and a bounded log of
  the ids each change touched (the last 2,000 changes).
- `workqueue:changed` keeps working as a nudge and gains a small payload: `{ epoch, seq }` (an older srv sends none, and
  the window then does a full read, as today).
- The window answers a nudge with `kanban.changes { epoch, since }`. srv replies with the rows that changed since, the ids
  removed, the agents and boards when they changed, and the new `seq`. When the epoch differs or `since` is older than the
  log, it replies `{ resync: true }` and the window does one full summary read. A window also asks `kanban.changes` every
  15 seconds while a pane is visible (30 when only the index is followed), because another AgentMux on the same computer
  changes tasks without raising an event here; an unchanged answer is a few bytes.
- Every row carries a `v` (its row version: the task's `updated_at`, the card's `updated_at`, the token call count). The
  window replaces a row only when `v` differs, so unchanged rows keep their identity and their mounted card, which is
  what `keepUnchanged` achieves today by stringifying. A changed row replaces one entry in a keyed store
  (`createStore` with reconcile by id), not the whole array.
- Bursts: srv publishes at most one nudge per 100 ms; the window reads at most once per second and a read in flight
  absorbs the nudges that arrive during it (one more read after it, not one per nudge).

### 2.4 The drawer and the full card

The drawer reads the whole task from `kanban.task` when a card opens (it already does for the history) and for the text
fields. While the answer is in flight it shows the excerpt it has. The answer is cached for as long as the card is open and
refetched when that card's row version changes, and for no other change.

### 2.5 Server-side filtering, and Done and Cancelled

- `kanban.list` takes `board` (one board's rows, or `all` for the index), so a pane showing one board asks for that
  board's rows only. Today the pane asks for `all` because it counts what needs the person on every board; that count
  comes from the index.
- A board answers its open tasks and the newest finished ones (Done, Cancelled, Failed): the last 7 days today, up to 500
  per board and 4,000 across `all`. The finished columns show the newest 50 and a "show more" that asks
  `kanban.list { board, finished_before, limit }` for the next page. The column header shows the count srv sends.

## 3. Budgets (numbers, all measured under section 6's stress run)

| What | Budget |
|---|---|
| Keystrokes slowed by Kanban work | 0 over 50 ms attributable to it (the [perf] lines name the handler) |
| Main-thread time to apply one change (a nudge, the read, the store update, the re-render) | under 4 ms median, under 8 ms at the 99th percentile |
| Main-thread time to apply a resync (a full summary read) on the operator's board | under 30 ms, in pieces no longer than 8 ms |
| Open the pane to first cards | under 100 ms on the operator's board size, under 250 ms at 5 times that |
| Scroll | 60 frames per second, no frame over 20 ms, on 5 times the board |
| Window hidden or not focused | 0 Kanban reads and 0 Kanban re-renders while it is; one catch-up read on focus, applied in under 30 ms |
| Blocked main-thread time caused by Kanban reads | from 27 s an hour (mean 116 ms, max 1,019 ms per read) to under 1 s an hour, no single read over 8 ms |
| Hidden or closed pane | 0 `kanban.list` calls, 0 timers other than the index's 30-second check, under 1 ms of main thread a minute |
| `kanban.list`, `all`, summary answer | under 500 KB where it is 5.1 MB today (a tenth), and growth under 1 KB per added task |
| A change's answer (`kanban.changes`) | under 20 KB for a burst of 50 changed tasks |
| Memory | rows are not kept for boards not shown; the index is under 400 bytes a task; no list grows without a cap |

## 4. Server side

What `kanban.list` does for each call today (`crates/srv/src/server/app_api/kanban.rs`, `work_board.rs`):

- It reads the rows in `work_board_list_in` under the work store's connection lock. The attachments (after, PRs, card
  PRs, media, tokens) are read in batched `IN (...)` queries, which is fine.
- On every list, the same function runs `number_unboarded` and a `NOT IN (SELECT ...)` scan to create missing cards
  (`ensure_card`). That is a write path on a read call; it belongs at task creation and at startup, with the list reading
  only.
- It builds each task as a `serde_json::Value` tree (`to_value`), then the `json!` answer, then the websocket frame: three
  copies of every row, all on the server's async worker thread through `spawn_blocking`, with the lock held during the
  first. The summary row is built once per row version and cached as serialized text (keyed by the row version); the
  answer is assembled from cached rows. A change rebuilds only the rows whose version moved.
- Per registered agent it reads the agent's state, colour and display name on every call. The agents list is its own part
  of the answer, sent only when it changed (hash compare), and rows refer to a holder by id.
- `kanban.changes` reads the change log, then only the rows it names.
- History is not in the list today (it is in `kanban.task`); the spec keeps it that way and pins it with a test.

## 5. Rendering

What re-renders per change today and what each part becomes:

- **Rows keyed by object.** The Atlas draws a task line keyed by the task object, which every refetch replaces, so its
  lists and edges rebuild on every read (dozens of rebuilds a minute were counted, in the minutes a person types). Every
  row list is keyed by task id, and the Atlas reads from the same store, so an unchanged task is the same object.
- **Whole-array replacement.** `setBoard(keepUnchanged(...))` replaces the signal, so every dependent memo (column split,
  counts, the filtered list) recomputes over every task. With a keyed store only the changed entries notify; the column
  assignment is kept per task and updated for the rows that changed; a column's list is the ids in it in rank order.
- **Counts.** `needsCountOf` runs in `kanban-held.tsx` and in `kanban-section-state.ts` over the whole list. The store
  computes the needs-the-person count once and per board, and updates it from the changed rows.
- **Windowing** stays (`kanban-window.tsx`). Row heights are cached by row version so a change does not re-measure the
  window.
- **Drag and drop** moves the card in the store at once (the person's own move is applied locally, marked by the
  sequence the answer returns) and srv's nudge for it is recognised and does not repaint the card.
- **Filters and search** run over the summary rows (title, kind, holder, state), which are all there is on a card, with the
  typing debounced; there is no text search over payloads today and none is added. If one is added later it is a server
  call (`kanban.search`), never a scan of rows in the window.
- Styling: no per-card style that depends on a global (the stage colours are CSS variables on the board), so a change
  does not invalidate styles for every card.

## 6. Measurement

- **Before any change in the build, audit the answer**: for a copy of a busy board, the size of each field summed over all
  tasks, ranked. The cut in section 1 follows that list. (The 5 MB figure is measured; the split by field is not.)
- **Stress fixture** (a testbed host, never the person's own machine): a board with a copy of a busy board's tasks at 1 and
  at 5 times the size, a script that changes 50 tasks a second for 60 seconds, and a composer typing at 100 keys a second
  in an agent pane in the same window, with a second window open. One run at each size; the cap is 30 minutes in all.
- **Read from the existing [perf] lines**: `slow-ws-handler` (kind, size), long tasks, long frames, and the slow-key lines
  per block. A re-run census per change: how many times each Kanban memo, store write and card render ran for one task
  change, with every one above once per change marked.
- **Tests that pin the budgets**: srv unit tests that the list answer has no field above its cap and that the history is not
  in it; a size test on a generated board (the answer for 2,000 tasks stays under the budget); vitest tests that one nudge
  causes one read for any number of followers, that a changed row replaces only its own entry, that a resync replaces the
  rows, that a hidden pane makes no call, and that an unchanged answer changes nothing.
- A CI check on the answer size so a later field cannot undo the work unnoticed (a generated board, a ceiling per task).

## 7. Order of work

1. Section 1: summary rows, one follower, no stringify, the focus gate (four small PRs; the first alone removes most of the load).
2. The field audit and the cut it names (follows the first PR, same area).
3. The index tier, and every consumer moved onto the store: no consumer fetches the whole board; a hidden pane makes no call.
4. `kanban.changes`, the sequence, the row versions and the resync; the keyed store in the window.
5. Server cost: cards created at creation, summary rows cached by version, agents sent only when changed.
6. Done and Cancelled paging, and the CI size check.

Each step is measured against section 3 on the stress fixture before it is called done; a step that does not move a
number is dropped, not stacked on.

## 8. Risks

- **A stale card.** A row not refreshed because a nudge was missed. The 15-second check and the epoch/sequence resync bound
  it; a card opened always refetches its task; a test kills the nudge and checks the next check repairs the row.
- **A missed or out-of-order change.** The sequence makes a gap visible: a window that sees `seq` jump asks for `since` its
  last; one that cannot be answered resyncs.
- **The drawer shows an excerpt.** In the first slice the drawer's text comes from `kanban.task`; while that is in flight
  it shows the excerpt with a loading state, never the excerpt as if it were whole. Tested.
- **Another reader of `kanban.list`.** The generated RPC list is the only caller list; the build greps the repository for
  every caller before it changes an answer and adds a test per consumer. The task's `payload` field stays in the type (a
  cut string), so no reader breaks; an older window talking to a newer srv reads the cut texts and shows the excerpt.
- **Other views slowing down.** The store's work is bounded by the budgets, applied in pieces under 8 ms; the stress run
  types in a composer and reads the same [perf] lines for it.
- **Several windows.** Each window reads on its own; the nudge carries no data, so N windows cost N small reads. If that
  proves too much, srv pushes the change to subscribed windows itself (a later step, with a measurement).
- **The index tier is a second copy of some fields.** One source (the same rows), a projection computed in the store, not a
  second fetch.
