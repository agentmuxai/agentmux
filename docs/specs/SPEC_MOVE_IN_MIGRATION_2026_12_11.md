# Spec: Move in — bring a person's scattered agent history into AgentMux

**Status:** active — PR #10008 ships the read-only first step (the stores it knows, the parsers, the dry-run inventory and plan, the pane); ingest, domains, the team proposal, dreaming and the ready environment follow in later PRs. The twelve questions in §20 are decided as written. Verified 2026-12-13.
**Date:** 2026-12-11
**Working name:** "Move in". Not cleared: no trademark or name search has been run; treat it as a working name
until one is.
**Builds on:** [`SPEC_HISTORY_COMPACT_FORM_ONLY`](SPEC_HISTORY_COMPACT_FORM_ONLY_2026_11_23.md) (the store's
lossless compact form, the provider-file proof and import), [`SPEC_HISTORY_STORE_COMPRESSION_AND_COMPACTION`](SPEC_HISTORY_STORE_COMPRESSION_AND_COMPACTION_2026_10_21.md)
(the store), [`SPEC_DREAMS_V2_AUTONOMOUS_PASSES_AND_HISTORY`](SPEC_DREAMS_V2_AUTONOMOUS_PASSES_AND_HISTORY_2026_12_09.md)
(condense, memory dreams, the history layer, privacy classes, budgets), the Skills catalog and the Kanban/Tasks
API. It is a public document: no personal data, quotes, account details or internal machine names appear in it.

## 1. Requirement

A person arrives with months of work spread across several agent tools: chat histories in each CLI's home
folder, chats in two or three editors, export files from web assistants, and the repositories and folders those
sessions ran in. Today, moving to AgentMux means starting from zero: the history is unreadable to the new
agents, the person's preferences and corrections are not in memory, and there is no team to continue the work.

**Move in** turns that pile into a working environment in one guided pass:

1. read-only discovery and an inventory of what exists;
2. a lossless import into AgentMux's own conversation store;
3. a domain map of what the person actually works on;
4. a proposed team of agents, one per domain, named for the domain and equipped with the relevant history and
   memory;
5. a condensed, checked memory per agent (dreaming) and skill proposals from repeated workflows;
6. a ready workspace: tabs, a seeded board, Vault requests and a short summary.

The person approves each step, originals are never modified, and the whole thing is reversible. The differentiator
is the last part: competitors import a chat log; this imports a *team* that already knows the person's work.

## 2. The hard constraints

- **Read-only toward every source.** Move in reads; it never renames, moves, rewrites or deletes a source file,
  database or export. The only writes are inside AgentMux's own data (history store, memory, tasks, boards,
  agent records).
