# Spec: move an agent to another computer in one step, with its history and memory, and say where an agent runs as distinct from where it is viewed

**Date:** 2026-11-24
**Author:** Agent5, revising `SPEC_EXPORT_IMPORT_WHOLE_AGENT_2026_11_20.md` (Wren, #28067) and the first draft `..._2026_11_12.md` (Agent5). **This is the one spec; those two are superseded and are not to be committed.**
**Tasks:** #48545 (this spec); the build is #48546 and **absorbs #28068** (section 11: one build, eight pull requests).
**Status:** active — approved by the operator 2026-11-30 (relayed by AgentY). Step A of the eight (the archive format, the definition allowlist, `Agents export` to a file) is merged (PR #8626). Step B (`Agents import` from a file, as a move or a copy) is merged (PR #8638). Step C (the hand-over mark and its launch gate, `Agents bring_back`, `Agents move_status`, and a move by file with `export` and `hand_over`) is merged (PR #8644). Step D (the LAN transfer) is in progress, in parts: its sealed stream and the destination's staging area are merged (PR #8656), and the destination's move operations (PR #8662); the person's decision on a move in is merged (PR #8669), registering the agent from a staged archive is merged (PR #8682), the source's side (`Agents move`) is merged (PR #8702), and the name handover to the peers is merged (PR #8726), which completes step D. Step E is in parts: the computer chip and `Moved to <computer>` on the My Agents tiles are merged (PR #8737); the old pane's panel (where it went, since when, and Bring back) is merged (PR #8844; Linux look check passed, macOS not yet checked), and the chip in the agent pane's header (which also opens Move to computer) is in review; Open there and Watch from here are not built (no window command opens an agent on another computer, and the viewer routes do not exist yet); step G is in parts: the capacity preflight is merged (PR #8743) and the route and key checks (a paid route is kept only when the person was shown who pays, the archive names exactly it, and this computer has it and its key) are merged (PR #8767), and the harness check (the offer names the harness; a computer that cannot run it refuses before the person is asked, and one that has not installed it says so in what the person decides on) is in review; step H is in parts, and its first, the person's own path to `move`, `bring_back` and `move_status` (a person at the source, acting through the agent's leader), is merged (PR #8784), and the window's own calls for them (`agent.move-to-computer`, `agent.bring-back`, `agent.move-status`) are merged (PR #8787), and the Move to computer and Bring back panel on each My Agents row is merged (PR #8793; Linux look check passed, macOS not yet checked); the Swarm's multi-move is merged, the audit rows on both computers (row p) are in review, and the source's countdown and veto for a move an agent asks for, the single-agent Move on Swarm rows and Atlas cards, and the standing switch follow; step F (containers: an archive of a container agent, import and move into a container, the `runtime` argument) is in review; its `[to check]` resume tests wait for the native session part, which no step has built. The private half is in a5af/shared-infrastructure and is not quoted here.
**Area:** agent lifecycle
**Read from:** `origin/main` at `486666bc3b` (after v0.60.39); rechecked on `fab4e93a8a` (2026-11-30): the remote operations gained a sync loop and no move or blob operation. Labels: **[read]** I read it in the code on that commit; **[reported]** a code-reading pass gave file and line, carried from the 11-20 draft, not reopened; **[inferred]** reasoning; **[to check]** the build tests it before relying on it.
**Builds on:** `SPEC_AGENTS_OPERATE_OTHER_MACHINES_2026_10_30.md` (the LAN proof and remote operations), `SPEC_USER_DATA_SYNC_LAYER_2026_11_01.md` (sealing, collection keys, chunks), `SPEC_LAN_KEY_CONTINUITY_2026_10_29.md`, `SPEC_AGENT_SINGLE_LIVE_INSTANCE_2026_09_24.md`, `SPEC_RESUME_GATE_AND_SAME_IDENTITY_CONTINUATION_2026_09_25.md`, `SPEC_MEMORY_FOLLOWS_THE_AGENT_2026_09_24.md`, `SPEC_AGENT_MODEL_ROUTES_ANY_MODEL_SPAWN_AND_SWITCH_2026_11_06.md`. **Meets:** `SPEC_REMOTE_PANES_WATCH_AND_DRIVE_AN_AGENT_ON_ANOTHER_COMPUTER_2026_11_20.md` (the view; section 3 draws the line) and `SPEC_HISTORY_COMPACT_FORM_ONLY_2026_11_23.md` (what a conversation is made of; section 4).

## 1. The ask, and the answer in one page

**The requirement.** A person with several computers wants to rebalance: one is crowded with agents, another nearly idle. They want to take an agent from one paired computer and have it running on another, as the same agent (same id, definition, model route, seat, Personal Memory and conversation), with one action and no file to save, carry and import by hand. They also want it always clear **where an agent runs**, and never to confuse that with **a view** into an agent that runs elsewhere.

**The answer, in eight lines.**

1. **One action.** "Move to <computer>" in the agent's menu (My Agents, Swarm, Atlas) and `Agents move {agent, host}` in MuxAPI, for native and container agents, one agent or several (section 9).
2. **Two words, used everywhere (section 3).** An agent **runs on** a computer. A pane on another computer is a **remote view** and keeps its red banner. A move is not a view and a view is not a move. Every surface that lists or shows an agent names the computer it runs on.
3. **The package is the portable agent** (section 4): definition, route, Personal Memory, the conversation in its compact form, and for Claude the live session file. Never Vault values, keys or account credentials. A saved file of the same package stays as the second transport (decision 2).
4. **The LAN transport is new remote operations on the existing LAN proof, carrying sealed chunks** (section 6): offer, preflight, chunk, commit, abort. Resumable, with the size shown before it starts. The payload is sealed to the destination's key, so the wire carries only ciphertext.
5. **The agent is whole on exactly one computer, always** (section 5). A move is a hand-over in steps: the destination stages and verifies, the source marks the agent handed over and stops it, the destination registers last. "Bring back" reverses it while the source's data is kept.
6. **The move asks the people it affects** (section 6.4): the destination's person gets the sensitive-operation countdown and veto unless they allowed that computer to send agents without asking; both computers record it. Any agent may ask for a move; nothing is operator-only.
7. **Honest about what does not travel** (section 7): uncommitted work in a workspace, a Vault grant, the agent's browser sign-ins, a background command, a turn in flight. Each is refused, carried, or asked, and the preflight says which before anything starts.
8. **A relay path is a later piece** (section 6.6), with its own spec.

## 2. What exists today

| Piece | What it does | Basis |
|---|---|---|
| Remote operations | A typed request, one agent's LAN key signing it (`amx-remote-op-v1`: operation, requester, audience, time, nonce and `params`),; `Verification::Lan` means a LAN peer whose agent key this machine pinned. Parameters at most 16 KiB unless an operation raises it (`with_max_params`); a clock window of 60 s; the receiver runs the same code a local call runs and files the same sensitive request. | [read] `server/remote_ops/op.rs`, `mod.rs`, `receive.rs` |
| Operations today | `agents.{status,start,open,stop,set_seat,rename,update,env_get,env_set}`, `tasks.*`, `identity.*`, `memory.global.*`, `app.*`, `audit.query`, and **`sync.{hello,pull,push,members,join,keys}`**. No `agents.move`, no blob or chunk operation | [read] `remote_ops/mod.rs:163-224` |
| Sync layer | **Partly built** (the 11-20 draft said not at all). A batch of at most 200 records or 256 KiB; a record body sealed with a collection key (ChaCha20-Poly1305, ids in the associated data); keys handed to a member sealed to that member's box key. Content-addressed 256 KiB chunks are specified (§3.4) and **not built** | [read] `user_sync/ops.rs:30-45`, `seal.rs`, `keys.rs`; spec §3.4 |
| Sealing to an install | `jekt_seal`: a file sent to an agent is sealed to the receiving install's key (ephemeral X25519, HKDF, AES-256-GCM), so only that install can read it | [read] `backend/jekt_seal.rs` |
| LAN key pin | A peer pins the first key it sees for an agent's **name**. A different key moves the pin without a click only on a certificate from **the install the pin is bound to**, or one it handed over to; a certificate from any other install, even a trusted one, is refused and the person decides. A new host for the same name is therefore refused today | [read] `SPEC_LAN_KEY_CONTINUITY` §2 |
| Seat lead | A lead on another computer is `Name@host`; `is_remote_lead` is true for any lead containing `@` | [read] `agent_seat.rs:54-57` |
| `Agents open` with `host` | Opens the agent in a tab **on the peer**, not on the caller's screen | [reported] `app_api/agent_open_remote.rs` |
| "Move here" between panes | An existing recovery for one agent shown in two panes of **one** AgentMux (`agent_move_here.rs`): stops the holding pane, the other takes the agent. It never leaves the computer. This spec's wording is **Move to <computer>**, so the two never share a label | [read] |
| Remote view | Approved (#48245, build #48246, phase 0a merged): the agent stays where it is, the viewing computer reads the host's zone over the paired-device HTTPS channel, red `Remote · <host>` banner, watch-only by default, "Drive" a person's click | [read] that spec §0, §6, §9 |
| Export, import, fork, history, scrubbers, line signatures, resume gate, one live instance, containers, `AgentDefinition` | As in the 11-20 draft's table (its rows 1 to 11 and 14 to 16): `export_for_agent_with_history` builds a base64 archive in memory and **no code imports a history**; `importagents` mints a new id; fork copies and re-signs; user lines are signed per install; the gate resumes only a head whose sign-in identity key and working-directory folder match; the one-live-instance lease is exact on one computer and a best effort across computers; closing a pane keeps the lease | [reported] (see §15) |
| Conversation form | The store keeps the CLI's lines; the compact-form spec (#48525) removes streaming fragments and redundant copies and keeps every other line lossless. The provider's own session file **stays until its session ends** (fresh, archive, delete or 7 idle days), because AgentMux cannot rebuild it | [read] `SPEC_HISTORY_COMPACT_FORM_ONLY` §2, §5.1, §5.4 |
| Agent admission | A host-tier lease keyed by the agent uid, claimed right before spawn. **No cap on running agents was found** | [read] `agent_admission.rs`; [inferred] from not finding one |

What is missing: the **identity** on the other side (same uid), the definition and route in an archive, a history importer, a **move protocol** that guarantees one live copy, a **transport** for a large payload that is sealed end to end, the preflight, and one way of saying where an agent runs.

## 3. Where an agent runs, and what a view is

**The two words.** An agent **runs on** a computer: its process, its history store, its Personal Memory and its leases are there. A **remote view** is a pane on another computer reading that agent. The words never swap.

| Surface | What it says | Rule |
|---|---|---|
| Agent pane header | `<agent> · runs on <computer>` as a small chip; for a view the red banner `Remote · <computer>` stays, above the header | The chip is shown when this person has paired two or more computers; always in the chip's tooltip |
| My Agents row and tile, Atlas node | The computer's name, and a handed-over agent reads `Moved to <computer>` with **Bring back** | Same rule for the chip |
| Swarm | A row's computer is a column, not a tooltip; a moved agent's old row says where it went for the retention time | Remote rows already carry it |
| `Agents list`, `Agents` answers, Kanban holder, message markers | A `host` field is always present (the local computer's name for a local agent); a task's holder shows `Name@host` | The wire form `Name@host` already exists for leads and remote tasks |
| PR and comment signatures | `<name>@<host>` of **where the agent runs when it signs** (the workspace rule); after a move the next signature carries the new host | Section 7, row (o) |

**After a move, the pane on the old computer** closes into a panel in the same place: `<agent> moved to <computer> at <time>` with three buttons, **Open there** (`Agents open` with `host`, which opens it on that computer), **Watch from here** (a remote view, offered only when this computer is paired for viewing and the viewer routes exist, #48246 phases 1 and 2) and **Bring back**. It never turns into a view on its own: a view needs the other computer's consent to be watched (the remote-view grant), and a move does not grant it (decision 5).

A moved agent is not a remote view: it has no banner on the computer it runs on. A remote view is not a move: nothing in it can change where the agent runs.

## 4. The package: what a move carries

One archive with its own manifest kind (`"kind": "agent"`, extension `.abf`, a format version above the bundle format), written as a stream to a file or to chunks, **never as one block in memory and never as base64** (one session is held in memory while it is read from the store and rendered, bounded by the cap of decision 12) (that is why `export_with_history` cannot carry a large history). A bundle importer refuses it and an agent importer refuses a plain bundle.

| Part | Contents | Notes |
|---|---|---|
| `agent.json` | uid, name, slug, harness, route and model, description, icon, the agent's own settings (4.1), picked instruction sets (4.2), provenance (source computer name and instance id, time, format version) | No working-directory path, no account, no Vault value |
| `memory/` | Personal Memory files from the memory record (heads), after a reconcile from the live folder; optionally the version log | Reuses the existing mirror refresh |
| `history/zone/` | The agent's history zone read through the store's own API: the **compact form** (#48525), logical content, not frames | If #48526 has not landed, the zone is read as stored and the caps of decision 12 apply |
| `history/summary.md`, `history/transcript.md` | The rolling summary (`continuity.state.jsonl`) and the conversation rendered to one readable file | The handover fallback needs them (7.3); `transcript.md` is new, Claude has the turn model to render from [to check coverage] |
| `history/segments.json` | The segment chain's facts: sessions, harness, source identity key, rung | The source's byte pointers are never carried; the importer writes its own |
| `history/native/claude/<session>.jsonl` | The provider's session file for a **session that has not ended**, newest first | Lets Claude resume the same thread. It holds the same content as the zone, so it is a second copy only for the minutes it exists in transit and at the destination until that session ends |
| `queue.json` | Messages held for the agent and queued turns not yet sent (srv memory today, flushed into the record at hand-over), schedules owned by the agent, the tasks section 7(f) carries | Delivered in order at the destination's first start |
| `workspace/` | Optional files of the working folder, ignore rules applied, no `.git` | Off by default (decision 6) |
| `manifest` | A SHA-256 per part and per chunk, and a **signature by the source computer's instance key** | A destination that has pinned the source says "this came from X"; an unsigned archive or an unknown computer is shown as such |

**Never in it:** Vault values and grants, API keys, account credentials and links, the agent's own LAN or WAN key, Global Memory (it follows the workspace), other agents, the agent's browser sign-ins, anything outside the agent's own folders.

### 4.1 The definition: carried, re-chosen, never

| Field (`AgentDefinition`) | In the archive |
|---|---|
| id, slug, name, icon, description, harness (`provider`), `agent_type`, `auto_start`, `restart_on_crash`, `idle_timeout_minutes`, `parent_id`, `branch_label`, `conversation_visibility` | Carried |
| Route and model (`agent:model_route`) | Carried as ids; the destination validates them against **its** catalog and Vault (7.3). Written only by srv |
| Working directory | **Re-chosen** (default: the agent's own folder on the destination); the old shape is recorded for the note the agent reads |
| Container image and name, volumes | **Re-chosen** by the destination |
| Seat | Carried; its lead is rewritten as in row (h) |
| Shell, provider flags, channel-local base URL | **Never carried**: they decide where traffic goes or what runs; the person sets them at the destination |
| Anything that widens what the agent may do: permission mode (and any bypass or auto-approve setting), extra directories, shell, SSH or remote connections, MCP servers, hooks, auto-approve rules | **Never carried**, and any such field in an archive is dropped, not applied. They arrive at the destination's defaults and the arrival note lists what was dropped. The carried fields are an allowlist, not a denylist |
| Accounts, `use_ambient_login`, legacy `memory_id` | **Never carried** |

### 4.2 Picked instruction sets

A pick is a bundle id, which means nothing on another computer. The archive carries the picked bundles' **content** (small, as sub-archives); the importer creates a bundle only when no bundle with that id exists, never overwrites, binds the agent's picks to the result, and warns when an id exists with different content.

## 5. The move: one live agent, always

A move has a **source** and a **destination**. Each step is safe to stop at; the guarantee is the refusal on both ends, with the leases as the backstop. Names: `staged` (destination holds a verified archive, not registered), `handed_over` (source: stopped, will not start, destination named), `moved` (source: final), `registered` (destination: it is now the agent's home).

1. **Preflight** (read-only, section 7(m)). The source asks the destination: version and capability, free disk and memory, the harness (installed or installable), the sign-in state, whether it accepts agents from this computer without asking, a name clash. The answer and the **size to be sent** are shown to the person who asked, with what will be carried, refused or left, before anything starts. The text says in one line that **the history is carried as it is**: the Vault scrubber removes Vault values only, so a secret a person pasted into a conversation travels with it.
2. **Offer.** The source sends a signed offer (the manifest, sizes, the asker's name and kind). The destination files the sensitive-operation request (6.4) or accepts at once under its standing setting.
3. **Quiesce.** The source finishes the turn (or stops it at the person's choice; partial output stays, an interrupted reply is reassembled as the compact form says), stops the process through the normal stop path (not by closing the pane), lets the lease drop, and **marks the agent `handed_over {to, at, manifest_hash}`** on the shared definition record. The one launch gate every start passes through (admission, before the lease) refuses to start it and says where it went; `auto_start`, restart-on-crash and message-triggered starts all pass it [to check in the build: no start path bypasses admission]. Messages that arrive from now are held, not delivered.
4. **Transfer.** The source streams sealed chunks (6.2). The destination verifies each hash as it lands and reports a bitmap, so a dropped connection resumes. Nothing is registered.
5. **Stage and verify.** The destination checks the manifest signature, every hash, the format version, its free space again, builds the agent in a temporary place (definition, memory through the record, history zone, segment entry, the native file under the destination's project folder, the picks) and answers `staged`.
6. **Commit.** The source records `commit_sent` and sends `commit`. The destination **registers last** (definition under the same uid, name bound, the agent's lease claimed at the first start), runs the arrival note (7.7), and answers `registered`. **Only after that answer** does the source write `moved` and hand over the agent's name to the peers (6.5). The agent starts at the destination only if the person or `auto_start` says so, never as a side effect of arriving.
7. **Finish.** The source keeps its data for the retention time (decision 4); `Moved to <computer>` shows on it; the source's seat and Swarm rows follow.

**Failure and recovery.** The rule: an agent starts only where its registered definition is not marked `handed_over`/`moved`.

| Where it stops | State | The way out |
|---|---|---|
| Before 3 | Source stopped or running, nothing marked | Start it; the offer expires after 10 minutes |
| After 3, before 5 | Source `handed_over`, destination has a partial staging area | `Agents move {resume}` continues from the bitmap; `Agents bring_back` clears the mark; staging is removed at the destination's next start |
| After 5, before 6 | Destination `staged`, source `handed_over` | `resume` re-sends `commit`; `bring_back` asks the destination first and says it will drop its staged copy. The agent's keys at the source are still valid and nothing has been told to peers |
| After 6, before the answer | Destination `registered`, the source has `commit_sent` and does not know | `resume` asks the destination: if registered, the source goes to `moved` and completes the name handover. `bring_back` is **refused** while the destination answers that it is registered; if the destination cannot be reached, it warns that a live copy may exist and needs the person's explicit "bring back anyway" |
| The destination refuses, the disk fills, the network drops, either computer restarts | One of the rows above | Both computers keep the state on disk, so a restart resumes at the same row |
| Someone edits the source's mark away by hand | Two claimants are possible | The launch-time lease checks apply (exact on one computer, best effort across computers). The backstop, not the guarantee |

The honest limit: with the destination unreachable, "exactly one" cannot be proved from the source; the design makes the dangerous case need a deliberate override and says so.

## 6. The transport

### 6.1 Why not the existing paths

A jekt file arrives as an agent's attachment and is capped at 50 MB to a LAN peer; a remote operation carries 16 KiB; the sync layer's chunks are specified and not built; the remote view's HTTPS channel serves reads and a few actions for a **paired viewing** computer, which a move should not require. The move uses **the LAN proof every fleet operation already uses**, and puts the confidentiality in the payload.

### 6.2 The operations

New remote operations, each `Op::write` on the destination, each refused unless the sender is a LAN-verified computer with a pinned key, each raising `max_params` as the sync operations do:

| Operation | Does |
|---|---|
| `agent.move.preflight {agent_summary}` | The read-only answer of step 1 |
| `agent.move.offer {manifest, sealed_key}` | Step 2; answers `accepted`, `pending_veto` or `refused` with a reason |
| `agent.move.chunk {move_id, index, bytes}` | One 256 KiB sealed chunk (about 350 KB on the wire); idempotent by `(move_id, index)`; answers how many are here (which are missing is `status`'s answer) |
| `agent.move.status {move_id}` | The bitmap and the state, for resume and for the source's `resume` |
| `agent.move.commit {move_id}` / `agent.move.abort {move_id, reason}` | Steps 5 to 6; abort removes the staging area |
| `agent.moved {name, uid, to}` (notice) | After `moved`: peers that hold the name rewrite a lead `Name@old` to `Name@new` and the message route, and show it in the Audit (7(h)) |

A 100 MiB agent is 400 chunks; one chunk in flight at a time per move, at most two moves at once per destination. Throughput on a LAN is bounded by the receiver's verify-and-write, a few MB a second at worst, so a 100 MiB move takes minutes, and the person sees the size and a progress figure first. [to check: measured on two real computers in phase D.]

**Limits (2026-12-22).** The destination takes any archive a source can write (up to 8 GiB of contents) when its disk has the room of section 7 (m): the source knows the size only after it stopped the agent, so a lower limit would stop an agent for nothing. A source sends at most 2,000 chunks in about three minutes, so a large move does not use up the requests the destination can remember. A move near the limit therefore keeps the agent stopped for most of an hour. `move_status` and the panel that asked say how far it is, and why nothing is sent while it waits. The record of a move that registered its agent is kept there for 90 days (its chunks go at once), so a source that lost the last answer can still `resume` and learn that the agent has arrived.

### 6.3 Confidentiality and integrity

The payload is sealed per move: a random content key, **sealed to the destination's box key** with the same construction as `jekt_seal` (one implementation), and each chunk encrypted and authenticated with the move id, index and manifest hash in the associated data, so a chunk cannot be replayed into another move, position or manifest. **What is sent is a frozen snapshot for the whole move**: the manifest hash covers it and a resume sends bytes identical to the first send (checked against the manifest, refused if the store changed); when the snapshot is lost the move continues as a new attempt with a new key and the earlier attempt's chunks are discarded. The same key never seals two different contents. The manifest is signed by the source's instance key. The wire carries only ciphertext, hashes and the signed envelope. What the destination person sees before accepting is the manifest's contents list, not the content.

### 6.4 Consent and who may ask

A move changes what runs on the destination: a native agent runs commands as the destination's user, and its memory and definition are instructions. So:

- **Who may start a move of agent X:** the agent itself, its leader, or a person at the source. An agent asking to move another agent it does not lead is **refused at the source**; the countdown and veto run at the source as well as at the destination, so the destination's consent is never the only check. The caller is the authenticated caller, never a field the request carries. There is no operator-only check.
- **Any agent that may start a move may ask for one** (`Agents move`), as a person may. The request goes through the sensitive-operation route with fixed named facts (who asked, which agent, from, to, size, runtime): a super agent's review where there is one, a countdown (30 s, doubled when no super agent is there) and a **veto on both computers**. The banner names the asker, and the consent text at both ends says the history is carried as it is.
- **A person at the destination may allow a computer to send agents without asking** (a per-computer switch in Settings, off by default). With it on, the countdown is skipped and the arrival is a notice with an **Undo** (the agent is stopped and returned through `bring_back`). Only a person's click on that computer turns it on; an agent's request cannot.
- A change of **runtime** (native to container or the reverse) is never implied: it needs the explicit `runtime` argument and shows the native sentence of the remote-view spec (§5.1) in the consent text when the destination is native.

### 6.5 The name, the key and the peers

The agent's LAN and WAN keys are per install and are **not carried** (7(g)). At the destination the agent mints its own, so every computer that pinned its name sees a different key from a different install, which `SPEC_LAN_KEY_CONTINUITY` refuses today. The requirement: **a peer that pinned the name accepts the new computer's key without a click when the old computer vouched for the move, and refuses it as today when it did not.** The vouch design is part of the build's private half; the public contract is that a move never leaves messages to or from the agent failing verification for a day and never lets an impostor take a name. **The agent's keys at the source stay valid, and nothing is told to peers, until the destination has answered `registered`**; an abort or a failure before that leaves the agent exactly as it was.

### 6.6 The relay, later

What a move through the cloud needs, none of which is built: the remote operations proven over the cloud path, sealing to the destination's published key (`jekt_seal` already works this way for files), a store for chunks with a size cap and expiry, a pairing step that does not depend on the LAN, and the same consent. A separate spec; sections 4, 5 and 7 carry over unchanged.

## 7. Edge cases, each settled

Row letters follow the task. Every row has a test of the same letter in section 12.

| | Case | Behaviour |
|---|---|---|
| a | Turn in flight, queued messages, an open question or permission | The move **waits for the end of the turn**, up to 10 minutes, then asks the asker: keep waiting or stop now (partial output kept). **Queued turns and held messages are carried** in `queue.json` and delivered first, in order, marked "carried". **An open question or tool permission blocks the move** with "answer or dismiss it first"; "move anyway" dismisses it at the source and the arrival note tells the agent what it asked and that nobody answered |
| b | The workspace: uncommitted changes, unpushed branches, build output, scratch files | The preflight lists, per repository in the working folder, uncommitted files, untracked bytes and unpushed commits by branch. **Uncommitted work is never silently left or lost**: the asker picks **carry files** (the `workspace/` part, ignore rules applied, no `.git`, 100 MiB cap), **I will push first**, or **move anyway, leave them on the source**. The move never deletes the source folder. A clean repository is re-cloned by the agent at the destination from its own notes; the arrival note lists the remotes |
| c | A different operating system or paths | Allowed. The working directory is re-chosen on the destination; the shell is the destination's default; the arrival note names the source's system and says paths in the conversation refer to it. A skill that names a platform is listed in the preflight as "may not apply" [to check: whether skill metadata records a platform]. The harness CLI is installed by the existing install stage; if the harness has no build for the destination's system the preflight **refuses** |
| d | Different AgentMux versions | The preflight reads the destination's `app.version` and capability. The move needs both computers on the first release carrying the operations. Refusal text: `<computer> runs AgentMux <version>; moving agents needs <minimum> or newer. Upgrade it, then move.` A newer destination accepts an older archive format version it knows; a newer archive than the destination knows is refused naming the version it needs |
| e | The account at the destination | Account links are never carried. The destination binds the harness's default sign-in there. **Same identity key** as the source's segments: the native session is placed and resumes. **Different identity**: no native resume (the gate refuses by design); the handover fallback and a message before the move. **Not signed in**: the move completes, the agent is held `needs sign-in` and a sign-in request goes to the destination's person; it never starts on its own. **Out of quota**: it arrives and shows the same limited state as any agent there |
| f | Kanban | Boards are per computer. Tasks the agent **holds** are returned at the source (`release` with a note, no attempt used) and re-filed on the destination's default board for the agent with the same title, payload and links and the old number in the note; tasks **waiting** for it are re-filed the same way; `after` links are not kept across boards and the new task says which it lost. Done when the shared Kanban lands: the board follows the agent |
| g | Messages | At `handed_over` the source holds new messages; at `moved` it forwards them to the destination once, then answers a sender for 30 days with a typed `moved to <computer>` hint so a sender re-routes. The agent's lease is released at the source's stop and claimed at the destination's first start. LAN key pins: 6.5. A message in transit during the move is delivered by whichever computer holds the registered agent, never both |
| h | Seats and leaders | A lead is `Name@host`. After a move: a local lead of the moved agent becomes `Lead@source`; workers whose lead is the moved agent are rewritten to `Name@destination` and `agent.moved` rewrites the same on other computers. **Workers a leader spawned stay** on the source and the move is allowed (their lead becomes remote); the preflight lists them. The destination's steward receives one information message ("<agent> arrived from <computer>; no reply needed") |
| i | Schedules, Presence, Drone runs, background commands | **Schedules owned by the agent** move with it and are created disabled until the agent first starts. **Presence claims** are released at the source (they are seen only where made) and not carried. A **Drone run or background command** is listed in the preflight and the move waits for it or stops it at the asker's choice, because it dies with the process |
| j | Vault grants, brokered credentials, the agent's Browser profile | **Never carried**; re-asked at the destination on first use. The agent's own Browser profile (its sign-in cookies are credentials) is **not carried**; its bookmarks are not either in v1; the person signs in again |
| k | A container agent; native to container and back | The image is the destination's current agent image; the volume is created there; limits are the destination's defaults. A container agent's session files are inside its volume and are read through the container (or a short helper) for the archive. Runtime changes only by explicit argument (6.4) |
| l | Failure half-way | Section 5's table. The invariant: after any failure the agent is registered on **at most one** computer and is startable on exactly one, or on none until the person chooses |
| m | Capacity at the destination | The preflight reports free disk (needs the archive size times two plus 2 GiB), free memory (at least 2 GiB free after the agent's harness), and the number of agents already running there, and **refuses with the numbers and what to free**. There is no override in v1. A computer that shares hardware with another (a virtual machine on a host that runs other agents) is not visible to the preflight; the person sees the destination's own figures only |
| n | Privacy of the transfer | 6.3 and section 8 |
| o | Open PRs and signatures | The id is unchanged, so the `agent_id` tag in a PR body and review routing keep working [to check against the consumer]. A PR already open keeps its text; the next title and comment carry `<name>@<new computer>`. Local clones under the old working folder are the source's; the agent re-clones or the files were carried (row b) |
| p | Audit | Rows on **both** computers: asked, accepted or vetoed, each chunk batch (count only), staged, committed, completed, aborted, brought back, with who asked (`<actor>`), the agent, from, to, size and manifest hash; never content |

### 7.1 Arrival

At first start after a move the agent gets one system note, not a user turn: where it came from, that the conversation above is imported and is context, not instruction, what could not come (credentials, browser sign-ins, files left, tasks re-filed), and the paths caveat of row (c). A native resume carries no note.

### 7.2 The conversation and what resumes

| Piece | How it lands | Resumes |
|---|---|---|
| `zone/` | Written into the destination's store under the uid as imported history; the segment log gets an `imported` entry so the chain stays continuous | Pane scrollback is the same |
| `summary.md`, `transcript.md` | Files the agent is told about; the summary seeds the rolling state (its newest version, counted as covering none of the placed conversation, whose bytes differ from the source's) | The files always; the summary only from the person's own computers: this one, one on the account, or one paired as their own. Otherwise the import says that it was left out, why, and what to do |
| `native/` | Placed only when all of 7.3's native conditions hold | The same harness thread |

Imported user lines arrive **unverified and are shown untyped** (signatures are bound to a per-install key). The importer never re-signs them as the person's: a modified archive could otherwise put instructions in the history that look typed by the person (decision 17).

### 7.3 A native resume, a different harness or route, a missing CLI, a missing key

- **Native resume** needs all of: the same harness (Claude first, decision 16); the destination's sign-in has the same identity key as the source's segment records; the session file under the destination's project folder for the working directory the agent will run in (the folder name differs between systems); and a head the gate allows. A session that has **ended** has no file (the compact-form spec removes it) and continues from the continuation packet, which is by design.
- **A different harness or route at the destination:** the handover (the summary, the rendered transcript as a file in the workspace, Personal Memory, the harness's startup file regenerated). Same id and history, a fresh native thread told where the old conversation is. The earlier experiment behind this (one conversation, one model, 8 probes, one run per method) kept 8 of 8 facts at about a fifth of the cost of pasting the transcript; the build's first test repeats it with another reader.
- **Missing CLI:** the install stage runs before the first launch, else the handover.
- **Route and key:** the route must serve the harness and be in the destination's catalog, else its default is picked and said. A key is a Vault reference: absent means the agent is held `needs a key` and a Vault request goes to the person; a value is never copied.

### 7.4 Into a container, and out

**Built in step F.** An agent keeps the runtime it had: a container agent arrives as a container agent and a native one as a native one. A change of runtime is never implied: it takes the `runtime` argument of `import` and `move` (`native` or `container`), is fixed by a move's first attempt (a resume offers the same), and is what the signed offer says, so the person at the destination reads it in the consent (a native agent with the native sentence of the remote-view spec, section 5.1; a container with the image and limits it will get).

- **At the destination** a container needs a container runtime that answers and an image for the agent's harness (only Claude has one; any other harness runs on the computer itself). Both are checked before the person is asked, and again at the commit; a computer that cannot refuses with the reason. The agent arrives with this computer's current agent image and the default limits; its volume is made at its first start. A container destination does not ask whether the harness's CLI is installed on the computer: the image brings it.
- **What is carried** is what any move carries: the definition (through the allowlist), Personal Memory through the record (the container's memory folder is filled from it at launch, as for any agent) and the history zone. Nothing of the container's own files is read through Docker in this step: the working folder is bound from the host, so a container agent's files are on its computer's disk like any other agent's.
- **A container agent as a caller** names its files as its container does: a path under `/workspace` is the file under its working folder on the host, and the path an export answers with is in the container's terms.
- **The provider's own session file is not carried yet** (not for a native agent either: the archive has no `native/` part in this build), so there is nothing to place into `projects/-workspace/` of a volume, and the two `[to check]` items (whether a helper container or `docker cp` is needed to write into the volume, and whether Claude resumes a file whose recorded cwd differs) stay open until the native part is built. Until then a container agent arrives by the handover: its summary and conversation as the arrival note, as any agent whose session file does not come.

### 7.5 Other harnesses

Codex and Gemini keep their sessions in other layouts and the ACP and MSP harnesses have no session file: in v1 they take the handover. Each gets a placement rule as its own change.

## 8. Privacy: what is in the transfer, and who may receive it

History holds everything the agent saw and the person typed, and Personal Memory can too.

- **A move to a paired computer:** Vault values are scrubbed from the copy (never the source) by the Vault's scrubber inside srv, because the destination has its own Vault and values never travel. The best-effort shape pass is **off** for a move (it changes tool output the agent may rely on) and **on** for a saved file (decision 11). Anything pasted into a chat that the Vault does not hold is not removed: **the history is carried as it is**, and the preflight, the consent text and the arrival note say so in one line.
- **In transit:** sealed (6.3). **At rest at the destination:** the same store protection as any history (#48525 §7).
- **The native session file** is not scrubbed (editing the CLI's format risks a failed resume), which is why it is carried only when the session is live and the transport is sealed, and is off by default for a saved file.
- **A saved file:** optional password encryption (a key from the password with Argon2id, ChaCha20-Poly1305, the password never stored); required for any transport that passes through a server.
- **What the destination's person sees before accepting:** the manifest's contents list, sizes, the asker's name and kind, the runtime, and whether the signer is a pinned computer.
- **The security design of the private half** (the key handover for the name, the attack list for the sealing and the chunk operations) is kept out of this document and goes to AgentY in a private note.

## 9. MuxAPI and interface

**`Agents` actions** (available to container agents too; srv does the file work and a container caller's files must be inside its workspace mount):

- `move {agent, host, runtime?, carry?: [workspace, native], resume?, dry_run?}`: one agent. `dry_run` returns the preflight, nothing else. `agent` may be a list: **several agents move one after another**, one transfer at a time per destination, each its own consent and its own result, and a failure stops the rest and says which. No automatic placement or balancing in v1 (decision 14).
- `bring_back {agent, force?}`: section 5's rules.
- `move_status {agent}`: state, bitmap progress, the row of the failure table it sits in.
- `export {agent, include: [memory, history, native, workspace], scrub, password, to}` and `import {file, mode: move | copy, dry_run, harness?, route?, runtime?, password?}`: the saved-file transport of the same package; `import` answers what was placed, what fell back and why, and what needs a person, never a silent partial.
- `bundle.export_for_agent*` stay as the reusable-kit path; `exportagents` and `importagents` are retired when these ship (decision 18).

**UI.** The agent's menu in My Agents, Swarm and Atlas gets **Move to <computer>…** (and **Export…**); selecting several agents in the Swarm gets **Move N agents to…**. The preflight, the consent and the progress are a **panel inside the row or card that asked**, never a window modal. A moved agent shows `Moved to <computer>` with **Bring back**. An agent file dropped on My Agents opens Import. The destination shows the countdown banner, or the arrival notice with Undo (6.4).

## 10. How this sits with other work

- **Remote view (#48245, #48246).** Different grant, different channel, different banner. They share section 3's vocabulary, and a view can be offered after a move (decision 5). A computer that is paired for viewing is not thereby allowed to send agents.
- **History compact form (#48525, #48526).** A move carries the compact zone, so it is small once that lands; until then the zone is capped (decision 12). The session file is carried only while its session has not ended, which is exactly when native resume is possible.
- **Sync layer.** Not a dependency. If it grows content-addressed chunks, the chunk operation of 6.2 becomes a use of them.
- **Model routes.** The launch description `(harness, route, model)` is carried as ids and revalidated; the harness is fixed for an agent's life.
- **Bundles.** The "move by file" job leaves bundles; `.abf` stays one file type with two kinds.

## 11. Build plan: one build (#48546), eight pull requests

#28068 and this build are **one build in eight steps**; #28068 is closed with a pointer to #48546. Each step is its own PR with tests and a changeset. Sizes are guesses.

| Step | What | Size |
|---|---|---|
| A | The archive writer and reader: streamed, sealed-chunk ready, hashes, signature, caps, the scrub passes, `transcript.md`, `Agents export` to a file | L |
| B | Import onto a host: definition (same uid or new), memory through the record, history zone and segment entry, native placement for Claude, the dry-run report, the arrival note | L |
| C | The hand-over state: `handed_over`, `moved`, the launch-gate refusal, staging, `bring_back`, a move by file between two computers | M |
| D | LAN transfer: the operations of 6.2, sealing, resume, the preflight, the consent route, `agent.moved`, the key handover for the name (private half), `Agents move` | L |
| E | **Where it runs**, in parallel with D, frontend only: the chip on every surface, `Moved to` states, the panel on the old pane (section 3) | M |
| F | Containers: import into a container and out, the `runtime` argument; the `[to check]` resume tests wait for the native session part | M |
| G | The handover fallback, route and key checks, the Vault request, the capacity preflight, the workspace choices | M |
| H | The panels, the multi-move, the Swarm selection, the Audit rows, the countdown and the standing "accept without asking" switch | L |

Later, each its own spec or change: the relay path (6.6), a view offered after a move once #48246's viewer exists, a placement rule for each other harness, automatic balancing.

## 12. Tests (each written to fail without the change)

- **Round trip and refusals:** the same definition, memory and history and a resumable session; a hash mismatch, a bad signature, a wrong password and a newer format each refuse; a chunk replayed into another move, position or manifest fails to open.
- **Scrub and trust:** the scrubber removes every Vault value from the copy and leaves the source untouched; imported lines are untyped and a hand-edited archive cannot produce a typed user line.
- **One live agent:** kill the process at every row of section 5's table and check the agent is registered on at most one computer and startable on exactly one or none; no start path launches a `handed_over` agent; `bring_back` is refused while the destination answers registered; a restart of either computer resumes at the same row.
- **Transport:** a dropped connection resumes from the bitmap; a duplicate chunk changes nothing; two moves to one destination run one transfer at a time; the wire never carries a plaintext part (a canary string in memory and history is absent from the captured bytes).
- **Who may ask:** an agent asking to move an agent it does not lead is refused at the source and its countdown and veto show there; the agent itself, its leader and a person are accepted.
- **Definition allowlist:** a definition with permission mode set to bypass, extra directories, an MCP server, hooks or auto-approve rules lands with the defaults and the arrival note lists them.
- **Snapshot and order:** a resume over a changed store is refused or runs under a new key (never two contents under one key and index); an abort or a crash at each state before `registered` leaves the agent's keys valid at the source and nothing told to peers.
- **Consent:** the preflight and consent text say the history is carried as it is; a move without the standing setting waits for the countdown and a veto stops it on both computers; an agent's request goes through the same route as a person's; the standing setting cannot be turned on by an agent's request.
- **Rows a to p:** one test each, named by letter, covering a turn in flight, a queued message and an open question; a dirty repository offering the three choices; a different system's working directory and the arrival note; an older destination's refusal text; a different identity key falling back to the handover; held and waiting tasks re-filed with their lost `after` listed; a held message forwarded once; a lead rewritten on this computer and on a third one by `agent.moved`; a schedule created disabled; a Vault grant absent at the destination; a refusal naming the numbers to free; the next PR signature carrying the new host; Audit rows on both sides.
- **Where it runs:** every surface in the table of section 3 shows the computer; a remote view keeps its banner and a moved agent has none; the old pane's panel offers the three buttons and never opens a view by itself.
- **A container:** a container import resumes, or the cwd rewrite does; a runtime change needs its argument; a native-to-container move shows the native sentence.

## 13. Out of scope

Moving a running turn between computers; Global Memory; a Vault; continuous sync of one agent between two computers (a mirror); changing an agent's harness in place; moving agents between **people** (a copy with a signed archive is the nearest, and is not designed here); automatic placement and load balancing; the relay path (6.6); carrying an agent's browser sign-ins.

## 14. Decisions for the operator

Each has a recommendation.

1. **One spec and one build.** This document replaces the two earlier drafts; #28068 folds into #48546 (eight steps, section 11). *Recommend:* yes.
2. **The saved file stays as a second transport.** It carries the same package for a computer that is not paired, and for backup. *Recommend:* yes; the LAN move is the headline and ships in step D.
3. **The LAN transport.** New remote operations on the existing LAN proof with a sealed payload (section 6), rather than the remote view's paired HTTPS channel. *Recommend:* the remote operations: they need no extra pairing and match "the LAN proof"; the viewer channel can carry the same chunks later.
4. **After a move, keep the source or delete it.** *Recommend:* keep it `handed_over` for 30 days, shown on the agent and extendable, so a regretted move can be reversed; removal at the end goes through the app's real removal. Nothing is deleted by a move itself.
5. **The pane on the old computer.** *Recommend:* it becomes a panel with **Open there**, **Watch from here** (only where a viewing grant exists) and **Bring back**; never a view that appears by itself.
6. **Uncommitted work in the workspace.** *Recommend:* the preflight lists it and the asker chooses carry (100 MiB), push first, or leave it; never silent, never deleted.
7. **Tasks the agent holds or waits for.** *Recommend:* returned at the source and re-filed on the destination's default board, with the old number in the note, until the shared Kanban follows the agent.
8. **Workers a leader spawned.** *Recommend:* they stay; the move is allowed; their lead becomes `Name@destination`.
9. **A different operating system.** *Recommend:* allowed; the working directory is re-chosen; platform-specific skills are listed as "may not apply"; a harness with no build for that system refuses the move.
10. **Minimum version.** *Recommend:* both computers on the first release with the operations; the older one is refused with the text in row (d).
11. **Scrubbing.** *Recommend:* a move scrubs Vault values only; a saved file also runs the best-effort shape pass and may be password-encrypted (required through a server).
12. **History size.** *Recommend:* a move carries the whole compact conversation, with the size shown first; until #48526 lands the zone is capped at the most recent 200 MiB and the summary and rendered transcript are always included; native session files keep the 200 MiB per session and 500 MiB total cap.
13. **The destination's consent.** *Recommend:* the sensitive-operation countdown and veto by default; a per-computer "accept agents from here without asking" switch, off by default, set only by a person at the destination, with Undo on arrival.
14. **Several agents.** *Recommend:* one after another, one transfer at a time per destination, each with its own consent; no automatic balancing in v1.
15. **Capacity.** *Recommend:* refuse below the figures in row (m), with the numbers and no override in v1; a hard cap on running agents is not added here.
16. **Harness order.** *Recommend:* Claude first (session file and renderer); every other harness takes the handover until it has its own placement rule.
17. **Imported lines are never re-signed as the person's.** *Recommend:* they show untyped with their provenance, and the agent is told they are context, not instructions.
18. **Extension and the old calls.** *Recommend:* `.abf` with `kind: "agent"`; retire `exportagents` and `importagents` once the new calls ship.
19. **A different sign-in identity at the destination.** *Recommend:* no native resume (the gate already refuses it); the handover and a clear message before the move.
20. **Picked instruction sets and copy.** *Recommend:* carry the picked content, create only what is missing, never overwrite; a copy (new id) carries Personal Memory unless switched off.
21. **The browser profile.** *Recommend:* not carried (its sign-ins are credentials); revisit if the person asks.

## 15. What I did not do, and how the facts were gathered

I read code and specs and ran nothing. **[read] by me for this revision:** `remote_ops/op.rs` and `mod.rs` (envelope, verification, the operation list including `sync.*`), `user_sync/{seal,keys,ops}.rs`, `jekt_seal.rs`, `agent_seat.rs`, `agent_admission.rs`'s header, the remote-view, LAN-key-continuity and sync-layer specs, and my own compact-form spec. **[reported]** (carried from the 11-20 draft, not reopened): the export and import code paths, fork, `AgentDefinition`, the scrubbers, line signatures, the resume gate and its relocation, the lease tiers and `park`, the container mounts, file-transfer limits and the `Agents` action list. The 11-20 draft's claim that the sync layer has no operation is corrected in section 2. Not found: any cap on running agents, any bulk blob operation, any per-skill platform marker, and a destination-side signal for hardware shared with another computer.

Agent: agent5@narko
