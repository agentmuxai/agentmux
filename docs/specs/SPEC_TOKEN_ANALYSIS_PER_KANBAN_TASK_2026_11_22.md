# Spec: a token analysis on every Kanban task

**Status:** active. Approved; build in progress (task #48385): PR 1, the shared `usage_of` parser. Drafted 2026-11-22; revised 2026-11-30 to tokens only (no dollar figure, no price table). Author: Tansy@narko. Task #48384 (build: #48385).
Code read from origin/main; Rust and frontend facts are read, not run. Outside facts are cited in section 3 and were fetched on 2026-11-22.

## 1. The ask, as a requirement

Every Kanban task gets a token analysis: where its tokens went, broken down by the task's stages, tallied until the task reaches Released, when the tally is final. It is one framework for every provider and harness, native and container agents, agents on other machines, tasks that change hands, several agents or several pull requests on one task, compactions, fresh sessions, restarts and upgrades. Producing it must itself cost close to zero model tokens. The point is to see where spend is waste (rework rounds, re-reads, oversized tool answers) so it can feed the Wishlist.

## 2. What AgentMux already records (and what is missing)

| Fact | Where | Gap for this ask |
|---|---|---|
| Every agent output line is appended in one place, `transcript::append`; the Audit reads lines as they pass, with a cheap substring test first, and writes small rows through a queued writer thread (`backend/audit_activity/`) | srv | Turn rows carry a cost, but `AuditCost` folds fresh input and cache writes into one `input`; day files are kept 30 days |
| A turn's usage and `total_cost_usd`, from the `result` line | `audit_activity/line.rs` | One number per turn: a turn that crosses a stage change or a task switch cannot be split |
| Per-call usage of the main agent (`message_start` and `assistant` frames; subagent frames carry `parent_tool_use_id` and are skipped), the compaction state and calls since the last compaction | `backend/context_reading.rs` | Counts context size, not spend; skips subagents |
| Codex: the reading srv takes from the session file after each turn | `subprocess/codex_context.rs` | Same |
| Route models: usage read from each response's bytes, with the provider's own charge when it reports one and the 5-minute and 1-hour cache split | `backend/model_gateway/usage.rs` | Per response, not stored per task |
| Who held which task when: `Store::work_held_at(agent, at_ms)` over `db_work_events` (claimed, started, tracked, then ended by completed, submitted, released, expired, cancelled, assigned, taken back) | storage/work_board.rs | The history is kept 30 days after a task finishes, so an after-the-fact join loses old tasks; the Audit already uses this definition of "the task an agent was on" |
| A task's source column (`backlog, research, specd, progress, needs, review, merged, released`), its PRs (`prs`, `pr_rollup`), merged and released facts | `columnOf`, `work_prs.rs`, `work_card_prs.rs` | Computed from state; no time-in-stage record except the events |
| A live, session-local token store with the four-field split, by provider and by agent | `frontend/app/store/token-usage.ts` | Not persisted; resets on reload (the 2026-08-18 accounting report, §2.4 and §5.6, says so) |
| A shared Kanban: each task has one home machine that owns its lifecycle | `SPEC_SHARED_KANBAN_ACROSS_MACHINES_2026_11_01.md` §3.3 | A remote agent's spend has to reach the home machine |

So today nothing can answer "what did task N cost, and where". The inputs exist; nothing joins them at the time the spend happens, and nothing keeps the join.

## 3. Research: what current practice says, and what we adopt

Sources, fetched 2026-11-22. Claude Code's transcript files and Codex's rollout files have no published schema: facts about them come from third-party parsers and issue reports, marked (3P). The server reader must be tolerant and versioned.

1. **OpenTelemetry GenAI conventions** (Development status, not stable; moved to `open-telemetry/semantic-conventions-genai`). Inference spans and metrics carry `gen_ai.usage.input_tokens` (which *includes* cached tokens), `output_tokens` (includes reasoning), and the subsets `cache_read.input_tokens`, `cache_write.input_tokens`, `reasoning.output_tokens`; the Anthropic mapping sums `input + cache_read + cache_write` into the inclusive input. The operations include `chat`, `invoke_agent`, `execute_tool`; `gen_ai.conversation.id` is set only when a real one exists. **Adopt:** the vocabulary (names and the inclusive/subset meaning) for export and display; **not** the wire: they are still in flux, and we are not building a tracing backend.
2. **Anthropic usage and caching.** The usage object has `input_tokens` (uncached, after the last breakpoint), `cache_creation_input_tokens` with the `ephemeral_5m` and `ephemeral_1h` split, `cache_read_input_tokens`, `output_tokens`. Prices are multiples of base input: 5-minute write 1.25x, 1-hour write 2x, read 0.1x, and 0.05x or 0.025x for the newest models. **Adopt:** store the buckets, never a pre-summed number; price from a dated table (the multipliers differ by model and change).
3. **Claude Code.** (3P) The transcript writes one line per content block; each repeats the message id, request id and usage, and only `output_tokens` grows across the repeats: one dataset had 52,530 lines for 23,179 responses. Dedup key `(message.id, requestId)`, keep the last line or the per-field maximum. Subagent usage lives in separate files under the session. A `compact_boundary` system record and an `isCompactSummary` user record mark a compaction, whose summarising call is an ordinary call with its own usage. One release wrote subagent usage mid-stream (an `output_tokens` of 2 to 16), fixed in a later one. Claude Code's own OpenTelemetry output (off by default) has `claude_code.token.usage` by `type` (input, output, cacheRead, cacheCreation), `claude_code.cost.usage`, and an API-request event with the same fields, `request_id`, `query_source` (main, subagent, auxiliary, compact) and, in recent versions, agent and parent agent ids; its docs call cost an approximation. **Adopt:** dedup rule, the `query_source` idea for causes, compaction markers. **Do not rely on** its telemetry: it is opt-in, and the transcript srv already receives has the same numbers.
4. **Codex.** `token_count` events carry `total_token_usage` and `last_token_usage` (`input_tokens`, `cached_input_tokens`, `cache_write_input_tokens`, `output_tokens`, `reasoning_output_tokens`) and `info` can be null; cached tokens are *inside* `input_tokens` (3P); the model is on the turn context, not on the event. **Adopt:** subtract cached from input at ingest so buckets never overlap; carry the model forward; take per-event `last_token_usage`, or the delta of `total_token_usage`, and guard null and repeated events.
5. **Observability products** (Langfuse, LangSmith, Helicone, OpenLLMetry). Langfuse keeps `usage_details` and `cost_details` as keyed, *exclusive* buckets, lets an ingested cost override an inferred one, and groups by `sessionId` and tags. LangSmith sums input in one field with cache and reasoning detail beside it, prices the most specific bucket first, does not back-fill prices, and links a pull request's cost through repository and branch. Helicone and OpenLLMetry attach session and association properties to each call. **Adopt:** exclusive buckets; "a measured cost wins over an estimate"; a unit-of-work id on every record (here, the task id), joined at write time.
6. **FinOps guidance.** Track cost per outcome (here, per merged pull request) as a distribution, not only a mean; cache hit rate is `reads / (reads + writes + uncached input)`; attributing consumption to an agent or a feature is hard and there is no accepted method for multi-agent work. Per-PR methods are vendor-authored: spend divided by merged PRs, sessions joined by repository, branch and time. **Adopt:** cache hit rate and cost per merged PR as the two headline ratios; an explicit unattributed bucket instead of a guess.

**What is confirmed at a primary source and what is not** (the build must not take an unconfirmed item as fact):

| Item | Status |
|---|---|
| OpenTelemetry usage attribute names and the Anthropic mapping; Development status | Confirmed: the convention repository's own documents |
| Claude Code's OpenTelemetry metric, event and attribute names; cost is an approximation | Confirmed: its own monitoring page |
| Anthropic's usage fields, the 5-minute and 1-hour cache split, the 1.25x, 2x and 0.1x multipliers | Confirmed: the provider's prompt-caching page |
| **The newest models' cache-read multipliers (0.05x, 0.025x)** and any per-model price | Not used by the build (tokens only, section 4.7). **Unconfirmed.** Read from a fetched copy of the page, not checked against the provider's price list; the price table's first version is built from the provider's own pricing page, model by model, with the date |
| `service_tier` in the usage object | Not verified |
| Codex `TokenUsage` and `TokenCountEvent` field names | Confirmed: OpenAI's protocol source. Whether `output_tokens` already includes reasoning is **unconfirmed** |
| Codex rollout file layout, cached tokens inside `input_tokens`, model carried from the turn context | **Unconfirmed**: third-party parsers; the reader is checked against real files from the installed version in PR 1 |
| Claude Code transcript: one line per content block, the dedup key, the subagent files, the compaction records, the mid-stream under-count in one release | **Unconfirmed**: issue reports and third-party parsers; there is no published schema; PR 1's fixtures are real lines from the installed version, and a drift counter (§4.12) watches it |
| Langfuse, LangSmith, Helicone, OpenLLMetry behaviour | Confirmed: each product's own documentation |
| Phoenix | Not fetched; not relied on |
| FinOps Foundation guidance | Confirmed: its own page; the per-pull-request methods are vendor-authored, not a standard |

What this implies, in one paragraph: normalise to non-overlapping buckets at ingest; dedup before summing; read every file that belongs to the unit of work, subagents included; count compaction as its own spend; keep tokens as counts and show no money figure; define the unit of work by joining at write time with an explicit unattributed bucket. Everything here is deterministic parsing of data already on disk, so it can run with no model.

## 4. The design

### 4.1 One principle: srv counts, no agent ever does

No agent counts, reports or summarises its own tokens, and nothing in an agent's instructions asks it to. srv reads the lines it already receives and keeps a ledger. The cost of the framework is a substring test per transcript line (the Audit's own cost) and one small batched write per second; **zero model tokens**. A model-written explanation of a tally ("why was this one dear?") is optional, on demand, and never needed for a number (§4.9).

