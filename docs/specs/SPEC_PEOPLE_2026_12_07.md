# Spec: People, one place for the people you know and what you share with each of them

Task #49459 (spec), build #49460. Author: Rafe@narko, 2026-12-07.

**Status:** active — approved; PR 1 (tables, the check, the window's commands) is built, the other PRs follow the table in section 5.
Related: the Chat spec (`SPEC_CHAT_COLLABORATIVE_PANE_2026_12_07.md`, #49450: the same pane, the Conversations section; its
principals, delivery and trust rules are reused here, not repeated), the LAN people spec
(`SPEC_LAN_PEOPLE_AND_PAIRING_CODE_GATE_2026_12_07.md`, #2848, build #2849: Lazo's, called "the LAN spec" below: the person id, the
states, the pairing and its code, the gate, `TRUST=person-verified`, and the per-person list of shared agents, which is one row
here), `SPEC_ATLAS_AGENT_MAP_2026_11_13.md` (Atlas), `SPEC_EDITOR_LIVE_FILE_RELOAD_2026_07_18.md` (the Editor's single-writer
guards), and the Vault's own sharing (`crates/srv-core/src/backend/vault/shares.rs`, which this does not touch).

## 1. The requirement

AgentMux is becoming a place where more than one person is present: people paired on a LAN today, teammates through AgentMux
Cloud after beta. Today the only thing a person can hand to another is a message. Wanted: share **things** with the people
you know, a Kanban board first, then the activity of chosen agents, a file or folder in the Editor, the Atlas map, and the
agents they may message; see at a glance who you share what with and who is looking now; and take it back in one click.

The concept is **People**: "your people", "share with people", "added to your people". It is one pane, `people`, with sections
(the Chat spec's rail): **People** (this spec), **Conversations** (Chat), **Messengers** (bridges, after beta). Swarm is your
agents; People is your humans. This spec is the People section and the **person page**; it is not a second pane.

It must not become a second permissions system. It answers one question, "what may this person see or do on my computer", in
one table, and every pane asks that table; the panes keep their own rules for everything else.

## 2. Guarantees

1. **Nothing is shared by default.** Pairing someone, or adding them to your people, gives them nothing. Every share is an
   explicit grant, per person, per thing, with a mode (read, or read and write where the thing supports it).
2. **The sharer's computer decides, on every request.** A grant is held by the instance that owns the thing and checked each
   time it is used; the other side holds no copy of the permission and cannot extend it. Revoke takes effect on the next request
   and closes what is open at once.
3. **A person's access is never the sharer's identity.** A write by a shared person to a Kanban board is recorded as that
   person, shown as theirs, and is never operator approval or an instruction from the user (the jekt rule, applied here).
4. **Every access by another person is recorded in the sharer's Audit** (who, what, when, read or write; never the content).
5. **Some things are never shareable:** Vault entries (they have their own sharing), credentials and tokens, Terminal panes,
   anything that runs a command or changes a setting on your machine, agent definitions and memory, and the Browser's profile.
   The share control is not offered in those panes at all.
6. **You see what you share, and what is shared with you, in one list per person.** There is no hidden grant: the person page
   and the pane's share control read the same table.
7. **No confirm is a modal.** Every confirm (remove a person, a wider grant) is a panel inside the element that asks.

## 3. Behaviour

### 3.1 Who a person is

A **person** is one entry in your people. Its identity is the LAN spec's: a **person id** (`acct:` plus a hash of the account's
id when the person is signed in, so every install of one account has the same one; `loc:` plus random bits when they are not),
a display name that is a claim of their machine until you have paired it, and a nickname that is yours alone and never sent
(LAN spec 3.1). People does not invent a second identity.

| Source | Becomes a person when | Shown as |
| --- | --- | --- |
| **LAN pairing**, state `paired-person` (LAN spec 3.2, 4) | The pairing code matched and the relation is "another person's" | Paired |
| **AgentMux Cloud teammate** (after beta; invite-only accounts) | The invitation is accepted by both; their id is the same `acct:` form | Teammate |
| **Your own machines**: `account` and `paired-own` | They are not people: they are you, and follow you (LAN spec 3.2) | not listed |
| **Not paired** (`unpaired`) and **`legacy`** | Not people yet: they stay in the Swarm's list with **Pair** (and, for `legacy`, the first-start confirmation of LAN spec 10) | not listed |

**One person who reaches you both ways is one entry, by identical person id, never by a matching name.** A cloud teammate and a
paired LAN person with the same `acct:` id are the same person: one row, with both routes. A person paired before they signed in
(`loc:`) who later signs in gets an `acct:` id: the person page offers "Sam signed in: use their account" as a panel, and it
applies only when you accept; until then the two routes stay separate rows. Grants stay keyed by person id and kind (4.1), so
that change moves them with the person.

**Add, rename, remove.** Add: "Add a person" in the People section opens the LAN spec's pairing panel (the machine to pair, the code,
"my own machine" or "another person's"; People never completes a pairing itself, LAN spec 4.4) or, after beta, the cloud
invitation; nothing is created until the other side accepts. Rename: inline on the person page, local to you. Remove: a panel
in the person page ("Remove Sam from your people? Everything you share with them stops now; their messages stay in
Conversations."), which is the LAN spec's **Unpair** (its section 8: the record, the pins made for that person and the room
memberships go, a signed notice tells the peer) plus every grant of this spec, both ways.
An entry can change under an open page (a computer paired again may come back as a new entry): the page reads again when a
pairing changes, and Remove, Rename, Merge or Revoke on an entry that has changed does nothing, says so and goes to the list.

