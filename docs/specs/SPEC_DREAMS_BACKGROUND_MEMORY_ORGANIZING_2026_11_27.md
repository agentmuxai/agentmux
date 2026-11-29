# Dreams: AgentMux organizes agents' memory in the background, and the Memory tab records every pass

**Status:** active. Approved by the operator 2026-11-29 with D1 to D6 as written; written for task #48766, built as #48767 in the steps of §10 (step 0, the real-model measurement, is not approved). Step 1 is under way: the record in srv.
**Author:** Loap-3@narko (2026-11-27).
**Scope:** a background queue in srv (`crates/srv`, `crates/srv-core/src/ambient/`), a store for passes and proposals, the Memory tab (`frontend/app/view/memory/`, `frontend/app/store/section-panes.ts`), and the existing memory history (`crates/srv-core/src/backend/memory/`). Nothing here is built yet. No code in this document.

Words: a **dream** is one pass of the organizer over one memory (one agent's personal memory, or Global Memory). A **proposal** is the new memory a dream writes, as a set of file operations with a diff; it changes nothing until applied. **Trusted text** is what a person typed or the agent itself wrote; **untrusted text** is anything that entered a session from outside (tool output, a web page, mail, another agent's message).

## 0. Summary

- **What it is.** A queue run by srv, in the background, that reads an agent's memory files and its recent session text from disk, asks a small cheap model to propose a tidier memory (merge duplicates, fix stale notes, drop what is settled, promote what recurs), and records the result as a **Dreams** entry in the Memory tab. It waits for review before it replaces anything.
- **What it never does.** Run in the agent's own session, start a turn there, or wake a stopped agent. Write anything where a public repo could carry it. Promote untrusted text into memory.
- **How long, and what it costs.** Not measured on a model yet (§8 says what was measured and what was not, and §10 step 0 asks for one bounded measurement). Nothing waits for a pass: it is background work, and the model call is limited by the existing 45 s background timeout. By arithmetic on measured input sizes and the catalog's Haiku prices, a pass on the largest personal memory on this machine (85 files, about 51k tokens of Markdown) is about ten cents; on a typical 7 to 12 file memory, about a cent; a pass after a compaction (summary plus index) is a cent or less.
- **How it is specified today.** It is not: no spec, report or code in the repository mentions it. What exists to build on is in §1.
- **The operator's compaction question (trigger T1).** Compaction is a good first trigger for Claude agents, and not enough on its own: it sees one session, and some agents never compact. Recommendation in §3 and D1.

## 1. What exists to build on (read in code, this branch)