### 4.2 The record: a ledger keyed at write time

A new table in the identity store, next to `db_work_events`: `db_work_spend`, one row per

`(work_id, stage, agent, host, provider, model, cause, basis)`

holding counters (adds): `calls`, `uncached_input`, `cache_read`, `cache_write_5m`, `cache_write_1h`, `output`, `reasoning`, plus `first_at`, `last_at`. Buckets never overlap (§3.4); the OpenTelemetry-style inclusive totals are computed on read.

- **Write-time join, not a query-time join.** The task, the stage and the cause are decided when the call is counted, so the ledger does not depend on transcripts, the 30-day Audit day files or the 30-day event history. A transcript compacted, trimmed or deleted later changes nothing.
- **Aggregates, not rows.** A task ends as a few dozen rows, about a few kilobytes. No raw per-call log is kept (nothing to prune, nothing to leak).
- **The unit is one API call** (one deduplicated message id), not one turn: a turn can span a stage change, and per-call counting is what makes causes possible.
- **Exactly-once.** srv keeps a per-transcript-zone high-water mark (the byte position of the last counted line, written with each batch) and dedups message ids inside the tail it re-reads after a restart or upgrade. Counting is idempotent: replaying a transcript adds nothing.

### 4.3 Stage

The stage is the task's *source* (`backlog, research, specd, progress, needs, review, merged, released`) at the moment of the call, from the same `columnOf` the board uses. The source ids are fixed and stable; a board's renamed, merged or split stages (SPEC_KANBAN_CUSTOM_STAGES) only change the *labels* the view draws, so editing stages never rewrites data. Spend by an agent holding the task is almost always `progress`; `needs` (blocked on a question) and `review` (sent back, then reworked, or answering a reviewer) show where the rework went; `backlog`, `research`, `specd` get the leader's filing and routing work; `merged` and `released` get follow-up work (a fix after merge). The per-stage view also shows the *time* in each stage from the history events, because tokens per hour is a better efficiency number than either alone. The time is working-state minutes from the events, not calendar time: a gap the size of a sleep adds nothing (srv has no suspend or resume handler, so the rule is by gap size).