### 3.2 What can be shared, and at what grain

Share things, not panes. A thing is named by a reference the sharer's instance can resolve and check.

| Kind | What is shared | Modes | In v1 | Notes |
| --- | --- | --- | --- | --- |
| `kanban_board` | One board (its columns and cards) | read; read and write (v1.1) | read | Writes by the person are marked as theirs; see 3.3. A board's existing agent-visibility list is unchanged and independent. |
| `audit_agents` | The Audit rows of **chosen agents** (their activity lines, never message text) | read | after v1 | Rows already carry an agent id and are scrubbed of secrets (`audit_activity/scrub.rs`); the shared view uses the same scrub plus a fixed 7-day window. |
| `editor_path` | One file or one folder (read), or one file with live co-editing | read; co-edit | after v1 | The Editor has no co-editing today (4.2). Read first; co-editing is its own build. |
| `atlas` | The Atlas map of chosen agents and hosts (names, states, links between them) | read | last | No message flow content, no task text. |
| `agent_message` | An agent of yours the person may message | message | with Chat | The LAN spec's per-person list of "my agents I share with that person" (its 4.5 and 6.2): the same list, one row of it here. The page shows the pairing's list itself; it is changed on the paired computer's page, not granted here. The agent receives their message as `TRUST=person-verified`, `coord` at most, never the user's word (LAN spec 6.3, 7). |

**Never shareable** is guarantee 5. A **folder** share is read-only, resolves by canonical path, and does not follow a link out
of the folder.

### 3.3 Writes by another person

Only a Kanban board allows writes, and only from v1.1. A shared writer can file and edit cards on the board they were given.
Every card and every history line they write carries `by_person` (their person id) beside the existing actor fields, and the
board shows their face on it. Their writes never start an agent by themselves: a card they file for one of your agents is a
task from "another person", delivered with that marker, never as the user's; approval of anything stays yours. They cannot move
a board's own sharing, rename agents, or see boards you did not share.

### 3.4 The UI