| Need | What exists | Gap |
|---|---|---|
| Versioned memory with history, diff, revert | Personal: an append-only version table with content hash, `source`, `source_detail` (`storage/agent_native_memory_versions.rs`); every write inserts a version first; revert is a new version. Global: `db_bundle_versions` with `written_by`. A second, content-addressed record per agent (`memory/record.rs`). | Personal versions have no writer identity, and `source` is caller-supplied and **not sanitized** (Global's is). The daily prune keeps 50 versions per file and deletes older ones past 90 days (`memory/native_retention.rs`). |
| Memory UI with history and diff | `MemoryHistory.tsx` (a panel: revert in place, diff), `memory-history-model.ts` (flags jekt and external sources), sections registry `MEMORY_SECTIONS` (`store/section-panes.ts`) and `MEMORY_SPEC` (`view/memory/memory-instance.tsx`) | No "proposed" state: a version is always live. No apply or reject. |
| A background model call with no pane | `ambient/` runs the CLI bare (`-p`, a Haiku model, `--tools ""`, `--max-turns 1`, `--no-session-persistence`), with admission, coalescing, 45 s background timeout, 3 concurrent (`ambient/cli.rs`, `limits.rs`, `call.rs`), and a spend event per call | No memory purpose. It takes the account from a running block's environment, so a stopped agent has none. The gateway's caps do not apply to it. |
| Scheduling and a run ledger | Jobs and runs (`jobs/definition.rs`, `storage/job_runs.rs`: `cost_usd`, `cost_known`, `output_tokens`, `account_id`) | A fresh session with a chosen model is `spawn`, operator-made jobs only. A cron job sends text to an existing agent: not for this. |
| Session text | Per-agent record (`history/record.rs`), a search RPC, the Claude adapter that keeps only `text` blocks of user messages and drops `tool_result` | Whether the raw record keeps tool output was not verified. Transcript sizes not measured. |
| A reviewed, proposed change | `warden-jobs/job-update-diff.tsx`: a diff of what was proposed, accepted exactly as shown | Not memory. |
| Compaction signals | Claude: a `PreCompact` hook at the start (`bashwrap/src/precompact.rs`) and a `compact_boundary` frame at the end (`translator/claude.rs`). Codex: only a `/compact` sent from the composer, which runs a short app-server and emits the same two events (`subprocess/codex_compact.rs`). | Codex's own automatic compaction, Gemini and Copilot: a ≥50% context-drop heuristic only. |

## 2. Execution model: an async queue in srv, never the agent's session

1. **One queue, one worker at a time.** srv holds a Dreams queue. A pass is picked up when its rules allow (§3, §5) and runs alone: no second pass starts while one runs.
2. **Reads from disk, not from the agent.** The pass reads the memory files and versions from the store and the record, and recent session text from the history record. It never injects into the agent, starts a turn, or starts a stopped agent. An agent writing memory while a pass runs is handled in step 6.
3. **A fresh, tool-less model call.** The pass is an `ambient`-style call with a new purpose: the input is assembled by srv into one prompt, the model has no tools and one turn, and its output is **data** (a list of file operations in a fixed schema) that srv validates. A model with no tools cannot write a file, read another, or run anything: the worst a hostile input can do is change what it proposes, and §6 covers that. This is also why it never needs the agent's long session, which is the expensive thing to avoid.
4. **Which account and model.** A cheap small model (the ambient default is Haiku). The account is a decision the build must make, because a stopped agent has no block to take it from: default to the machine's default login, with the API account or a cheaper route used when the main account is limited (§5). D5 asks.
5. **The proposal.** For each file: an operation (`add`, `merge` of named files, `rewrite`, `remove`), the new text, a one-line reason, and the supporting evidence (§6). srv computes the diff itself from the base version and the new text; the model's own diff is never trusted or shown.
6. **Optimistic concurrency.** The pass records, for every file it read, the version hash of the head it read (and the index's). Apply checks that each touched file's head is still that version. If not, the proposal is marked `stale` and the dream is queued once more to re-read; a second stale result ends it as `held: memory changed` without writing. The agent keeps writing memory freely while a pass runs; a pass never overwrites a newer version.
7. **Apply is an ordinary versioned write by srv**, with `source = dream` and `source_detail = {dream id}` set by srv, so history, diff and revert work as they do now and a dream's change shows as one. The personal path must stop accepting `dream` (and the other reserved labels) from a caller, as the Global path already does (gap in §1).

## 3. When a pass runs ("opportune times")

Each rule is a trigger that adds a dream to the queue. A trigger only enqueues; §5 decides whether it runs now.

| Trigger | Fires when | Why |
|---|---|---|
| **T1, after a compaction** | Claude: a `compact_boundary` frame (the end, so the compaction itself is never delayed; the `PreCompact` hook is the start and is not used). Codex: the same frame after a composer `/compact`. | A natural cadence: the agent just distilled its session, so the compaction summary plus the memory index is a cheap, small input. It sees one session only. |
| **T2, idle** | The agent has no turn for N minutes (default 30) and has new session text since its last pass | The machine and the agent are quiet, the session is finished enough to read. Covers agents that never compact. |
| **T3, enough has built up** | At least K memory versions written (default 5) or B bytes changed (default 8 KB) since the last pass | Keeps a busy memory from drifting while avoiding a pass on an unchanged one. |
| **T4, nightly sweep** | Once a night in the operator's local day, per agent and for Global Memory | The cross-session cleanup (duplicates, stale notes, conflict copies, an index of dozens of files) that no single session shows. |

**Answer to the compaction question.** T1 alone is the simplest and cheapest, and I recommend it as the *first* trigger, but it cannot do the whole job: it reads one session, so merging duplicates and pruning an index of 85 files needs a pass over the files, which only T2 to T4 give; and it needs a signal. Today: Claude agents give a start and an end signal (read in code); Codex gives it only when the compaction was the composer's; Codex's own automatic compaction, Gemini and Copilot have no structured signal (the code uses a context-drop heuristic and its own spec says so), and an agent that never compacts never fires T1. So T1 needs T4 behind it. Recommended: **T1 for Claude and composer-compacted Codex, plus T4 for every agent and Global Memory; T2 and T3 later** (D1).

A pass **never delays a compaction**: it is queued after the boundary frame, in a separate process, and nothing in the agent's path waits for it.

## 4. What a pass reads and may write

- **Reads (a cap each, §8):** `MEMORY.md` and the files; for T1, the compaction summary (a trusted-agent text); for T2 to T4, the agent's recent session text since its last pass (user turns and the agent's own text, **without tool output**; the adapter already drops `tool_result`, and the build must confirm the raw record is not used instead). Conflict copies (`__conflict_<id>.md`) are read as ordinary files: today nothing merges them, so merging a conflict copy into its file is a first, clear use.
- **May propose:** add a note, merge several into one, rewrite one for clarity or to correct a stale fact, remove one that is settled or a duplicate, fix the index. A file keeps the frontmatter format the memory system uses.
- **May not propose:** a file outside the memory directory, a non-`.md` name, a change to a system-tier Global Memory entry, a file over the personal cap, any text that fails §6 or §7. srv rejects such an operation before it is shown.

## 5. What holds a pass back, and what pulls one forward

**Holds (the entry says why, §9):**
- The person is using the machine (input in the last minute) or the host is under load (the existing host-pressure signal).
- A pass is already running (one at a time).
- The account is short of quota: the pass is held, not failed.
- The memory has not changed and there is no new session text since the last pass.
- Dreams are paused (a global switch, §9).
- The agent is mid-turn (T2 waits for idle; T1 is allowed to run while the agent works, since it reads files only).

**Pulls forward:**
- **Spare quota in a window about to reset**: when the account has unused 5-hour window and the window is close to resetting, queued dreams run now (the operator's standing rule is to use up each window). The queue is ordered by value: Global Memory and the largest or most conflicted personal memory first.
- A cheaper route when the main account is limited: the API account or a cheaper model, if the person has set one (D5).
- A person pressing **Dream now** on an agent or on Global Memory.

## 6. Poisoning: untrusted text is never promoted without a person seeing it

The pass reads text that may have been written by an attacker (a page the agent browsed, an email, another agent's message). A model asked to "organize" may be steered by it. The defence does not rely on the model behaving:

1. **Provenance per input.** Every piece of session text in the prompt carries a label set by srv, not the model: `person` (a user-turn message that is not a marker block), `agent` (the agent's own text), or `untrusted`. Text inside a message-marker block (`[JEKT:` and the like) or that entered through a tool is `untrusted` and, by default, is **not in the prompt at all** (tool output is dropped; marker blocks are replaced by a one-line "a message from <sender> arrived").
2. **Evidence by citation, checked by srv.** Every added or rewritten claim must cite at least one quote from `person` or `agent` text (or from an existing memory file) that is a **literal substring** of that source. srv checks the substring; a claim with no checked citation is marked `unsupported`.
3. **Unsupported or risky operations cannot be applied on their own.** They show in the review with the label and the text, and apply only on a person's click. Risky means: a new instruction or command (a shell line, a URL to fetch or run, "always"/"never" rules that widen a permission), anything that looks like a credential (the existing `redact_secrets` runs on input and output), a change to an identity or permission note, or any text that quotes a marker block.
4. **No tools, schema-validated output, one turn** (§2.3), so there is nothing to hijack beyond the proposal itself, and a proposal that fails the schema is discarded.
5. **A person sees it before it replaces anything** (review-first, §9). With review on, a poisoned proposal is visible as a diff with its evidence; the build keeps this as the default.

## 7. The public-repo rule

Memory is private by default and there is no private or shareable marker on a personal file today. Global Memory is composed into the startup file in an agent's working directory, which can be a git repository, so what is in Global Memory can reach a public repo.

1. **A dream writes only to the memory store.** It never writes into a repo, a working directory or `CLAUDE.md`; the existing composition does that, as now.
2. **Personal to Global is never automatic.** A pass over a personal memory cannot propose a Global Memory entry; a pass over Global Memory reads only Global Memory and the sessions the person points it at (D3).
3. **A disclosure scan before any proposal that touches Global Memory.** Account ids, ARNs, hosts, key names, secret paths and the other categories the publish guard knows. Those patterns are kept in the guard's own repository, not here: the build calls the same scanner and does not copy the list, and a hit blocks the apply and names only the category. If the scanner cannot be reached, a Global proposal waits for a person.
4. **A dream never lifts text out of a private source into a public one**: the pass only moves text between files of the same memory, and its evidence quotes stay in the dream's own private record (§9), which is never exported.

## 8. Cost: the cap, and what was measured

**Caps per pass (defaults, all adjustable):** input at most 60k tokens (the largest memory on this machine is about 51k, so a pass on it nearly fills it; above the cap the pass reads the index plus the most recently changed files, oldest last, and says so in the entry); output at most 12k tokens; one model call, plus at most one re-read on `stale`; a spend cap of $0.25 per pass, checked before the call from the token counts, and a per-agent daily cap. The ambient path has no gateway cap today, so the build adds this one and records the spend with the dream.

**Measured (2026-11-27, file sizes only, no model run):**

| Memory | Files | Markdown bytes | Tokens at about 4 bytes each (an assumption) |
|---|---|---|---|
| Largest personal memory on this machine (it holds a duplicate conflict copy) | 85 | 203,876 | about 51,000 |
| A typical agent's | 7 to 18 | 9,400 to 26,400 | about 2,400 to 6,600 |
| This agent's | 12 | 20,725 | about 5,200 |

**Arithmetic, not a measurement:** the catalog price for the small model is $1 per million input tokens and $5 per million output (`model_gateway/catalog.rs`). 51k in plus a worst-case 12k out is about $0.05 + $0.06 = $0.11. A typical agent is about $0.01. A pass after a compaction is a few thousand tokens in and a small output: a cent or less. An agent on a login is limited by its plan's quota rather than dollars, so the entry shows tokens as well as cost.

**Not measured:** wall time of a pass, real output size, how good the proposals are, and the size of an agent's recent session text (the transcript sizes were not measured). The existing background timeout is 45 s for a call; Codex's own compaction of a 12.6k-token thread took about 2 s when it was checked (a different job). The build's first step measures a pass (§10 step 0).

## 9. The Dreams section in the Memory tab

A new section **Dreams** beside Global, Personal, Skills and Bundles (a `MemorySection` id, an item in `MEMORY_SECTIONS`, an entry in `MEMORY_SPEC`).

**The list**, newest first, one row per dream: when it ran; whose memory (an agent's personal, or Global); the trigger (compaction, idle, built up, nightly, started by a person); the state; files changed and the net size change; cost (tokens and dollars, or "plan quota"); and, for a held one, **why** ("held: you were typing", "held: account out of quota", "held: another pass running", "held: memory changed").

**States:** `queued`, `running`, `ready for review`, `applied`, `rejected`, `reverted`, `held` (with the reason), `failed` (with the error).

**One dream opened:** what it read (the files, the sessions, with sizes and the caps it hit), what it proposes per file with the diff (the existing diff component), each operation's reason and its evidence quotes with their provenance label, the `unsupported`/risky flags, **Apply** (all, or per file), **Reject**, and for an applied dream **Revert** (one click, as the history panel does now; it reverts all of the dream's versions as new versions). Confirmations are panels inside the element that asks, not modals.

**Controls:** **Dream now** (per agent and for Global Memory), **Pause all dreams** (a switch that holds every queued pass and keeps the queue), and a setting for review-first versus apply-on-its-own, per memory.

**Storage (new, in srv):** a table of dreams (id, memory, trigger, state, hold reason, model, account, base version hashes, read set with sizes, tokens, cost, times) and a table of proposals (per file: operation, base hash, new text, reason, evidence, flags). The dream's before and after text live in the dream's own record and are **kept with it**, not subject to the 50-version and 90-day prune, so an applied dream can always be reverted and its diff shown. A person's decision is recorded as the person; srv's apply as srv.

**Checks before the build merges:** the section needs a look check on macOS and Linux (it changes how something looks).

### 9.1 How it reads to the person: Compact, Dream and Prune

Three things sound alike and work on three different things. The person should be able to tell them apart from the words on the controls, without reading a spec.

| | Works on | When | What happens to what it touches |
|---|---|---|---|
| **Compact** | what the agent is working with right now (its context) | on request, or when the agent's context fills | shortened so the agent can keep going; the conversation and its stored history stay as they are |
| **Dream** | what the agent remembers (its memory files) | in the background, at quiet times | tidied into a proposal the person reviews first; an applied one can be reverted |
| **Prune** | the saved conversation record on disk | on request (not built, not specced) | old parts are trimmed to free space; this is the one that removes something |

Dream and Prune stay separate features. To the person the saved conversation is one thing, and it is simply the "compact" one: Prune acts on it. How it is stored inside (the conversion from the provider's own record to the form AgentMux keeps) is internal and is never shown or chosen: no tooltip, explainer, `en.json` string or History text says "raw", and no line offers a choice between a raw and a compact form. (The word appears in this spec only in the technical sections, §1, §4 and §12, about what the build reads.)

**The lines** (my rewording of the three drafts; the wording is for the person, so it says what is touched and what is not):

- **One line, shown in the Dreams section's header, and the same text in the other two places:** "Compact shortens what the agent is working with now. Dream tidies what it remembers. Prune clears old saved conversation to free space."
- **Dream, the section's tooltip and its "Dream now" button:** "Tidies what the agent remembers, in the background. Changes wait for your review." With review-on-its-own turned on for that memory: "Tidies what the agent remembers, in the background. Changes are applied and you can revert them."
- **Compact, replacing the composer strip's tooltip:** "Shortens what the agent is working with right now, so it can keep going. The conversation stays as it is." (The present text, "Summarize and trim this session's history now, instead of waiting for the CLI's own auto-compact threshold", says the history is trimmed, which reads as Prune. It stays accurate to say the context is shortened and the conversation is kept.)
- **Prune, for when it exists** (wording to use, not added to the strings until the feature is): "Clears old parts of the saved conversation to free disk space. What the agent is working with and what it remembers are not touched."

**Where each line appears.** The one-liner: the Dreams section header, the Compact control's tooltip footer, and the History storage section (the Audit pane's Storage section, where Prune will sit). Dream: the Dreams section (title tooltip, "Dream now", the empty state). Compact: the composer strip's Compact tooltip (`composerStrip.compactTip`) and the "Compact agents at" setting's description, which already speaks of context. Prune: the History storage section, next to its control, when built.

**Strings for the build's `en.json` list** (a new `memory.dreams.*` group, plus the one changed key and one shared one): `memory.dreams.title` ("Dreams"), `memory.dreams.explainer` (the one-liner), `memory.dreams.tip` and `memory.dreams.tipAuto` (the two Dream lines), `memory.dreams.dreamNow`, `memory.dreams.pauseAll`, `memory.dreams.empty`, the state names (`memory.dreams.state.queued`, `.running`, `.ready`, `.applied`, `.rejected`, `.reverted`, `.held`, `.failed`), one key per hold reason (§5, §9), the review panel's labels (Apply, Apply this file, Reject, Revert, the `unsupported` and risky flags), the trigger names (§3), and `composerStrip.compactTip` (changed). The Prune line is written here and added as `historyUsage.pruneTip` only when Prune is built, so no unused string is added. Strings go through the existing string-literal check; none is written inline in a component.

## 10. A build in steps

0. **Measure (needs the operator's OK, since it is a measurement run).** One pass with the real model on this agent's own memory (about 5k tokens) and one on a copy of the largest memory (about 51k), reporting wall time, input and output tokens and cost. This replaces the arithmetic in §8 with numbers.
1. **The record and the read-only UI**: tables, RPCs, the Dreams section, a "dry run" that builds the proposal without applying, and the conflict-copy merge as the first operation. No schedule yet.
2. **The runner and triggers**: the ambient-style purpose, the queue, holds and pulls, T1 and T4, the caps.
3. **Apply, reject, revert**: srv-side apply with `source = dream`, the personal `source` sanitizing, concurrency checks, retention for dream records.
4. **T2, T3, the quota-window pull-forward, the API-account route, Global Memory with the disclosure scan.**

Each step ships alone behind the review-first default.

## 11. Decisions for the operator, with a recommendation

- **D1. Trigger.** Compaction only, or more? Recommend **T1 (Claude and composer-compacted Codex) plus the nightly sweep T4 for every agent and Global Memory**; T2 and T3 in step 4. T1 is cheap and well-timed, T4 is what organizes across sessions and covers agents that never compact or whose compaction gives no signal.
- **D2. Apply on its own, or review first?** Recommend **review first for everything at the start**, with a per-memory setting to apply a personal dream on its own once the person trusts it, and a proposal that is `unsupported` or risky never applying on its own (§6).
- **D3. Global Memory included?** Recommend **included in the nightly sweep, always review-first, with the disclosure scan**, and never fed from a personal memory. This is the one that reaches every agent and, through the startup file, possibly a repository.
- **D4. Who reviews?** A personal dream by its agent's person; a Global dream by a person. This is a guard that is not about a forged operator voice, so it is flagged here on purpose: it exists because a dream of Global Memory writes text every agent will read, and an agent approving its own dream would remove the check. Recommend keeping it, and saying so if the operator prefers the agent to approve its own personal dreams.
- **D5. Account and model.** The machine's default login and the small model, with the API account used only when the person has set one and the main account is limited. Recommend this default, and asking before spending API money.
- **D6. Budget.** Recommend the §8 defaults: $0.25 per pass, 60k tokens in, with the cap shown in the entry when it cuts input.

## 12. Not in scope, and not looked at

Not in scope: a dream reading another agent's session, memory for providers other than Claude (the personal layout is Claude's only today; the others need their own paths), cross-machine memory sync (its own spec), and a dream that edits skills or bundles. Not looked at: the usage view's contents, the redactor's current call sites, whether `.gitignore` handling excludes the composed startup file from commits, how a stopped agent's account is stored for the model call, and the raw record's tool output.