- **Local by default.** Discovery, ingest, dedupe, clustering and the inventory are local and model-free unless
  the person turns on a model pass. No source text leaves the machine without an explicit, per-step consent, and
  a domain marked private never uses a cloud route (see §11 and Dreams v2's privacy classes).
- **Undo is one click** and leaves the sources exactly as they were (§13).
- **Nothing is promised that the tools cannot give.** In particular, an imported session cannot be resumed by
  AgentMux as if it were one of its own provider sessions (§7.4), and some editor stores are only partly
  recoverable (§6.3). The wizard says which, per tool, before the person starts.
- **No window modals.** Every step is a panel inside the Move in pane, with its own confirm/undo controls in
  place (house rule).

## 3. Naming and the beta exception

The working name is "Move in" and it is not cleared. It stays an internal and working name; a short clearance
check runs before any public use, and the UI names the feature after the verb the person performs ("Bring your
history in" is already clear without a brand).

**Beta exception — decided yes, read-only only.** The inventory (steps 1 and 2, §5 and §6) ships with the beta
because it is local, read-only, costs nothing to run, and it is the moment a new user sees their own work
reflected back. It ships as an explicit **dry run**: discovery and inventory only, no model calls, no import, no
writes outside a report file the person can delete. The full move (steps 3–7) stays frozen until after the beta,
so the risky parts (a store migration, agent creation, model spend) are not in the beta's blast radius.

## 4. Flow, and where this refines the outline

```
consent + dry run → discovery → inventory → ingest → domains → team proposal → dreaming → ready → undo
   0 model call        0 model      0 model     0 model   cheap/local   optional       model, capped
```

Refinements to the originally outlined flow, each justified in the section named:

1. **Scan known stores first, not the home folder** (§6). Walking `$HOME` to find files is slow, reads things
   the person did not offer, and finds nothing a known-path scan would miss. The home folder is only a *location
   hint*; the wizard lists the stores it knows and offers "look in these folders too" for repos and projects.
2. **"Resumed or forked" is not possible across tools** (§7.4). An imported session is readable, searchable and
   dreamable, and can seed a *new* AgentMux session with a handoff; AgentMux cannot rebuild another CLI's session
   file (its own history spec says so). The wizard offers "continue this work" (a new session with a summary)
   instead of "resume".
3. **Chat exports have no working folder**, so domain clustering needs a topic path as well as a path/repo path
   (§9).
4. **Dreaming is staged and capped**, not one big pass: a heavy history must spread over nights under the existing
   Dreams caps, and the person sees that before it starts (§10).
5. **Editor stores are best-effort.** Three tools keep chat in formats that change between releases (a protobuf
   per chat, a SQLite key-value table, an FTS index). The wizard reports per tool "full / partial / not readable
   on this version", never a percentage it cannot support (§6.3).
6. **Secrets are a first-class output, not a footnote** (§7.5): every transcript is scanned; values are withheld
   from the store and from memory; the person gets an "add to Vault" list they can act on or ignore.
7. **The team is proposed, never created** (§8): each agent is approved individually, and nothing starts on its
   own.

## 5. Consent and the dry run

**Panel 0 — what this does.** One panel: what is read (the listed stores plus folders the person picks), that
sources are never changed, what is created, what a model pass would cost, and the two consents that matter: (a)
"read these folders" and (b) "use a model for domains/memory". Both default off for model use.

- A folder picker with the known stores pre-checked and their paths shown (a person can see exactly what will be
  read); optional extra folders (repositories, a documents folder) for the repo/working-folder part.
- **Exclusions**: globs/folders never read (default: nothing outside the known stores; extra folders are
  opt-in per folder).
- **Dry run** runs discovery and inventory only, writes a report under the AgentMux data directory, and changes
  nothing else. It can be re-run freely.
- **Consent record**: what was read, when, and the choices (model on/off, private domains) are kept with the
  move-in record, so a later "keep importing" run (§12.4) inherits them and so undo can name what was created.

## 6. Discovery

### 6.1 The stores (paths verified against installed apps on 2026-12 builds)

Where a path is marked **verified**, the layout was read on a real installation for this spec; the others are
from the tool's documentation or repository, and the build must re-check each on Windows, macOS and Linux before
promising it. `%USERPROFILE%` is `$HOME` on macOS/Linux.

| Tool | Store | Format | Status |
|---|---|---|---|
| **Claude Code** | `~/.claude/projects/<escaped-cwd>/<session-id>.jsonl`; a `<session-id>/` folder beside it for spilled tool output; `~/.claude/history.jsonl` (prompt history) | JSONL: `user`, `assistant`, `summary`, `system` records with `uuid`, `parentUuid`, `sessionId`, `cwd`, `timestamp`; assistant records carry content blocks including tool calls and results | **verified** (projects directory can be a symlink into a shared identity store: resolve it) |
| **Codex CLI** | `~/.codex/sessions/YYYY/MM/DD/rollout-<time>-<uuid>.jsonl` or `.jsonl.zst`; `~/.codex/history.jsonl`; `~/.codex/archived_sessions/` | JSONL, zstd-compressed in newer builds: `session_meta`, `turn_context`, `response_item`, `event_msg` records | **verified** |
| **Gemini CLI** | `~/.gemini/tmp/<project>/chats/session-<ISO8601>-<short>.json` (legacy envelope) or `.jsonl` (newer); `~/.gemini/history/<project>/.project_root` names the project root | Legacy: one object `{sessionId, projectHash, startTime, messages:[...]}`; newer: a header line then one message per line | **verified** (both shapes exist across versions) |
| **GitHub Copilot CLI** | `~/.copilot/session-state/<session>/` (one directory per session; `events.jsonl` is the complete record, with checkpoints and scratch areas beside it), with a subset in a local SQLite session store | JSONL (`session.start`, `user.message`, `assistant.message` with `toolRequests`, `tool.execution_complete`, all versioned by `session.start.data.version`) | **verified** (real Copilot CLI 1.0.122 session, format version 1; `session-store.db` is only a search index) |
| **OpenCode** | `~/.local/share/opencode/opencode.db` (SQLite: `project`, `session`, `message`, `part`; message/part payloads are JSON in `data`); `repos/` | SQLite with JSON columns | **verified** |
| **Cursor** | `%APPDATA%\Cursor\User\globalStorage\state.vscdb` (SQLite: `cursorDiskKV` keys `composerData:<id>`, `composerHeaders`; `ItemTable` for UI state); `globalStorage\conversation-search.db` (SQLite FTS: `conversations`, `conversation_fts`); `workspaceStorage\<hash>\state.vscdb` | SQLite key-value + FTS; composer JSON | **verified** (19 composers and an 18-conversation FTS index on the machine read) |
| **Windsurf** | `~/.codeium/windsurf/cascade/<cascade-id>.pb` (one protobuf per Cascade conversation); `~/.config/Codeium/Windsurf/`, `%APPDATA%\Codeium\Windsurf\`; the editor's `state.vscdb` holds no Cascade transcripts on current builds | Protobuf | reported by a community importer; pin in the build |
| **Aider** | In each repository: `.aider.chat.history.md`, `.aider.input.history` | Markdown transcript + a line-per-prompt history | **verified format** (present in repositories that used Aider) |
| **Antigravity** | `~/.gemini/antigravity/{brain,conversations,knowledge}`; the CLI's `~/.gemini/antigravity-cli/brain/<conv-id>/.system_generated/logs/transcript_full.jsonl`; app state in `%APPDATA%\Antigravity` | Protobuf state plus a JSONL transcript the app itself writes | **verified** paths on an installed app; transcript JSONL per the app's own log |
| **ChatGPT export** | A zip the person downloads from the account: `conversations.json` (+ `chat.html`) | JSON: one object per conversation with a `mapping` tree of messages | documented by OpenAI's export help; format read by the build from a sample |
| **Claude.ai export** | A zip from account settings: `conversations.json` | JSON array of conversations with `chat_messages` (sender, text/content, created_at) | documented by Anthropic's export help; sample needed |

Store discovery is an allow-list of these paths, per OS. Any extra folder the person opts into is scanned only for
the repo-level stores (Aider files, `.git`, project markers), never for arbitrary files.

### 6.1b The same stores per OS

| Tool | Windows | macOS | Linux |
|---|---|---|---|
| Claude Code | `%USERPROFILE%\.claude\projects\…` | `~/.claude/projects/…` | `~/.claude/projects/…` |
| Codex CLI | `%USERPROFILE%\.codex\sessions\…` | `~/.codex/sessions/…` | `~/.codex/sessions/…` |
| Gemini CLI | `%USERPROFILE%\.gemini\tmp\<project>\chats\` | `~/.gemini/tmp/<project>/chats/` | `~/.gemini/tmp/<project>/chats/` |
| Copilot CLI | `%USERPROFILE%\.copilot\session-state\` | `~/.copilot/session-state/` | `~/.copilot/session-state/` |
| OpenCode | `%USERPROFILE%\.local\share\opencode\opencode.db` | `~/.local/share/opencode/opencode.db` | `~/.local/share/opencode/opencode.db` |
| Cursor | `%APPDATA%\Cursor\User\…` | `~/Library/Application Support/Cursor/User/…` | `~/.config/Cursor/User/…` |
| Windsurf | `%USERPROFILE%\.codeium\windsurf\cascade\` (also `%APPDATA%\Codeium\Windsurf\`) | `~/.codeium/windsurf/cascade/` (also `~/Library/Application Support/Codeium/Windsurf/`) | `~/.codeium/windsurf/cascade/` (also `~/.config/Codeium/Windsurf/`) |
| Aider | in the repository (same) | in the repository (same) | in the repository (same) |
| Antigravity | `%USERPROFILE%\.gemini\antigravity\` and `\antigravity-cli\`; app state `%APPDATA%\Antigravity` | `~/.gemini/antigravity/`; `~/Library/Application Support/Antigravity` | `~/.gemini/antigravity/`; `~/.config/Antigravity` |
| ChatGPT / Claude export | any folder the person picks (usually Downloads) | the same | the same |

Where a store also exists under an XDG/Electron alternative, both are checked and the inventory says which one
answered; the wizard shows the resolved path, not the pattern.

### 6.2 Repositories and working folders

For every session that names a `cwd`, a repository root or a folder, the inventory keeps that path (used for
domains and for the agent's workspace) and resolves the repo (remote URL when available, otherwise the folder).
Paths that no longer exist are marked; the wizard never creates a folder outside the person's chosen workspace
root.

### 6.3 What each store can give (the honest limits)

- **Full:** Claude Code, Codex, Gemini CLI, OpenCode, Aider (text and code), ChatGPT/Claude exports.
- **Full but pinned to a version:** Cursor (the composer JSON and the FTS index change between releases; the
  parser records the app version and refuses an unknown shape with a report instead of guessing) and GitHub
  Copilot CLI (`events.jsonl`, format version 1: a session directory without `events.jsonl` or with another
  version is refused with its reason; `workspace.yaml` and the SQLite session store are not read).
- **Partial, best-effort:** Windsurf (protobuf, no public schema) and Antigravity (protobuf state; the app's
  own transcript JSONL is the reliable source when present).
- **Not chat history:** editor settings, extensions, snippets and keybindings (the tools' own import wizards do
  those); `~/.copilot/logs`, `~/.gemini/log`, OpenCode's `log/`, and Codex's `log/` and `memories/` are never
  read.

The inventory's per-tool line says which of the four levels applies and why; the plan never counts a partial store
as if it were full.

### 6.4 Inventory

Output, per tool: sessions found, date range, bytes, sessions that parsed, sessions skipped with the reason, the
set of projects/folders, and duplicates (by a canonical content hash, §7.2). Plus a machine-readable plan
(NDJSON) the other steps read, so a re-run compares against it instead of starting over.

```
┌ Move in · Inventory ──────────────────────────────────────────────┐
│ Claude Code    612 sessions  2025-11-02 – 2026-12-10   4.4 GB    │
│   projects: ~/work/site, ~/work/finance, ~/work/agentmux …        │
│ Codex CLI       14 sessions  2026-03-08 – 2026-11-30   4.5 MB    │
│ Gemini CLI      38 sessions  2026-06-02 – 2026-12-10  31.2 MB    │
│ Cursor          19 chats     2026-04-12 – 2026-12-02   1.5 MB    │
│ Copilot CLI      0 sessions  (not found)                         │
│ Windsurf         0 sessions  (not installed)                     │
│ Aider            3 repos     2026-05-20 – 2026-09-01  180 KB     │
│ Exports          none yet    [Add a ChatGPT/Claude export…]      │
│                                                                  │
│ 683 sessions · 4.43 GB · 17 duplicates · 2 unreadable (reason)   │
│ [ Read everything (import) ]   [ Choose what to import… ]        │
└──────────────────────────────────────────────────────────────────┘
```

## 7. Ingest into the compact store

### 7.1 Where imported history goes

The history store (`shared/agents/transcripts/filestore.db`) keeps each agent's conversation as lossless compact
lines (every non-fragment line, tool calls and results included, bytes preserved after secret-withholding). Move
in does not invent a second store and does not write to a *running* agent's zone:

- **The import path reuses the store's own convention, in Move in's own zone.** Today the provider-end proof
  writes records a provider file had and the store lacked as `import/<session-id>/<rel>` (the store's
  `import_name(sid, rel)` rule) inside an agent's own zone; there is no per-person provider zone. Move in keeps
  that naming — `import/<session-id>/<hash8>/<rel>`, the hash segment only when a session has more than one
  version — but puts it in a **Move in zone per tool**: a zone name that is not `agent:*`, so agent sweeps,
  hibernation and "the agent's own past turn" never list it. `framer.rs` already treats any `import/*` name as a
  final record and `kinds.rs` reads `import/*.jsonl` as imported output, so the readers work without conversion.
- **When a domain is attached to an agent**, the agent's history layer (Dreams v2 §5.4) links to the imported
  sessions; the agent's own `agent:<id>:current` zone holds only its real AgentMux sessions. That keeps "what I
  said to this agent" separate from "what came in from elsewhere", which matters for trust and for undo.
- **A canonical record is new work, not an existing companion.** A provider-end import today keeps only the raw
  file plus `output.provider` (the fields a matched record carries beyond the store's line); there is no canonical
  record beside the raw one. Move in adds a derived canonical index in the same zone (role, text, tool
  name/input/output, timestamps, source session id) so a source-format change does not make an imported session
  unreadable; the raw file stays the source of truth.

### 7.2 Lossless, hashed, idempotent (and honest about the append-only zone)

- The raw records are kept as the source wrote them (JSON/JSONL/SQLite-derived JSON; for a best-effort store whose
  bytes are not text, see §7.5 — v1 does not store an unreadable binary), with a `source` stamp (tool, version,
  path, session id) and a parse report.
- **Dedupe against the store first:** before importing a session, check whether the store already holds its id
  (the store's `index_store(zones, sid)` does exactly this). A person who also ran AgentMux has that session as an
  agent's own zone; link it, never re-import it, and never read AgentMux's own identities folder.
- **Content hash per session:** SHA-256 over the canonical records, sorted by message index; the same session
  found twice (same tool on two paths, a copy in a backup, a Codex rollout and its archive) is stored once and
  the duplicate is named in the inventory. A tool's own compaction/rewrite is a new hash and a new version under
  `import/<sid>/<hash8>/<rel>` — a second version at the same path would append into the first, so the hash
  segment is what keeps versions apart.
- **Growing sessions are tail-imported, not re-versioned.** Claude Code and Codex append while a session is open,
  so a re-run always sees a different hash. The store's provider matcher compares records in order: when the old
  version's records are a prefix of the new file's, import only the tail into the same version; only a changed
  prefix (a rewrite or compaction) is a new version.
- **Idempotency is not free — the zone is append-only.** `append` creates the file when missing and appends
  otherwise, so a crash mid-file and an immediate re-run would duplicate lines. Write each file to `<rel>.part`
  in chunks, read it back and verify size + SHA-256 (the store's `zone_digest` already reads back this way), then
  finalise; on resume delete the `.part` and redo. The import table keys `(tool, session_id, content_hash)`.
- **Checkpointed:** one row per file with state (`pending`, `imported`, `skipped`, `failed`), so a crash resumes
  without rescanning the disk and the failures list is the same list shown to the person.
- **Attachments:** files the sessions reference (images, PDFs, code snippets spilled to a session folder) are
  imported into the attachments area with the session, never into a repo or a home folder, and **marked sent on
  import** — the attachment sweep removes a file never marked sent after seven days, so an unmarked import would
  silently disappear a week later. Missing ones are listed, not fetched.

### 7.3 What is never imported

- `log/`, `logs/`, crash dumps, telemetry caches, `node_modules`, package caches and secrets stores (keychain,
  credential files) — the discovery allow-list never opens them.
- A session the person marks private at inventory time is still imported locally (it is their data) but is
  excluded from all model passes and from Global Memory (§11).

### 7.4 Resume, fork, continue — what is true

An imported session is not an AgentMux provider session. AgentMux cannot rebuild another CLI's session file, and
its own history spec explains why a provider session is not reconstructible from the store; that does not change
here. So:

- **Read and search:** the imported conversation is readable in the AgentMux history view and searchable.
- **Dream over it:** the history dream can read it (trusted text only) and write the agent's layer.
- **Continue it:** "Continue this work" starts a *new* AgentMux session for the chosen agent with a handoff
  summary of the imported session — the **continuation packet** the history spec defines (a text summary built
  from the store), which is what AgentMux already uses when a provider session has ended. This is what the team
  proposal offers instead of "resume" or "fork".
- **Resume stays the original tool's own:** the old CLI's `--resume` on its own file still works, because Move in
  never touches that file. AgentMux only reads it; it never pretends the provider session continues.
- **Never** is an imported session presented as the agent's own past turn; imported lines are marked as imported
  in every reader and in exports.

### 7.5 Secrets

The store's `withhold` is narrower than "recognises secrets": it replaces values srv already holds (Vault and known
secrets) with a mark, and a non-UTF-8 file that holds such a value is refused outright. It does not detect
token-shaped text in a transcript. Move in therefore adds a **pre-ingest shape scan** that runs **before the first
append**, tuned for agent transcripts (tokens, keys, passwords in commands, `.env` contents pasted into a prompt,
card-shaped runs): a found value is withheld from the stored line and from every model pass, and its location is
added to the **"add to Vault" list** — an ordinary Vault request panel where the person can store it as the right
kind (api-key/login/note) or dismiss it. The list never shows the value itself to an agent. A person's private
domain does not change this; the scan applies to every source.

For a best-effort **binary** store (Windsurf's protobuf Cascade files, Antigravity's state), v1 **refuses the
import** unless the app also wrote a text transcript (Antigravity's `transcript*.jsonl`); the inventory lists it
as "partial: binary, not imported". It never stores bytes the scan cannot read.

## 8. Domains

### 8.1 Method

1. **Primary signal: where the work happened** — the working folder/repo of each session, normalised (repo remote
   if present, else the folder). This is free and right most of the time.
2. **Chat exports and path-less sessions** have no folder, so they get a **topic label** from a cheap or local
   model over a *session sketch* (first ~1.5k and last ~1.5k characters of trusted text, the tool, and any repo
   name), not the whole transcript. Local model first when configured; otherwise the cheapest route the person
   allows, with the cost shown.
3. **Cluster**: folders/repos become candidate domains; labels join sessions to them; near-duplicates merge. The
   result is capped at **3–7 domains** plus a **general** domain for leftovers, as the outline asked. The cap is
   a UI rule, not a hard limit (a person can split further).
4. **Every domain has an evidence list**: which sessions, which folders/repos, first/last date, count, and a
   confidence ("clear": one repo; "mixed": two repos or many labels; "weak": labels only). The person can merge,
   split, rename, mark private, or skip any domain before anything is created.

### 8.2 UI (panel, not a modal)

```
┌ Move in · Your work, grouped ─────────────────────────────────────┐
│ [✓] Website        ~/work/site            212 sessions  clear    │
│ [✓] Finance        ~/work/books, ~/fin     63 sessions  clear    │
│ [✓] AgentMux       ~/work/agentmux        290 sessions  clear    │
│ [ ] Mixed notes    (labels only)           41 sessions  weak     │
│ [ ] General        everything else         77 sessions           │
│                                                                  │
│  Merge…  Split…  Rename…  Mark private  Skip                       │
│ [ Back ]                                   [ Propose a team → ]   │
└──────────────────────────────────────────────────────────────────┘
```

A domain map (a small graph or treemap, one node per domain sized by sessions) is a *view* on the same data, not
a second decision surface; the list is authoritative for accessibility and zoom.

## 9. The team proposal

### 9.1 One agent per domain

For each accepted domain the person gets a proposed agent, approved individually (checkbox + "create"), with:

- **Name:** a person's nickname that hints at the domain, never a product or area name (the naming rule already
  used for agents: "Webby" for a website, "Finny" for finance). The wizard proposes two or three names per domain
  and lets the person type one; no name is forced, and a duplicate agent name is refused.
- **Seat:** a role proposal (leader/worker/specialist with an area) where the person has a team; a single-person
  install just gets the agent.
- **Workspace:** the domain's repo/folder (the one every session used, or the person's choice when several);
  the agent's working directory is set, not created, unless the person asks for a new folder under the workspace
  root.
- **Model:** suggested from the tool the person used most in the domain (Claude-heavy domain → the Claude route,
  Codex-heavy → the Codex route), with the current route's availability and price shown. A private domain never
  gets a cloud route suggestion without the person choosing it.
- **Spend cap and idle timeout:** the per-agent defaults, shown, editable.
- **Instructions:** a short definition drawn from *repeated corrections* in the domain's sessions — the same
  instruction appearing in two or more sessions ("always use pnpm", "don't touch the generated folder",
  "tests before commit"). Each line cites its sessions; a one-off instruction is not promoted.
- **History:** the domain's imported sessions are linked to the agent (layer links), and "continue" points at
  the most recent ones (§7.4).
- **Skills:** proposals from repeated workflows (§10.4), optional and unchecked by default.
- **What it will read:** the linked sessions and the domain's memory; nothing from another domain.

### 9.2 UI

```
┌ Move in · Your team ──────────────────────────────────────────────┐
│ [✓] Webby   website    ~/work/site    claude   $5/day   ⋯        │
│      instructions from 6 recurring corrections · 212 sessions     │
├───────────────────────────────────────────────────────────────────┤
│ [✓] Finny   finance    ~/work/books   codex    $5/day   ⋯        │
│      3 corrections · 63 sessions                                  │
├───────────────────────────────────────────────────────────────────┤
│ [ ] Scout   mixed notes  (no folder)  local    $2/day   ⋯        │
│                                                                   │
│ [ New agent… ] [ Approve 2 and create ]   [ Back ] [ Dream now → ]│
└───────────────────────────────────────────────────────────────────┘
```

Creation is one at a time behind the host's own agent-creation path; a failure of one agent does not leave the
others half-made (each is its own record; the wizard reports which succeeded).

## 10. Dreaming and memory

### 10.1 Order

For each created agent, in order, with the person watching: **condense** (model-free, the store's lossless compact
form, already the session-end job) → **memory dream** (the agent's Personal Memory, from its domain's history) →
**history dream** (the topic/decision/outcome layer over the imported sessions, with links back to session lines)
→ **skill proposals**. This is the Dreams v2 pipeline; Move in only chooses the input scope and shows the result.

### 10.2 What is guaranteed

- **Every memory line cites its source sessions** (evidence by literal quote, checked by srv; the citation names
  the session and line range).
- **A second model from a different provider checks** the proposal; hard rules refuse a lost index entry, an
  unsupported or risky edit, and a silent shrink. A refused operation is not applied.
- **No tool output reaches the dream prompt** (untrusted text is not read, per Dreams v2); tool outcomes the
  person needs are links.
- **Cross-domain facts** go to Global Memory only when the same fact is evidenced in two domains, and only with
  the person's consent (Global Memory's own rules apply: no secrets, disclosure scan).
- **A private domain's dream never runs on a third-party route** (enforced in code, not a setting).

### 10.3 Cost at run time

Dreams v2's caps apply unchanged: per pass $0.25, per agent per day $0.50, per night for the fleet $5 (all
settings). A typical domain finishes in one night; a heavy history is worked off over nights, newest first, and
the wizard can stop and resume. The person sees an estimate before the first model call (§12).

### 10.4 Skills from repeated work

Skill learning already has a design: `SPEC_SKILLS_FROM_COMPLETED_TASKS_2026_12_10.md` (uncommitted at this
writing; the link is added when both land) makes it a third **pass kind** on the Dreams v2 runner — Loop A
reviews each completed AgentMux task and may create one skill; Loop B, nightly, merges, splits, archives and
rewrites descriptions, and never creates. It is private-route only, runs the same hard rules and checker, records
undoable passes, puts proposals in the Skills view's **Learned** section, and a person's edit pins a skill.

Move in does not add a second learning path:

- Imported history is not an AgentMux task, so Loop A's `task.done` trigger does not fire for it. Two honest
  pieces: (a) **seed the board** from the sessions' unfinished threads (§14.1), so finishing that work in
  AgentMux feeds Loop A normally; and (b) ask for **one extension of the seam**: let Loop A review a *finished
  unit of work* — a session that ended a piece of work — which is the same review with the session as its input.
  Until that extension exists, Move in does **not** promise "skill proposals from history"; the team card says
  skills learn as the person finishes work.
- When it lands, Move in invokes that pass kind per domain over the domain's condensed imported history (the
  shared read handle by agent and time range; at most one skill per review; private route only; no auto-bind), and
  the proposal appears in the Learned section like any other pass.
- Dependency, stated plainly: the skills work's own §5 records that the `Target` adapter and the read handle are
  not built yet (Dreams v2's steps 2b-3 and 4). Move in's skills step is therefore gated on those, exactly as the
  skills build is; it is not a parallel implementation.

## 11. Privacy

- **Default: local.** Discovery, inventory, ingest, dedupe, and the domain clustering's primary signal run in the
  AgentMux host process. No text is sent anywhere.
- **Two optional model steps** (domain labelling and dreaming) are the only places text can leave the machine;
  each is a separate consent, with the route and its data policy shown and the price estimate. The person can
  choose a **local model** for labelling and for memory drafts; a domain can be marked private, which forces local
  or refuses the pass.
- **What a cloud pass sees:** for labelling, only the session sketches and folder names; for dreaming, the
  condensed trusted text of the domain (Dreams v2's rules: no tool output, no secrets, input scrubbed by
  `redact_secrets`). The full inventory and file paths never leave the machine.
- **Secrets** are withheld from the store and from every prompt; the Vault list is local.
- **No telemetry of content.** The only exported facts are counts and timings, and only if the person has
  telemetry on; the move-in record is local.
- **Deletion:** undo removes imported data and memory (versions kept per the ordinary version history, restorable,
  then purgeable). The source tools are untouched by design.

## 12. Cost

### 12.1 Method

Sizes are measured from the person's own inventory, converted to tokens at a **measured bytes-per-token rate**
(Dreams v2 keeps one per route, starting at a safe 3.0 and corrected from reported usage), then multiplied by the
route's price. The estimate is shown **per step**, before the step, with a range and the "local = $0" option, and
the running total is capped by the Dreams budgets. Nothing is charged twice for a resumed step.

### 12.2 What was measured for this spec (no machine named)

On a long-lived development machine used for this research: **606 Claude Code sessions (4.4 GB)**, 14 Codex
rollouts (4.5 MB), 6 Gemini chats (3.2 MB), 19 Cursor composers (1.5 MB) and an 18-conversation Cursor search
index. That is a **heavy** corpus; most of the bytes are tool output, which dreaming does not read.

Trusted text (person + agent messages) is roughly **5–15%** of a transcript's bytes. So:

| Corpus | Sessions | Raw history size | Trusted text (est.) | Tokens (est., 3.3 B/token) |
|---|---|---|---|---|
| Typical | ~250 | ~300 MB | 15–45 MB | 4–14 M |
| Heavy | ~1,500 | ~5 GB | 250–750 MB | 75–225 M |

Raw size is what the tools store, **not** what the AgentMux store will take: the store's own compression is not
measured here, so this is not a store-size multiplier until the build measures the heavy corpus after ingest.

### 12.3 Per step

| Step | Model | Typical | Heavy |
|---|---|---|---|
| Discovery, inventory, ingest, dedupe | none | $0 | $0 |
| Domain labels (sketches) | cheap or local | $0 (local) – $0.10 | $0.10 – $0.50 |
| Team creation | none (definitions) | $0 | $0 |
| Memory dream, per domain | Haiku + checker | $0.01 – $0.15 per pass | $0.01 – $0.15 per pass |
| History dream, per domain-night | Haiku + checker | $0.05 – $0.30 | $0.30 – $0.80 (split over nights) |
| **Total, one night** | | **~$0.50 – $2** | **~$2 – $5 (capped; more nights to finish)** |

The hard caps are the real ceiling: $0.50 per agent per day and $5 per night for the fleet (Dreams v2), so a
heavy move-in cannot run away; it takes nights. Local models make labelling and (later) memory drafts free of
charge; the checker still needs a second provider family, so a fully local move uses the `review` mode instead
(a person approves the dream, no checker cost).

## 13. Robustness

- **Resumable and idempotent** (§7.2): a crash, a closed app or a pulled drive leaves a checkpointed plan; the next
  run continues and writes nothing twice.
- **Partial failures are listed, never hidden:** per file/session a reason (unreadable, truncated, unknown
  version, locked database, unsupported shape), with a "copy details" for support. The run completes with a
  summary of what was and was not imported.
- **Huge files:** the store's whole-file import path reads a file into memory and refuses past **256 MiB**
  (`MAX_WHOLE_BYTES`), so Move in must not rely on it. It streams line records (the parser needs no whole read) and
  **refuses and lists** a file over its cap (default 2 GB, with a per-session line cap) — it never samples: a
  sampled copy would break the lossless promise and could not be proven. Compressed rollouts stream through zstd.
  The inventory measures how many of the person's sessions exceed 256 MiB, so the cap is chosen from data.
- **The store is shared with live capture.** A 4 GB import in one large transaction stalls every running agent's
  capture and cache cleanup and grows the WAL (a store hold at a 16 MiB in-place append was measured). The import
  is a **low-priority worker, never on the srv hot path**: chunks of at most 4 MiB (the store's provider-end
  `CHUNK`), one session per transaction, a yield between sessions, and a free-disk check first. Acceptance test: a
  real ~4 GB import running while another agent is chatting, with no turn or pane stall.
- **Corrupt files:** a bad line is skipped with its offset; a truncated JSONL keeps every complete record; a ZIP
  entry that fails CRC is listed. A SQLite store is opened read-only, immutable, and copied first when locked
  (the copy is deleted after the read).
- **Protobuf stores** (Windsurf, Antigravity) are read only where the app also wrote a text transcript, with a
  version check; otherwise they are listed as "partial: binary, not imported" (§7.5) — never guessed or stored.
- **Ongoing mode:** "Keep importing from my old tools" is a watcher (per store, cheap polling or a file watcher)
  that imports only new sessions for a person-selected transition period (default 30 days, extendable, off with
  one click). It reads only; it never deletes or relinks the old tool.
- **OS coverage:** every store path in §6.1 is listed for Windows, macOS and Linux; the build's tests run the
  discovery on all three CI platforms with synthetic home directories, and the parsers run on fixtures captured
  from each tool version.
- **Containers:** the file access happens on the host that has the histories. A container agent can *request* the
  steps through the MuxAPI action (§14), but the host performs the reads and writes; a container agent cannot read
  host history, and the wizard says so when it is opened from a container.

## 14. UI

One pane, one wizard, panels in the pane (never window modals):

1. **What this does** (consent, paths, exclusions, model choice, dry run).
2. **Inventory** (per tool, parse counts, duplicates, unreadable list).
3. **Import** (progress per store, failures, "add to Vault" list, pause/stop).
4. **Domains** (list/map, merge/split/rename/private/skip).
5. **Team** (per agent card: name, workspace, model, instructions with citations, history links, skills, cost).
6. **Dreaming** (per agent: estimate, run, progress, refusals, "view memory" and "undo pass").
7. **Ready** (tabs, seeded board, Vault requests, "here's your team" summary, "keep importing" toggle, undo).

The pane is reachable from the first-run flow and from Settings; a person can finish later, and every step is
resumable.

### 14.1 The ready environment (what "ready" means)

Nothing runs by itself; the environment is arranged so the person's first action is useful:

- **A tab per approved agent**, in one window tab per team (or the person's chosen window), with each agent
  stopped until the person starts it.
- **A seeded board:** one "Move in" board whose cards are (a) the unfinished threads found in the domain's
  sessions — a session that ends on an open TODO, a failing test, an unanswered question, or a "next: …" line is
  a card with a link back to the session and a suggested first turn; and (b) the person's Vault/decision items.
  It deliberately does *not* invent work: a card always cites the session or the person's own note.
- **Vault requests** for the secrets found in §7.5, as ordinary requests the person can fill, dismiss or defer.
- **A summary panel** ("here's your team"): the domains, the agents, sessions per agent, the memory passes that
  ran and were refused, cost so far, and three next actions (start Webby, open the board, keep importing).
- **The ongoing-mode toggle** (off by default, §13) and the undo entry, both in the same panel.

## 15. MuxAPI: agents can run each step

The feature is a surface first (the person uses panels); agents run the same steps through a tool with actions
that mirror them, each asking the person where the panel would:

| Action | What it does | Person's part |
|---|---|---|
| `inventory` | discovery + inventory as data (the same plan the panel reads) | consent once, if not already given |
| `plan` | computes the domain map and the proposed team as data (no model unless asked) | approve/adjust |
| `run` | imports (and optionally dreams) a named plan | approve each step's cost |
| `status` | progress, failures, what exists | — |
| `undo` | removes what the move-in created (scoped: all or one step) | confirm |

Constraints: the action is served by the host (file access), so a container agent can call it only for the
*person's own* host and only through the host's route; a completed move-in is a plan id, so `status`/`undo` are
addressable and the person's approvals are recorded against it.

## 16. Undo

One click removes exactly what Move in created, named in a manifest:

- the imported sessions and their attachments (`import:*` zones, per plan id) — the source tools are not touched;
- the agents it created (stopped first; their own conversations are kept as ordinary agents only if the person
  chooses "keep agents" — default removes the created ones *and* their folded history);
- the seeded board/tasks and the tabs it opened;
- the memory versions the dream passes wrote (each pass already has its own undo; Move in's undo calls it for
  every pass in the plan, keeping the versions restorable rather than deleting them);
- the Vault requests it opened (the requests, never the entries the person saved);
- the move-in record, unless the person keeps it as a report.

Originals are untouched by construction (read-only), so "undo" never needs to restore a source.

## 17. Prior art and what is different

- **Editors import each other's setups** on first run: VS Code/Cursor/Windsurf/Antigravity offer to import
  settings, keybindings and extensions from a sibling editor; community tools
  ([example](https://www.npmjs.com/package/@stimmieuwu/vibe-sync)) copy the same files across forks. This is
  *settings*, not conversations, and it is a static copy.
- **Chat tools export data** ([OpenAI](https://help.openai.com/en/articles/7260999-how-do-i-export-my-chatgpt-history-and-data),
  [Anthropic](https://support.anthropic.com/en/articles/9450526-how-can-i-export-my-claude-data)) and their
  **memory features** (ChatGPT's saved memories, Claude's memory) carry preferences forward *inside one product*;
  neither imports another product's history, and neither produces an agent that can resume the work.
- **Workspace products import content**: Notion's importers (Evernote, Confluence, Trello, HTML/Markdown), Slack's
  workspace import from other chat tools, and note apps' "bring your notes" wizards. They import *content* into
  a blank structure; the person still organises it.
- **What Move in does differently:** it imports conversations *as history an agent can use*, groups them into the
  person's actual work, and turns the groups into agents with memory, instructions from their own corrections,
  and a ready workspace. The competitor import gives you your data back; this gives you a team.

## 18. Metrics (user acquisition)

- **Completion:** share of starts that reach "ready" (and the drop-off step, per panel).
- **Time to first useful turn** with a migrated agent: from import start, and from first agent launch, to the
  first turn the person keeps (not undone) — the number the feature exists to move.
- **Agents kept at 30 days:** of the proposed team, how many are still used (a proxy for "the proposal was
  right", not just "it installed").
- **History used:** imported sessions that are read, searched or dreamed; memory/skill proposals accepted vs
  refused.
- **Retention:** D7/D30 of move-in completers vs other new installs.
- **Cost per completed move-in** and the share that chose local models.
- **Support load:** failure reasons per tool (so the next parser fix is chosen by frequency).

## 19. Build split and test plan

Under the freeze, after the beta. Each PR ships alone and is safe on its own.

| PR | Content | Tests |
|---|---|---|
| 1 | Discovery + inventory for all stores (parsers as pure functions over fixture files), the plan format, the beta dry-run panel | Unit fixtures per tool/version from captured samples; synthetic homes on Windows/macOS/Linux in CI; corrupt/truncated/locked cases; no writes outside the data dir (asserted) |
| 2 | Ingest into `import:*` zones, canonical records, content hash, dedupe, checkpoint/resume, secret scan + Vault list | Round-trip a fixture session to the store and read it back byte-for-byte; re-run writes nothing; kill/restart mid-file resumes; secret fixtures never reach the store text or a prompt |
| 3 | Domains (folder clustering + sketch labelling + merge/split UI) | Deterministic clustering fixtures; a local-model stub; a private domain never calls a cloud route (asserted) |
| 4 | Team proposal (names, workspaces, model suggestion, instruction extraction, history links) + creation through the host path | Naming rules; duplicate names refused; instruction extraction only at ≥2 occurrences; a failed creation leaves the others intact |
| 5 | Dreaming integration (per domain order, estimate, caps, citations, undo of passes), skills proposals | Fixed session fixtures through the real Dreams pipeline; a refused pass applies nothing; citations resolve; local-only mode uses review |
| 6 | Ready environment (tabs, board seed, Vault requests, summary), ongoing mode, undo | Undo removes exactly the manifest; a second undo is a no-op; sources unchanged (hash before/after) |
| 7 | MuxAPI actions | Each action calls the same code as its panel; a container request is routed to the host; approvals recorded |

**End-to-end dogfood:** one run on a **copy** of a real person's history (their own machine, with consent),
covering at least three tools and two exports; the success criteria are §18's completion and time-to-first-turn,
and that no source file's hash changed. A second run on a large, partly corrupt fixture set proves the failure
list and the resume.

## 20. Decisions (approved)

These twelve were open questions when the spec was handed in. Each is now decided as its recommendation had it,
and the build follows them.

1. **Beta exception: yes, the read-only inventory.** The dry run ships with the beta — discovery and inventory
   only, no import, no model calls (§3).
2. **Model passes: local-first.** A model pass is a per-step choice, shown with its price before it runs; cloud
   is an explicit opt-in, never the default.
3. **Private domains: per-domain, local-only.** "Private" is chosen at the domain map and forces local. A private
   domain with no local route is skipped with a reason, never sent to a cloud route.
4. **Where created agents land:** each domain's own repo or folder where it exists; otherwise one new folder per
   domain, all under a single `moved-in/` root the person can rename.
5. **History the team keeps:** the domain's imported sessions are linked read-only to its agent's layer and stay
   out of the agent's own transcript. "Continue" seeds a new session from a chosen imported session.
6. **Dreaming: same run**, per agent, stoppable, with the estimate shown first; a person can finish it later.
7. **The general/leftovers agent:** always proposed, unchecked, so nothing is silently dropped.
8. **Skills:** proposed at three occurrences, unchecked, as drafts in the catalog; never auto-bound.
9. **Ongoing mode:** 30 days by default, extendable, with a per-store toggle.
10. **Undo:** removes the created agents and their folded history by default, with a keep option; sources are
    never touched.
11. **Exports:** the person downloads the ChatGPT and Claude exports themselves; no account linking to other
    assistants in v1.
12. **Name:** "Move in" stays a working name. A clearance search comes before any public use; until then the UI
    says the verb ("Bring your history in").

## 21. Not in scope

- Resuming another tool's session inside its own CLI (impossible from here; we continue in a new session).
- Editor settings, extensions and keybindings (their wizards do that; out of scope).
- Reading team/enterprise-managed histories that the person cannot export.
- Automatic cloud upload of any source; account linking to other assistants.
- A general-purpose file importer: only the listed agent-history stores and the person's chosen repos/folders.
- Deletion or editing of the source tools' data.