### 4.4 Attribution: three bases, and a bucket for the rest

Each counted call gets a `basis`:

1. **`held`** (exact): the agent held the task when the call happened, by `work_held_at`, the one definition the Audit already uses. An agent holding several tasks at once is attributed to the one it took last, as the Audit does; the row says `shared` so the view can say so.
2. **`named`** (exact for that call): a leader or any agent that holds no task, and the call issued a `Tasks` action naming task N (enqueue, update, complete, accept, send back, hold), or the call that immediately reads its answer. The transcript says so in the `tool_use` block; only the task number is read, never the text.
3. **`spawned`** (exact): a worker or subagent opened by an agent that held a task at the time; its calls go to that task until it claims one of its own. Claude subagent frames inside the parent's own transcript always follow the parent.

Everything else (messages, worker checks, the person's questions, an idle wake-up, a leader's routing that names no task) is **`unattributed`**: kept per agent and day in the same table with an empty `work_id`, shown as an "agent overhead" line, and never spread over tasks and never guessed from a message's length (the Audit's estimate-by-length basis is not used here). Reviewers that run outside AgentMux (the review bot, Codex's review) report no usage to srv: they are **not counted**, and the card says "outside review: N rounds, tokens not counted" using the rounds from the PR events. (Decision 4.)

### 4.5 Sources: one parser, four readers

One shared function in srv, `usage_of(line) -> Option<CallUsage>`, replaces the three places that parse usage today (the Audit's `line.rs`, `context_reading.rs`, the agents translator) so there is a single reading of the wire. It returns the six buckets, the model, the message id and whether the call is main, subagent or compaction. It has fixtures taken from real lines, and a version-tolerant reader that treats an unknown shape as "no usage", never as zero.

- **Claude** (native and container; both reach `transcript::append`): `assistant` and `message_start` frames, deduplicated on `(message id, request id)`, keeping the per-field maximum; the turn's `result` line is a cross-check only (a mismatch is logged as a counter, not corrected). Subagent frames are counted under the parent. A call whose version is known to under-report subagent output is flagged `lower_bound`.
- **Codex:** the per-event `last_token_usage` (or the delta of `total_token_usage`), cached subtracted from input, model carried from the turn context, null and repeated events ignored.
- **Route models:** the gateway's `UsageTap` result per response (its token counts only; a charge the provider reports is not stored).
- **Other providers** that report no usage: nothing is counted, the agent's rows say `not measured` (never 0), and the totals say so; no estimate by length. Today this is Codex until its reader ships (PR 3), Gemini and ACP agents: srv receives no usage from them now, so their share of a task is blank, not zero.

### 4.6 What the breakdown shows

- **By stage** (the headline), **by agent and model**, **by kind** (uncached input, cache write, cache read, output, reasoning where reported), with the cache hit rate `read / (read + write + uncached)`.
- **By cause**, set when the call is counted, from the *kind of the event before it* in the same transcript, counts only: the person's prompt; a message from another agent; a tool result (the tool's name); a compaction summary being rebuilt (the first calls after a compaction boundary, using the state `context_reading` already tracks); the compaction call itself; a CI or review notice; an idle wake-up note; subagent work.
- **Tool-result weight**, the one number that finds oversized answers: for consecutive main-agent calls, the growth of the prompt between them is the size of what the tool in between returned. The per-node accounting spec (SPEC_PER_NODE_TOKEN_ACCOUNTING_2026_08_03) derives exactly this on the frontend for the live pane; srv does the same from the same usage fields. Stored per `(tool name)`: calls, total and largest growth. Never the result.
- **Waste signals**, all counts: rework rounds (sent back, or review to progress again, from the events); CI rounds (failed check runs from the PR events); the same tool called with the same target repeatedly in a session (counted in memory by a hash, only the repeat count is stored; no path or text); compactions and the calls spent rebuilding after each; the share of spend with cause "rebuilt after compaction".

### 4.7 Counts, not money

Tokens only. No dollar figure appears anywhere (card, roll-up, `Tasks get`, `Tasks tokens`), there is no price table, and no "list price" or "measured" label. A task shows its **total** (the sum of the buckets below) and, beside it, the **buckets**: fresh input, cache read, cache write (5 minutes and 1 hour kept apart in the store, shown as one unless asked), output, and thinking where the provider reports it separately. No composite "weighted" figure is built: the buckets and the cache hit rate sit beside the total, which is enough to see that a cache-heavy task's total is mostly cheap reads, so a plain total does not mislead. A provider that reports no usage (Gemini, ACP agents, Codex until its reader ships) shows "not measured", never 0.

### 4.8 What is final at Released, and late spend

When a task's source becomes `released`, srv stamps `closed_at` and the tally is **final**: the totals shown on the card and in roll-ups are the sums up to `closed_at`. Spend counted later for the same task (a fix after release, a reopen) goes to the same ledger under the stage `after_release` and is shown as a separate line ("+12k after release"); the final figure does not move. A reopened task is a decision for the person, not an automatic re-open of the tally. A task cancelled or failed closes the same way (the spend is real); its roll-up is tagged so it is not counted as a cost per merged PR.

### 4.9 Where a person and an agent see it

- **The task card:** a "Tokens" section: a stacked bar by stage (labelled with the board's own stage names, the source id on hover), a total with the buckets and the cache hit rate, then three tabs (by agent and model; by kind; by cause) and a short "worth a look" list (rework rounds, the largest tool answers, compaction rebuilds). `unattributed overhead` and `outside review: not counted` are named lines, never hidden. Counts only: nothing in it can show a prompt, a message or a value.
- **The per-board roll-up** (it lives in Tower's Tokens section, `SPEC_TOWER_TOKENS_SECTION_2026_11_22.md` §4.6, which also adds an hourly per-account, per-agent, per-model aggregate written by the same hook in the same transaction; one parser, one counter, one vocabulary): tokens per merged pull request as a median and the 90th percentile (a mean hides the heavy few), per task kind, the dearest stages, and the cache hit rate trend. Cancelled and failed tasks are listed apart.
- **An agent reads its own tally cheaply:** `Tasks get` gains one line (about 40 tokens): `tokens: 1.2M total (fresh 80k, cache read 1.0M, cache write 90k, output 30k), progress 71%, review 22%, cache hit 94%, rework 2`. `Tasks tokens <id>` returns the detail on request and is never added to claim, heartbeat or complete answers, so a tally costs an agent nothing unless it asks. A new `Tasks tokens` with `board` and a period gives the roll-up.
- **On demand only:** an "Explain this" action (the person's click, or an agent asking) may spend model tokens writing a paragraph from the counts; it is never run on its own. Out of the first build.
- **The Wishlist:** a task whose waste signals pass a threshold can offer "file a wish with these numbers" (one click, counts only). Thresholds are a setting; nothing is filed automatically.

### 4.10 Other machines, hand-offs and several agents

- Each machine's srv counts the calls of its own agents (it is the one that sees their transcripts), against the task's `work_id` and home board. Each machine then sends the home machine, over the channel the shared Kanban already uses, its **cumulative** rows for the task, keyed by `(host, agent, stage, cause, basis)`. The home machine **replaces** that host's rows with the received ones (set, not add), so a retry, a duplicate or a replay can never double-count. The home machine accepts a share only when (a) the sender's proven peer identity matches the host the rows name, (b) every row is that host's own, and (c) the task is one that host's agents held or were sent. A share that names another host, covers a task the host never held or was sent, or would lower a closed task's final figure is **refused and counted** (a counter per host, shown to the person in the card's "no report" line as "N shares refused"), never merged. An offline machine's share arrives when it is back; until then the card says "no report from <host> since <time>" (the host's display name in the product only).
- A task that **changes hands** keeps one ledger: the rows carry the agent. Several agents or several pull requests on one task add up; the by-agent view shows the split.
- A **fresh session** or a **restart** changes nothing: tokens are counted per call, and the high-water mark carries across.
- An agent **renamed or deleted** keeps its rows (the agent uid is stored with the display name at the time).

### 4.11 Privacy and security

Counts, ids, model names, tool names and times only; never a message, prompt, thought, file path, command or value. The cause tags are a fixed set. The shared parser reads fields and drops the line; nothing of the line is stored, matching the rule of the token-count check (#48285). The table lives in the local store and travels only to the task's home machine over the existing authenticated peer channel. The spec, its PRs and the card text contain no real host names or inventory.

### 4.12 Edge cases

| Case | Behaviour |
|---|---|
| Streamed duplicates of one call | Dedup on message and request id, keep the per-field maximum |
| Usage missing or an unknown shape | Counted as "not reported", never as 0; the total says so |
| Codex null `info` or a repeated `token_count` | Ignored; delta against the last total |
| A turn spanning a stage change | Per call, so each call takes the stage it happened in |
| Task changes hands mid-turn | The call takes the holder at its time (`work_held_at` is at call time) |
| An agent holds two tasks | The one taken last, flagged `shared` |
| Task moved to another board | Rows follow `work_id`; the ref shown is the new one |
| Two hosts count the same call | Cannot happen: only the agent's own machine counts its calls |
| Clock skew between machines | Stage comes from the home machine's events, with the call's own time from the agent's machine; a call within the skew window of a stage change takes the earlier stage (documented, small) |
| Compaction | Its call is counted (cause `compaction`); calls after it are `rebuilt` until a call with fresh user input |
| A transcript is deleted or rotated | The ledger is unaffected; the high-water mark restarts at 0 only for a new zone |
| srv restarts during a batch | The mark is written in the same batch as the counters; the tail is re-read and deduped |
| An upgrade changes a provider's line shape | Unknown shapes are "not reported"; a counter of unread lines per provider is kept so a drift is seen |
| A task with no spend | The card shows "no tokens counted yet", not zeros |
| Late spend after Released | §4.8 |
| Ledger size | A few KB per task; kept as long as the card exists, independent of the 30-day history retention |
| A provider changes how it counts | Buckets are stored as counted; a reader fix applies from then on and is noted in the card's "not measured" line, nothing is re-priced (there is no price) |
| Backfill | Optional, last: turn-level rows from the Audit's last 30 days for tasks still on the board, flagged `backfilled`; not in the first build |

## 5. Build plan (task #48385, after approval)

| PR | What | Who can do it | Look check |
|---|---|---|---|
| 1 | srv: one `usage_of` parser with all six buckets, fixtures from real lines (Claude, Codex, a route response); the Audit and `context_reading` switch to it; `AuditCost` keeps the cache-write split | Rust (Opaz or an srv owner) | none |
| 2 | srv: `db_work_spend`, the hook beside the Audit's at `transcript::append`, per-call counting for Claude with dedup, high-water marks, stage and `held` attribution, tests (replay adds nothing; a stage change mid-turn) | Rust | none |
| 3 | srv: `named` and `spawned` bases, subagents, Codex and route-model sources, the unattributed bucket | Rust | none |
| 4 | srv: causes, tool-result weight and the waste counters from the events and PR events | Rust | none |
| 5 | srv: close at Released, the late-spend line, the `Tasks get` line, `Tasks tokens` (task and board), RPC types, MCP text | Rust | none |
| 6 | srv: the cross-machine cumulative share (set, not add), "no report since" | Rust | none |
| 7 | Frontend: the card's Tokens section, the per-board roll-up, i18n, tests; `token-usage.ts` keeps the live display and its popover gains a link to the task's tally; stage labels use the board's own stage names | frontend (Tansy) | card and roll-up, macOS and Linux, narrow and wide, light and dark, 100% and 150% |
| 8 | Operator Config seed: one line, "AgentMux counts tokens for you; do not count or report your own"; wishlist link | with PR 5 | none |
| 9 | (optional) backfill from the Audit's day files; an "Explain this" action | later | none |

PRs 1 and 2 are the whole value for a task on the same machine; 3 to 6 widen it; 7 can start against PR 5's types.

### 5.1 Build order when the tokens on the card are the first thing wanted

The requirement behind the first build is after-the-fact visibility of what a task used, on its Kanban card, as token counts; setting budgets and showing dollars are not wanted (the operator's answer to open question 1: tokens only). That moves two things, and nothing else:

1. **A read goes into PR 2.** PR 2 also adds the one read the card needs (the task's rows, summed), so the ledger is readable the day it exists; the `Tasks get` line and the board roll-up stay in PR 5.
2. **PR 7 is split.** 7a is the card's **token line**: the total, the buckets (fresh input, cache read, cache write, output, thinking where reported), the cache hit rate, and the named lines "agent overhead is not in this" and "outside review: not counted". It needs only PR 2's read, so it ships right after PR 2. 7b is the rest of the Tokens section (stacked bar by stage, the three tabs, "worth a look") and the board roll-up, after PRs 3 to 5.

No budget, limit, warning colour, threshold or money figure is built; the wishlist offer in section 4.9 stays optional and last. PR 1 (the parser) is the same under any answer to the open questions.

### 5.2 The read PR 2 adds, as the card receives it

One optional field on the card, `tokens`, next to `prs` and `pr_rollup` (an older srv omits it and the drawer shows nothing; the frontend never recomputes it). All values are counts:

| Field | Meaning |
|---|---|
| `total` | the sum of the five buckets, up to `closed_at` once released |
| `fresh_input`, `cache_read`, `cache_write`, `output` | the buckets (cache write is the 5-minute and 1-hour counts added) |
| `thinking` | only where the provider reports it apart from output; omitted otherwise |
| `cache_hit` | `cache_read / (cache_read + cache_write + fresh_input)`, 0 to 1, null when nothing was read |
| `calls` | API calls counted; 0 means srv counts for this task and has seen no spend |
| `final` | the task is released and the figure no longer moves |
| `after_release` | tokens counted after release, omitted when none |
| `not_measured` | display names of agents on the task whose provider reports no usage, omitted when none |
| `lower_bound` | some counted calls come from a version known to under-report |
| `outside_review_rounds` | review rounds by a reviewer outside AgentMux, from the PR events |

The frontend type is `KanbanCardTokens` in `kanban-types.ts`; the Rust side serialises to exactly these names.

### 5.3 The board roll-up read

The roll-up (section 4.9) needs one read of its own, not a field on every card: an RPC `kanban.tokens` with `{ board?: slug, range: "7d" | "30d" | "all" }` (the board's slug; absent means the default board; the range is by the day the task closed, or by its last counted spend while open). It answers, all counts, over the tasks of that board in the range:

| Field | Meaning |
|---|---|
| `merged` | `{ tasks, median, p90 }`: the final token total of each task whose pull request merged (a task's several pull requests count once, together), as a median and the 90th percentile |
| `by_kind` | `[{ kind, tasks, median, p90 }]`, the task kinds (spec, build, fix, research...) with at least one merged task, largest median first |
| `stages` | `[{ name, total }]`: tokens by source stage summed over the tasks in range, largest first; spend after release is not in it |
| `cache_hit` | `cache_read / (cache_read + cache_write + fresh_input)` over the range, null when no input |
| `not_counted` | tasks in range with no counted spend (calls 0) |
| `apart` | `{ cancelled: { tasks, total }, failed: { tasks, total } }`: closed without merging, listed apart and not in `merged` |
| `top` | the five heaviest tasks `[{ ref, title, total }]`, `ref` as the board names it (`#12`, `work#12`) |

The cache hit rate trend over time needs the hourly aggregate of the Tower spec (`db_token_usage`) and comes with it; the first roll-up shows the range's single rate. The view is Tower's Tokens tab, third part ("Tasks"); until the tab exists the same read can serve the Kanban's own board menu.

Order: PR 1, PR 2 with the read, 7a, then PRs 3 to 6 and 7b. Frontend work before PR 2 lands is limited to the card's types and fixtures (a task with no spend, one stage, five stages with rework, a released task with late spend), which I can write against the agreed read shape and test with vitest.

Fixtures for PR 7 and screenshots for the task: a task through five stages with rework, a task with unattributed overhead, a released task with late spend, a board with 40 tasks. No window modals.

## 6. Where this spec disagrees with, or adds to, the task text

- Calls, not turns, are the unit (the task text says "reply"; the same thing, made exact).
- Stage ids are the eight fixed sources, never a board's stage names (renaming must not change data).
- The Audit's estimate-by-length basis is not used: unattributed is shown as unattributed.
- No money figure and no weighted unit: the operator chose tokens only. The task text's "money figure only where a price is known" is dropped.

## 7. Open questions for the operator

1. **Dollars: answered by the operator, tokens only.** No dollar figure and no price table; the card shows token counts and their buckets.
2. **Overhead:** agent work that names no task (messages, routing, the person's questions) stays in a per-agent "overhead" line and is not spread over tasks (recommended); or spread by share of attributed spend, which makes the numbers add up to the account total but invents a split.
3. **After Released:** the tally is frozen, and later spend is a separate "after release" line (recommended); or a reopened task reopens the tally.
4. **Outside review:** not counted in the first build, and the card names the review rounds (recommended); or ask the review service to report its own token use for each review so it can be added (a change in a private repo, to schedule separately).