**The People section** (the pane's rail): a list of people. Each row: face (their picture or initials), name, a trust chip
(`Paired`, `Teammate`), a presence dot, and `you share 3 · they share 1`. A filter box, "Add a person" at the top, and people
who are looking at something of yours right now sorted first with the pane's name beside them.

**The person page** (click a person in the rail, a face in a pane's share control, or a person in the Swarm):

```
 Sam Rivera              Paired (LAN) · online              [ Message ]
 ─────────────────────────────────────────────────────────────────────
 You share with Sam                                  [ + Share something ]
   ▦ Board "Release"          read          [ Revoke ]
   ◉ Audit: Rafe, Clamk       read          [ Revoke ]
   ✎ docs/specs/ (folder)     read          [ Revoke ]
 Sam shares with you
   ▦ Board "Design"           read          [ Open ]
 Agents Sam may message
   Rafe  ·  Clamk                        [ + Add ] [ Remove ]
 ─────────────────────────────────────────────────────────────────────
 Recent: Sam read board "Release" · 2 min ago      (from your Audit)
 Rename · Merge with another entry · Remove from your people
```

**Share control** in the header of each shareable pane (Kanban board header, Audit, Editor, Atlas): a small stack of faces of
who can see this thing, a live ring on the faces of people looking at it now, and a **Share** button that opens a panel inside
the pane (not a modal) listing your people with a switch and a mode each. Sharing from here and from the person page edit the
same grant. A pane that cannot be shared shows nothing. Where the pane's content is open to another person, a thin band names
them ("Shared with Sam, read only").

**Revoke** is one click and needs no confirm (it only takes away; nothing is lost): the row disappears with an **Undo** for ten
seconds in the same place; the other person's open view closes with "Sam stopped sharing this".

**Opening what is shared with you:** "They share with you" lists items; Open shows the thing in a pane of the right kind, in a
read-only form labelled with the sharer, served by the sharer's instance (nothing is copied to your disk; an Editor file is
streamed, not saved). When the sharer is unreachable the row says so and keeps its last known title.

**Look:** the People section and person page use the shared UI primitives and tokens, so they follow the Omarchy look in dark
and light; faces are square (the skin's hard corners) with a one-letter fallback; presence is a dot and a ring, never a toast.
No confirm modal anywhere. Mock-ups, light and dark, are a deliverable of the build's first PR (section 5); the wireframe above
is the structure.

### 3.5 Tiers: what works before AgentMux Cloud teammates exist

| Tier | Works | Needs |
| --- | --- | --- |
| **This computer** (same host, several AgentMux) | Sharing with another person on this computer is not offered: it is the same person | |
| **LAN** (`paired-person`, the LAN spec) | Everything in section 3.2 for paired people; each request carries the LAN spec's install-signed envelope (its 5.1), so the gate knows which install, and so which person, it came from before the body is read; shared reads are streamed over the pair's encrypted channel | The LAN spec's pairing, envelope, gate and keys |
| **AgentMux Cloud** (after beta) | The same, between invited teammates, through the relay | The cloud half; its design is not in this document |

If the sharer's computer is off or off the network, shared items show "unreachable"; nothing is cached for others to read later
except what a person already holds in their own windows. The grants themselves stay with the sharer.

## 4. Design

### 4.1 One table, keyed by person id and kind

`people_share` in the identity store (the one the Kanban's tables are in, so every channel on the computer sees the same people;
SQLite, created on every open with no schema bump; the table is `db_people_share`):
`(person_id, kind, ref, mode, granted_by, granted_ms, revoked_ms, note)`; unique on `(person_id, kind, ref)`. `kind` is one of
`kanban_board | audit_agents | editor_path | atlas | agent_message`; `ref` is a board id, an agent uid (one row per chosen
agent for `audit_agents`, so one agent can be revoked on its own), a canonical path (a folder ends in `/`), an agent uid for
`agent_message`, or `*` (the whole Atlas map, and nothing else: a board, a path or an agent is always named). A merge keeps the
row's origin so a split can restore it (a small table `db_people_merged` holds the merged entry). A merged id that is added again (its computer is paired again) is an entry of its own, with nothing shared, and the entry it was merged into no longer stands for it. Storage is keyed by person id and kind exactly so that the LAN spec's per-person shared-agents list is the
`agent_message` rows and nothing is stored twice. The LAN spec stores that list inside the pairing record (its 4.5): to be agreed
with its author, recommended: `people_share` is the one store and the pairing record keeps only the relation; if the pairing
build lands first, `people_may` reads the list from the record for `agent_message` and PR 1 moves it, so nothing is ever kept
in two places. An unpair deletes the person's rows (LAN spec 8). A second table `people_person` (`db_people_person`) holds `(person_id, name, nickname, sources, added_ms)`; the pairing facts stay in the LAN
peer records (`tower/peers.rs`) and the cloud account identity, and are joined by id, not copied.

Every consumer asks one function: `people_may(person_id, kind, ref, mode) -> bool`, and nothing else reads the table. A pane
or API that serves another person calls it before every response and again when a stream is open (revoke closes it).

### 4.2 What each pane needs (starting point, from the code)

- **Kanban.** Boards have an agent-visibility list (`work_boards.rs`: `agents`, `visible_to`), by agent id, with no
  notion of a person. People is a separate check beside it:
  a person's request goes to a new person-scoped read API (a board and its cards, read-only) and, in v1.1, a person-scoped write
  API that stamps `by_person` (a new column next to `requested_by`, `filed_by` and the history `actor`).
- **Audit.** The Audit query is the window's own: an agent token is refused (`audit_query.rs`). Another person is neither, so it
  gets its own route that returns only the chosen agents' rows, the existing scrubbed summaries, no message text, a fixed 7-day
  window and a row cap.
- **Editor.** No co-editing exists (no CRDT, no cursor sync); it has single-writer guards only (disk conflict, live reload).
  Read-only sharing needs a person-scoped file-read route. **Live co-editing with cursors is a separate build with its own
  spec** (the library choice, the offline merge, the save rules); this spec only reserves the `co-edit` mode.
- **Atlas.** The map is built from the Swarm's agents, hosts and flow facts (`atlas-model.ts`); a shared view filters to the
  chosen agents and hosts and drops text.
- **Header controls.** There is no presence-faces or share element in any pane header yet; the build adds one shared
  component (`ShareFaces`) used by the four panes.

### 4.3 Trust and what arrives

A person's request is attributed by the LAN spec's envelope (its 5.1): the install id, mapped to its state and so to its person. A
request from `account` or `paired-own` is yours and needs no grant; one from `paired-person` is admitted only by `people_may`
(the LAN spec's gate, `lan_gate::admit`, gains a surface `People` that allows a `paired-person` install only when a grant
exists); one from `unpaired` or an unproven install gets nothing. It arrives as a person-scoped call, never as an agent or as the
window. Anything a shared person causes an agent of yours to receive is a jekt marked `TRUST=person-verified` with `PERSON=`
(LAN spec 7), `coord` at most, no `ESCALATE`; it is never the user's word and never approval. A Kanban card they file for an agent
is one such message.

### 4.4 Presence

Presence reuses the Chat spec's (4.5) and the LAN spec's online/away (a paired peer not seen for sixty seconds is away): a person's state, shared with the people they share with or talk to, and "is
looking at" a shared thing, sent only to its sharer and the other viewers of that thing, at most once per few seconds, not
stored.

### 4.5 Private design

The cloud half (invitations, account matching, relay behaviour, keys) is not in this document; it goes to AgentY in a private
note.

## 5. Cost and the v1 cut

Sizes: S = under a day for one agent, M = one to two days, L = three or more. PRs 3 to 5 depend on 1 and 2.

| # | PR | Size | Needs |
| --- | --- | --- | --- |
| 1 | `people_share` and `people_person` tables, `people_may`, srv RPC (list, grant, revoke, rename, remove), tests; absorbs #2848's per-person agent list | M | #2848 person id |
| 2 | The People section and person page in the `people` pane (the Chat PR 2's pane); rows, trust chip, presence dot, Add a person, remove and merge panels, light and dark mock-ups | L | 1, the pane |
| 3 | `ShareFaces` and the share panel; Kanban board header, read-only person-scoped board API, "shared with you" open view | L | 1, 2 |
| 4 | Audit sharing: person-scoped route, chosen-agent picker, the read view | M | 1, 2 |
| 5 | Editor sharing, read-only file and folder: person-scoped route, canonical-path checks, streamed view | M | 1, 2 |
| 6 | Atlas sharing: filtered map | S | 1, 2 |
| 7 | Kanban writes by a person: `by_person`, the marker, the person-scoped write API, "another person's" delivery for cards filed to agents | M | 3, Chat PR 4 |
| 8 | Editor live co-editing: its own spec first, then the build | L | 5 |
| 9 | Look checks and polish on macOS and Linux; docs page | S | all |

**Recommended v1 cut that fits before beta: PRs 1, 2 and 3, then 9** (People on the LAN, the person page, and Kanban board
sharing, read-only), then 4 to 6 in the order of the table, then 7. 8 is after beta. This matches the order of use: boards are
the thing people most want to hand over, and the first PRs prove the table, the checks and the UI that every other kind reuses.

## 6. Tests

- **The table.** Nothing is shared by default; grant then revoke; unique on person, kind and ref; `people_may` is false after
  revoke on the next call; a person removed loses every grant; a merge moves grants and a split restores them.
- **Every consumer asks.** A route that serves a person calls `people_may` before responding (a test fails a new route that
  does not, the way route authorization is checked today); an open stream closes at revoke.
- **Isolation.** A person with a grant for board A cannot read board B, or the board list; for the Audit of agents X and Y cannot
  read agent Z's rows, any text, or older than the window; for a folder cannot read a sibling, a parent, or through a link; for
  an agent can message only that agent.
- **Never shareable.** The share control is absent from Vault, Terminal, Browser and agent panes; the API refuses those kinds.
- **Identity and trust.** A write by a person carries `by_person` and shows as theirs; a card they file for an agent arrives as
  another person's message with `TIER` no higher than `info` and no `ESCALATE`; it is never operator approval; a marker-like
  line in a card is quoted data.
- **Audit.** Every shared read or write adds a row to the sharer's Audit with no content.
- **Person and gate.** A request from `unpaired`, an unconfirmed `legacy` or an unproven install gets nothing; from `paired-person`
  only what `people_may` allows; from `account` and `paired-own` it is the sharer's own; an unpair (LAN spec 8) deletes the
  person's rows and closes open streams on the `lan:pairing` event; the same `acct:` id on a LAN pairing and a cloud teammate is
  one entry, and a `loc:` person who signs in changes only when you accept.
- **The tiers.** With the sharer offline the item shows unreachable and nothing is served; with the cloud down a LAN share works;
  an unpaired peer gets nothing.
- **The pane (vitest, jsdom).** The rail and person page list shares from the table, Revoke removes the row with an Undo for ten
  seconds, the share panel and the person page edit the same grant, remove and merge are panels in the element (no modal),
  reduced motion.
- **Look checks (visual).** macOS (Clare; Masty or Maop) and Linux (Maricon; Opaz or Parlo) on the build, light and dark, at 1x
  and a zoomed pane: the People rail, the person page, the share panel in a Kanban header with faces and a presence ring, the
  read-only band, and a narrow pane. Windows by the author on the dev build.
- **Docs.** A People page in the user docs: what sharing is, what is never shared, how to revoke.

## 7. Open questions for the operator

1. **Name.** Settled: People ("your people").
2. **v1 reach.** People plus Kanban board sharing, read-only, on the LAN (PRs 1 to 3), the rest after. Recommended: yes.
3. **Do shared people write in v1?** Recommended: no; read-only in v1, writes in v1.1 once the marking and the "another person's
   card" delivery are proven (PR 7).
4. **Does a grant need the other person's acceptance?** Recommended: no. Pairing already means both sides chose each other; the
   item appears under "They share with you" with one notice, and they can hide it. A grant never gives more than read in v1.
5. **Audit sharing scope.** Chosen agents, last 7 days, scrubbed one-line rows, no text. Recommended: yes; or defer it as the
   least obviously wanted kind.
6. **Editor co-editing.** Worth the build (a CRDT and cursors in the Editor)? Recommended: share read-only first; decide co-editing
   after beta with its own spec.
7. **Teammates through AgentMux Cloud.** Invited people only. Recommended, as for Chat.

## 8. Not in this spec

Public links or guests; sharing with a group at once (a group is a Chat conversation, not a unit of sharing, in v1); sharing a
Browser tab or a Terminal; the Vault's sharing (it keeps its own); Messengers (bridges); mobile; the private cloud half; the
Editor's co-editing build.

Agent: Rafe@narko
