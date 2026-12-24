# SPEC: Factories that agents set up and run: a Factory MuxAPI, factory templates, and a first-run offer

**Status:** active, 2026-12-20. Task #50784. Approved. Shipped: PR 4, the setup backend (section 8 item 4) as window RPCs and as the Factory tool's actions (templates, create, change, retire, undo, ledger, export, staff), and the read half of PR 1 (line, bottlenecks, boards). Left: PRs 2, 3 and 5 of section 8. Builds on the Factory pane spec
(`docs/specs/SPEC_FACTORY_FLOW_LIVE_GRAPH_2026_12_19.md`, shipped: counts endpoint, counted strip, Factory pane,
Drone per-block status).

## 0. Requirement

A "factory" is a board whose stages, gates and staffing describe how work of one kind flows from an idea to a
finished result. Today a person can see one (the Factory pane) but only the built-in software flow exists, an agent
can read the board only as a pile of tasks, and nobody is told the feature exists. Four things are wanted:

1. **A `Factory` MuxAPI tool** so an agent can read the line in one compact call, find the bottlenecks, operate the
   line within its rules, record gates that today are only rules, and be told when something goes wrong.
2. **Agents set factories up themselves**: from a template or from a description, in one or a few calls, changeable
   and retirable later, with the person able to see what was made and undo it, and everything recorded as the agent
   that did it.
3. **Factory templates by type**, so a person or an agent starts from a known shape instead of a blank board.
4. **A first-run offer**: a new user is told, inside the app and without a modal, that they can set up a factory,
   and shown the types. A click shows a type; the person creates it, and starts it with Run.

Constraints that shape everything below:

- **The data stays where it is.** Stages are the board's stage set (the eight task sources regrouped into 2 to 8
  named columns, existing rules in `Tasks board_edit`); counts come from `kanban.stage-counts`; the graph is the
  definition-as-data shape the Factory pane already reads. This spec adds records and an API on top; it does not
  invent a second place where stages live.
- **Container agents get all of it.** Everything here is data and MuxAPI calls; none of it runs on the host.
- **No operator-only gate.** Anything an agent could do through the Kanban today it can do here. The one thing no
  agent can do is put words in a person's mouth (§2.4 says how a gate that needs a person's word is marked).
- **Cheap on tokens.** Reads are one call with a bounded answer; watches coalesce; nothing here makes an agent
  poll.

## 1. The `Factory` tool

One new MuxAPI tool, `Factory`, with a `board` argument on every action (default: the default board), mirrored by
RPC commands `factory.*` in srv so the Factory pane and the tool read the same answers. Read actions are open to
every agent that can see the board; every change action records its actor in the board's history and in the
factory ledger (§3.3).

### 1.1 Read the line: `line`

One call, one compact answer, built from the same computation as `kanban.stage-counts` (the two cannot disagree):

```json
{ "board": "main", "template": "software@1", "rev": 12,
  "stages": [
    { "id": "progress", "name": "Building", "count": 5, "held": 0, "oldest_age_s": 41200,
      "wip": 6, "state": "ok|near|over|held", "age_limit_s": 172800,
      "holders": [{ "agent": "a", "count": 2 }] , "seat": "builder" } ],
  "gates": [
    { "id": "checks", "label": "Checks", "after": "progress", "tracked": true, "waiting": 3, "failing": 1 },
    { "id": "look-check", "label": "Look check", "after": "merged", "tracked": true, "source": "marked",
      "waiting": 2, "failing": 0, "passed_recent": 4 } ],
  "over": ["review"], "failing_gates": ["checks"] }
```

Rules for the answer: no task payloads or results (counts, ids and ages only); at most 8 stages and the gates of
the graph; `holders` lists at most 5 agents per stage, the rest summed as `others`; the whole answer stays under
about 2 KB so a status look costs a few hundred tokens. `state` is `over` when the count is above `wip` or the
oldest item is older than `age_limit_s`, `near` at 80% of either, `held` when the stage is held (§1.3).

### 1.2 Bottlenecks: `bottlenecks`

What an agent asks when it wants to know where to help: the stages over a limit (as in `line`) and the **longest
stuck tasks** across the board, at most `limit` (default 10, at most 50):

```json
{ "stuck": [ { "task": "work#812", "stage": "review", "age_s": 190000, "holder": "agent-x|null",
               "why": "waiting on gate: checks (failing)" } ] }
```

`why` is computed, never free text, from a small fixed set so agents can act on it: `waiting on gate <id> (waiting|failing)`,
`on hold: <reason>`, `claimed, no heartbeat for <n> min`, `no holder (unassigned)`, `waiting on an answer from a
person`, `blocked by task <id>`, `stage held`. A task in none of these states has `why: "in progress"` and ranks
only by age.

### 1.3 Operate: `advance`, `wip`, `hold_stage`, `release_stage`, `assign_next`

The line is operated through the same Kanban moves that exist today; these actions are the ones that need a
factory's rules checked first, so they live here and not in `Tasks`.

| Action | What it does | Refused when |
|---|---|---|
| `advance` (`task`) | Moves a task to the next stage of the graph **when the gates between the two stages have passed** (§2). | A gate on the way is `waiting` or `failing`: the refusal names the gate and who can pass it. A task the caller does not hold and cannot see. |
| `wip` (`stage`, `limit` or `null`, `enforce`) | Sets the stage's work-in-progress limit, and optionally `age_limit_s`. `enforce: false` (default) makes the limit advisory: `line` shows `over` and watchers are told. `enforce: true` makes `advance` and `assign_next` refuse to add to a stage already at its limit. | `limit` below the number of tasks already there with `enforce: true` (it would strand them). |
| `hold_stage` (`stage`, `reason`) | Sets a stage flag: tasks sitting in the stage are skipped by every claim and by `assign_next` until `release_stage`. Tasks keep their own state. The reason shows on the node. | A stage that does not exist. |
| `release_stage` (`stage`) | Clears it. | |
| `assign_next` (`stage`) | Takes the next waiting task in the stage and starts it on a **free agent of the stage's seat**: an agent whose seat matches the stage's `seat` (§3.1), with no task held, idle, and able to take work (not limited or signed out). If none is free the answer says so and names why (all busy, none seated, all limited); it does not guess. Uses `Tasks start` underneath, so the task's own `target_agent` is honoured. | Stage held; stage at an enforced limit; the task is aimed at another agent. |

Nothing here weakens a gate or bypasses a rule the Kanban already enforces; `advance` is a convenience that
checks the factory's own gates on top.

### 1.4 Watch: `watch` and `unwatch`

An agent registers interest once instead of polling: `watch` (`board`, `on`: any of `over_limit`, `age_limit`,
`gate_failed`, `gate_waiting_over` with an optional `minutes`, `wake`: bool). srv emits mux events
(`factory:limit`, `factory:gate`; added to the events catalogue and `scripts/gen-mux-events.mjs`) when a stage
crosses a limit or a gate record turns `failed`. Delivery to the watcher is an `[AgentMux]` note, coalesced:

- at most one note per stage or gate per hour per watcher, and a "back to normal" note when it clears;
- a note never starts a turn by itself (it arrives with the agent's next message), unless the watcher registered
  with `wake: true`, in which case it is delivered as a message that starts one;
- a watcher that stops (the agent is stopped, deleted or retired) is dropped.

A watch is recorded as the agent that made it and shows in the Factory pane's detail ("watched by <agent>").

## 2. Gates as data

Today the Factory pane draws two kinds of gate: **tracked** (counts computed from pull-request state: checks,
review, merge queue) and **rule-only** (a look check, the operator's word, a second check on risky paths), which
are drawn as "rule only, not tracked" because nothing records whether they were met. The Factory flow spec left
answer records for later; this is that later.

### 2.1 The gate record

A new table `db_factory_gate_marks` (board, gate id, task id, state, by, at, evidence, quote), one current row per
(board, gate, task), with history kept:

- `state`: `waiting` (the default, implied when there is no row), `passed`, `failed`.
- `by`: the acting agent (as everywhere), never the person; `evidence`: an optional link (a PR comment, a report,
  a screenshot path) and a note of at most 300 characters.
- A new head on a PR, or a task sent back, **resets the mark** for gates declared `resets_on: new_head`, so a look
  check passed on an old commit does not count for a new one (§2.3 says how a gate declares it).

### 2.2 `gate_mark` and `gate_clear`

Each mark an agent gives, and each one it clears, is a line on the card's history: the agent, the gate, what was
said and the note given. A drone's result line says the drone gave it.

`Factory gate_mark` (`task`, `gate`, `state`: `passed` or `failed`, `note`, `evidence`, `quote_of`) writes the
record. A marked gate stops being "rule only": the pane draws it as a tracked gate whose count is the tasks at its
stage with no `passed` mark, and the node says "marked by <agent>, <age> ago". `gate_clear` returns it to
`waiting`. A gate's answer records are visible in the gate's detail (its recent marks with who and when), so the
person can see exactly what was claimed.

### 2.3 What a gate declares, and who may mark it

A gate in the graph definition gains four fields (additive to the shape the pane reads today):

```json
{ "id": "look-check", "label": "Look check", "after": "merged", "tracked": false,
  "who": "agent", "resets_on": "new_head", "needs": "marks" }
```

- `who`: `computed` (the app computes it: checks, review, merge queue; nobody marks it), `agent` (any agent that can
  see the board may mark it), or `person` (it needs a person's own words).
- `resets_on`: `new_head` (a new pull request head), `new_evidence` (§2.5) or `none`.
- `by`: for an `agent` gate, who may mark it: agents by id, and drones at one version (§2.6). Empty: any agent that
  can see the board, and no drone.
- `needs`: `computed`, or `marks` (a `passed` mark is required), so the same field drives `advance`.
- A `person` gate can be marked by an agent **only with `quote_of`**: the number after `TS=` of a message the person
  typed to that agent, exactly as `Message send` takes it. srv copies the person's words from its own record and
  stores them on the mark; the pane shows them as the person's quoted words. Without `quote_of`, `gate_mark` on a
  `person` gate is accepted but stored as `agent-marked, not attested`, drawn differently (an outlined mark with
  "agent says the person approved; no quote"), and `advance` refuses to count it. This is the one boundary the
  workspace already has: nobody forges the person's voice, and nothing else is gated on a person.
- Stale quotes: a `quote_of` older than the mark's gate window (default 24 hours, per gate) is stored but shown as
  stale and not counted.

### 2.4 What changes in the Factory pane

Only what the pane already draws: the gate diamond for a marked rule-only gate now carries a count, its detail
shows recent marks, and a failing mark turns the diamond to the warning colour. No new controls: the pane stays
read-only (Factory flow spec §4.4); marks come from agents through the API.

### 2.5 A mark tied to what it was given for

A mark is a line saying a gate was met. It can also carry the hash of what was judged, and stop counting when that
changes.

- Whoever works a card sets its **evidence hash**: `Factory evidence` (`task`, `hash`: `sha256:` and 64 hex
  digits). The card's holder sets it, or the holder's lead; on a card nobody holds, only the lead of the agent it is
  for. AgentMux compares hashes it is told. It computes none and reads nothing the hash stands for.
- `gate_mark` records the hash the card has. `hash` on the call must equal it, or the mark is refused.
- A gate with `resets_on: new_evidence` takes a mark **only with `hash`**, the one the marker checked. There is no
  falling back to the card's own: the evidence may have changed between the check and the mark.
- A new hash undoes, in the same transaction, the passed marks of `new_evidence` gates that were given for another
  one. Other gates don't look at the hash and keep theirs. Going back to an earlier hash does not bring a mark back.
  A failed mark stays. Where the pass undone carried the person's own words, the card's history says that the gate
  asks again.
- A person's words typed before the card's evidence took its present hash do not count for it.
- The hand-in, the completion and the accept (by an agent, or by a merge) compare again **in the statement that
  changes the task's state**: if the evidence moved since the gates were judged, nothing moves. Starting a task
  judges its gates and does not compare a second time.
- **Older builds on the same store do not read hashes.** They take and count a mark with no hash on a
  `new_evidence` gate, and finish a task without comparing. Do not rely on a hash gate until every AgentMux that
  opens the store has this change.

- Saving a plan refuses a gate that could never pass where it stands: `new_evidence` before the work starts, and
  `spec-approval` on a line whose one stage for research and specd takes every card on to the build. Stages edited
  later in board settings are not checked against the saved gates.
- A gate holds a move, not the card to its board. An agent that takes a card off a board with gates gives a reason; the
  card records the agent's name, whether it was the lead at that time, and the gates not passed. No mark goes with the
  card: on a board with gates they start again. An agent does not change a card's kind where the new kind would ask
  fewer gates, and a card being worked as research becomes a build card only once the gates a build card's claim asks
  have passed.

### 2.6 A drone run marks a gate

A Drone step, **Mark a gate**, records `passed` or `failed` for a task, as the run.

- A gate takes a drone's mark only from a run it started for that card: `Factory check` (`task`, `gate`) starts the
  drone the gate names, at the version it names, with the gate's own input (`gate`, `task`, `board`, `hash`). The
  caller chooses none of it, and must be able to start that drone without the person being asked. A run started any
  other way (by hand, a schedule, a job, a webhook) marks no gate. A send-back, and on a gate that resets on a new
  head or new evidence a change of either, ends what the run may mark.
- Every run a gate started is kept, and the card's history says each one and how it answered ("passed on run 4 of 4").
  Where the drone starts an agent, three runs on the same evidence that did not pass are the limit: it runs again after a
  new commit or a changed result, or when the holder's lead starts it. A drone of fixed steps runs as often as wanted.
- It counts only when the gate's `by` names the drone at one version: `drone:<id>@<graph hash>`, which `Drone get`
  gives as `gate_name`. A gate that names no one takes no drone's mark.
- A pass belongs to the version that gave it: once the gate's `by` no longer names that version, it stops counting.
- The hash compared is the one of the graph the run **started** on. A run whose drone was edited since it started
  marks nothing, whichever version the gate names.
- Never a gate that needs a person's own words, never a computed gate.
- A run that replays an earlier one, a drone called by another drone, and a run in which a step was skipped with an
  output given from outside mark no gate.
- The mark is recorded as `drone:<name>, run <id>`, never as an agent or a person.
- **What the graph hash covers:** the drone's own graph. It does not cover a drone, a script or an agent the drone
  calls, or what started the run. A step that runs a script by path can run a changed script while the hash stays
  the same; where that matters, pin the file (`run` step, `pin`).

## 3. Agents set up and change factories

### 3.1 The factory record

A board gets an optional **factory record**, stored with the board: the template it came from and its version, the
graph definition (nodes, edges, gates, in the shape the pane reads), per-stage `seat`, `wip`, `age_limit_s` and
`enforce`, the stage-to-sources map (the board's stage set), and the ledger of changes (§3.3). `kanban.stage-counts`
returns the board's own graph when it has a record and the built-in software graph when it has none, so every
existing board keeps working untouched. Which stages a factory can have is bounded by the Kanban's own rule (2 to
8 stages, every one of the eight sources shown by exactly one, "needs" by a stage of its own); a template that
breaks it is refused with the reasons, never repaired.

### 3.2 Setting one up: `create`

`Factory create` takes **either** `template` (an id from §4 or from the user's templates) **or** `plan` (the
template shape inline, as JSON), plus `name`, `slug`, `agents` (who sees the board; empty for all) and `staff`
(`none`, `suggest` or `create`, default `suggest`). It does, in order, and reports each step:

1. validate the plan (stage rules, graph, gates, seat names) before anything is written;
2. create the board (`board_create`), set its stages (`board_edit`), and write the factory record;
3. **Seats** are set with the `staff` action (`board`, `seat`, `agent`), one agent at a time, after `create`: it seats an
   agent in one of the factory's seats (the plan's stage and staffing seats) by writing the agent's own seat with `Agents
   set_seat`'s rules, as the caller. The seat name goes in the agent's qualifier when that is empty, else its area, so what
   the agent already owns is never overwritten; an agent with no seat becomes a specialist under the caller. It is one change
   set: undo puts the agent's seat back unless it was changed since, and `retire` clears the seats the factory set (undoing
   the retire gives them back);
4. **Staffing** with `staff: create` is not offered by the call: the agents are made with `Agents create` (a card for the
   person with the existing countdown for each, never started; the suggested models are in `create`'s answer and never
   forced), because a Factory call does not act from the caller's pane, which that card needs. `create` answers with the
   suggested seats and `staff: "create"` is refused with that instruction;
5. return the **change set** id and a short summary the agent can explain.

**From a description.** The server does not interpret prose. An agent that is given a description ("a factory for
turning customer emails into support answers") builds a `plan` itself from a template it read (`Factory
templates`, `Factory template <id>`), changes what differs, and sends it. The answer to a malformed plan names the
fields to fix, so an agent can correct itself in one more call. This keeps the server deterministic and the
reasoning where the tokens are already being spent.

Creating a factory needs no confirmation from the person beyond the staffing card (agents cost money; boards do
not), because it is fully undoable (§3.4) and recorded.

### 3.3 Change and retire: `change`, `retire`

- `change` takes the same plan shape as a **patch** against the record (add or rename a stage, move a source
  between stages, add or edit a gate, set limits or a seat, replace the graph) and applies it as one change set. A
  stage change goes through `board_edit` with the board's `stages_rev`, so two agents changing the same board
  conflict instead of overwriting each other.
- `retire` archives the board (read-only, reversible), clears the seats this factory set, stops and deletes agents
  **this factory created** that are idle and not shared with another board, and drops watches. It never deletes
  tasks, boards with tasks, or an agent somebody else made. A board with tasks is archived, not deleted.
- Every change is a **change set**: an id, the acting agent, the time, the patch, and enough of the previous state
  to reverse it. The ledger lists them, newest first.

### 3.4 What the person sees, and undo

Every factory has a **ledger** shown in the Factory pane's detail (a section, not a modal): "Made by <agent>:
board, <n> stages, <m> gates, <k> agents created, <j> seats set", then each later change with who and when, each
with an **Undo**. `Factory undo` (`change`) reverses one change set and everything after it on the same board, or
the whole creation: it puts the stage set back (to the recorded previous set or the default eight), archives the
board it created, clears seats, deletes the agents it created if still idle and unused. Undo is refused, with the
reason, when something it would remove has since been used (a task was started on a created agent, an agent made
by someone else was moved onto the board): it then offers the part that is safe. Undo is recorded as the acting
agent, whether an agent calls it or the person presses it in the pane.

### 3.5 Recorded as the acting agent

Boards, stages, gate marks, limits, holds, seats, watches and change sets all carry the actor's id, as every
Kanban action does today; a person's own click in the pane is recorded as the person. No tool action ever records
as the person on an agent's behalf.

## 4. Factory templates by type

A template is the data of §3.1 plus a staffing list, with a name, a one-line purpose and a version. Each of the
eight sources is shown by exactly one stage. Stage names below are the defaults a person sees; limits and models
are suggestions only.

| Type | Stages (sources they take) | Gates | Seats it staffs | Suggested models |
|---|---|---|---|---|
| **Software** (the built-in flow, as a template) | Backlog; Research; Specd (spec approved); Building; Needs a person; Review; Merged; Released: one stage per source | spec approval (`person`), checks, review, merge queue (`computed`), look check (`agent`, `resets_on: new_head`), release word (`person`), second check on risky paths (`agent`) | owner/spec, builder, reviewer, release | strongest available for spec and review; a fast, cheaper one for building |
| **Research and reports** | Questions (backlog); Gathering (research); Outline approved (specd); Writing (progress); Needs a person (needs); Review (review); Accepted (merged); Published (released) | outline approval (`person`), sources checked (`agent`), fact review (`agent`), publish word (`person`) | researcher, writer, reviewer | strong reasoning model for research and review; mid-size for writing |
| **Docs and content** | Ideas (backlog + research); Drafting (specd + progress); Needs a person; Edit (review); Live (merged + released) | style check (`agent`), link check (`computed` if the repo has one, otherwise `agent`), approval (`person`) | writer, editor | mid-size writer; strong editor |
| **Support and triage** | New (backlog); Triage (research); Answering (specd + progress); Needs a person; Resolved (review + merged + released) | reply approval for sensitive categories (`person`), escalation (`agent`) | triager, responder | fast model for triage; strong for answers; one human-in-the-loop stage |
| **Legacy porting** (preview: listed and usable as a plan, staffing off until its own tool ships) | Inventory (backlog + research); Characterize (specd); Porting (progress); Needs a person; Parity check (review); Cutover (merged); Retired (released) | behaviour parity (`computed` from checks), cutover word (`person`) | analyst, porter, checker | strong reasoning for analysis; mid-size for porting |
| **Personal knowledge** | Capture (backlog); Digest (research + specd + progress); Needs me (needs); Filed (review + merged + released) | keep-or-discard (`person`) | one agent | a small, cheap model; one agent, no review chain |
| **Blank** | Backlog; Doing; Needs a person; Done: the smallest valid stage set | none | none | none |

The first run offers the first six (§5). **Recommendation:** ship Software, Research, Docs, Support, Personal and
Blank in the first build, with Legacy porting as a preview entry so the type is visible and the stage and gate
shape is settled, without staffing until it has a real owner.

### 4.1 What a template contains

```text
<template-id>/
  factory.yaml        # OFS: name, blueprint (stages, gates); x-agentmux: board, limits, ledger defaults
  workers/<seat>/worker.md   # OFS worker per staffed seat: harness, a suggested model, instructions body
  x-agentmux/board.yaml      # the board's stage set (name, colour, takes), per-stage seat, wip, age_limit_s
```

The template is an **Open Factory Spec tree** with `x-agentmux` keys, the same layout and keys the fleet-as-code
work uses (`schemaVersion 0.1`; a plain OFS reader ignores the `x-agentmux` parts). Mapping:

| Template piece | OFS | `x-agentmux` where OFS has none |
|---|---|---|
| Stages in flow order | `blueprint` stages | `board.stages[].takes` (which task sources a column shows), `colour` |
| Who works a stage | `blueprint` stage `worker` (one) | `assignee: seat` so "whoever holds this seat" can be named, the same key as fleet-as-code |
| Gates | blueprint `gates` | `who`, `needs`, `resets_on`, `tracked` (§2.3) |
| Limits | none | `wip`, `age_limit_s`, `enforce` |
| Staffing | `workers/` | `seat`, `suggested_model`, `suggested_route` |
| Purpose and type name | `description` | `type` (the offer's label) |

### 4.2 Where templates come from, and adding your own

- **Built in:** the app ships the templates above as embedded trees, read-only, versioned (`software@1`).
- **Yours:** a tree in the user's templates folder (`factory-templates/<id>/`, beside the app's other user data) is
  listed with the built-in ones. `Factory export` writes an existing factory (its record and staffing) out as such
  a tree, so "make a template from the factory that works" is one call; the person can edit the files and a file
  that breaks a rule is refused with the reasons when listed.
- **A pack** (a factory pack in the pack format) carries the same tree inside its envelope, so a shared template
  arrives the same way as any pack, with its own permissions and signing; the template loader accepts the tree
  and ignores the envelope. A template from a pack is shown with where it came from.
- **Fleet as code.** One Open Factory Spec parser serves both: a blueprint from the fleet-as-code tree and a
  template are the same shape, so a team's own factory definition can be loaded as a template (or exported back)
  with no second format. This spec does not depend on the fleet-as-code spec being approved: the loader reads the
  subset of OFS above and ignores keys it does not know; fleet-as-code can adopt the same subset later without a
  migration.

## 5. The first-run offer

**What the person sees.** Once, near the end of first run (after sign-in and the first agent is available), and
for people who already have a board, once at the top of the Kanban or Factory pane after the release that ships it:
an inline card, in the pane and never a modal, titled "Set up a factory", with one line ("A factory is a board
where agents hand work from idea to done, with checks along the way") and the types as small buttons or rows: the
purpose line of each template of §4. Two links: "What's a factory?" (opens the docs page) and "Not now".

**Rules:**

- **A click looks, it does not choose.** A click on a template shows it in the same panel: what making it does, and
  its name. Nothing is sent or made. "Create this factory" in that view makes the board, its stages and its checkpoints,
  with no agent, and starts nothing. A Drone is made from a template the same way.
- **Work starts at Run.** A made factory does nothing by itself. Its "▶ Run" opens a panel that names the agent to be
  asked (the person's lead when it is free, otherwise their pick; never one in the middle of a turn), what it is asked
  to make and start, that running agents uses the accounts' quota, and that it can be undone. Run in that panel is the
  person's approval. It does not count on the card for making an agent: a saved "always allow" or a setting skips it.
  The request is a short, fixed brief with the template id and the board's slug.
- **Once, and dismissable.** State is `factory:offer` in settings: `unseen`, `dismissed` (with the release it was
  dismissed at), `chosen` or `done`. It shows only when `unseen`. "Not now" sets `dismissed` and it never returns
  by itself; a later release does not re-show it. Creating a factory in the app (from the card, the Factory pane or its
  template panel) sets `chosen`, so the new factory's board does not open under the card. Existing users with several boards and tasks see it once, as a
  card, not a startup interruption.
- **Never in the way:** not a toast on every start, not a modal, not above a pane the person is typing in. It sits at
  the top of the Kanban or the new-tab surface.
- **Always reachable afterwards:** the Factory pane's empty state shows the same types; the command palette has
  "Set up a factory"; and an agent can offer it by calling `Factory templates`.
- **No agent present:** a user with no agent yet can look at templates and make a factory; Run says that no agent is
  free.

## 6. Open questions for the operator, each with a recommended answer

Defaults below stand unless the operator says otherwise.

1. **One new `Factory` tool or more actions on `Tasks`?** *Recommend:* a new tool. The Kanban's `Tasks` tool already
   carries 30 actions for one task's life; a factory is a different object (the line, its rules, its ledger), and a
   separate tool keeps each tool's description short for the agents that read it.
2. **Advisory or enforced WIP limits (§1.3)?** *Recommend:* advisory by default, with `enforce` per stage as an
   opt-in. A limit that blocks work should be a choice made for one stage, not something every template ships with.
3. **Who may operate a line?** *Recommend:* every agent that can see the board may read, mark agent gates, set
   limits, hold and release a stage and `assign_next`; every action is recorded and undoable from the ledger. No
   "operator only" checks; the one boundary is that a `person` gate is attested only by `quote_of` (§2.3).
4. **Should creating a factory ask the person first?** *Decided:* yes. Making one takes a second, named button after
   looking at the template, and asking an agent to staff and start it takes Run and its own confirm. The card for
   making an agent is not counted on, since a saved "always allow" or a setting skips it. Undo is one press in the
   ledger.
5. **Which templates ship in the first build (§4)?** *Recommend:* Software, Research and reports, Docs and content,
   Support and triage, Personal knowledge and Blank; Legacy porting listed as a preview with staffing off.
6. **Template format (§4.1).** *Recommend:* an Open Factory Spec tree with `x-agentmux` keys, built-ins embedded,
   user templates in a folder, packs able to carry one. It reuses the fleet-as-code mapping and avoids a third
   format.
7. **First-run placement and frequency (§5).** *Recommend:* an inline card once at the end of first run, and once
   for existing users at the top of the Kanban or Factory pane; dismiss is permanent; the palette and the
   Factory pane's empty state keep it reachable.
8. **Staffing a template.** *Recommend:* agents are created but not started, with a suggested model recorded and not
   forced, so a person never pays for a session by clicking a template. Starting is a deliberate step (the agent
   explains it).
9. **Freeze exception.** *Decided:* PRs 1 to 5 of §8 all land before the January beta, including the first-run
   offer (it is not useful without templates, so PRs 4 and 5 go together). Only PR 6 (user templates, packs,
   fleet-as-code load) waits until after the beta.
10. **Stage hold semantics (§1.3).** *Recommend:* a stage-level flag that claims and `assign_next` respect, with a
    visible reason, and not a rewrite of each task's own hold. Releasing it restores everything without touching
    the tasks.

## 7. What the build must verify first

Each of these was read from the shipped code and tools but gets a one-line check as the first step of the PR that
needs it, before a design assumption is built on it:

- `kanban.stage-counts` and the graph definition live where the pane reads them (PR 1), and the board record can
  carry a graph without changing any board that has none.
- A stage set that `board_edit` accepts today is exactly the set a template may name (PR 4); templates are tested
  against the same validator the tool uses, not a copy.
- Claims and `Tasks start` can honour a stage hold flag without a change in every caller (PR 3); if not, the flag is
  checked in the one claim path that exists.
- The gate reset on a new head (PR 2) can read the PR head the Kanban already stores for a task with a `links.pr`.
- `Agents create` and `Agents delete` rules (only agents the caller made, only stopped) are sufficient for
  `retire` and `undo` (PR 4), including for a container agent.

## 8. Build order: separate PRs, each useful alone, read first

1. **`Factory line` and `bottlenecks`.** srv: `factory.line` and `factory.bottlenecks` RPCs over the shared counts
   computation; MuxAPI `Factory` tool with the two read actions (and `boards` listing which have a record); docs
   page in `agentmux-docs`. Tests: `line` agrees with `kanban.stage-counts` on a fixture board (including held
   tasks and spec/build pairs); the answer stays under the size bound with 8 stages and 50 tasks; `bottlenecks`
   orders by age and names `why` from the fixed set; a container agent can call both.
2. **Gates as data.** `db_factory_gate_marks`, `gate_mark` and `gate_clear`, the gate fields of §2.3, reset on a
   new head, `quote_of` attestation, `watch` and `unwatch` with the two mux events and coalesced notes; the pane
   shows a marked rule-only gate as tracked. Tests: marks and clears; a `person` gate without a quote is stored as
   unattested and not counted by `advance`; a stale quote is not counted; a new head resets; watch notes are
   coalesced to one per hour and a "cleared" note follows; vitest for the diamond with a count and the
   unattested style.
3. **Operate.** `advance`, `wip`, `hold_stage`, `release_stage`, `assign_next`. Tests: `advance` refuses at a
   waiting or failing gate and names it; enforced limit refuses and advisory does not; a held stage is skipped by
   a claim; `assign_next` picks only an idle agent of the stage's seat and says why when none is free; everything
   recorded as the caller.
4. **The factory record, templates and `create`, `change`, `retire`, `undo`, `export`.** The built-in template
   trees, the OFS-subset loader and its validator, the ledger section of the Factory pane, staffing through
   `Agents create`. Tests: each built-in template validates and `create` makes the board, stage set, graph and
   seats it declares; a broken plan is refused with reasons and writes nothing; `undo` restores the previous
   stage set and archives the board; `undo` is refused when a created agent has since been used; `export` then
   `create` round-trips; a container agent creates and undoes a factory.
5. **First-run offer.** The card (Kanban and new-tab surface), `factory:offer` state, the Factory pane empty state
   and the palette entry; the brief sent on a click. Tests: vitest: shows when `unseen`, not when `dismissed` or
   `chosen`, "Not now" persists, no `role=dialog` anywhere in the card, narrow width keeps every type reachable,
   a click sends the template id and nothing else.
6. **User templates, packs and fleet-as-code load** (follow-up, after the others and after the January beta):
   template folder, packs carrying a tree, and loading a team's blueprint as a template.

Each PR: a changeset, user docs in the same PR (the Factory page in `agentmux-docs`, with the `Factory` tool's
actions), `gen-rpc-stubs --check` and `gen-mux-events --check` for the RPC and event additions, Rust tests run
off the operator's own machine.

### 8.1 End-to-end acceptance (a real test account, through the real front door)

The feature is accepted only when this has been done by a real test account, the way a person would, on a fresh
profile of a current build:

1. Sign in as the test account; first run ends with the offer card; the card is inline, with no modal.
2. Click "Research and reports". The person's agent calls `Factory create`; the Factory pane shows the new graph
   with the stage names and gate diamonds, and a ledger line "Made by <agent>"; agents were created and are not
   started.
3. File three tasks on the board through the Kanban and advance them with `Tasks` as an agent would; the strip
   counts move; mark the "sources checked" gate on one; `Factory line` shows it; `Factory bottlenecks` names the
   oldest and why.
4. Set a limit of 1 on a stage with `enforce: true` and show `advance` refused, then `enforce: false` and see the
   stage `over` and one coalesced note to a watcher.
5. Undo from the ledger: the board is archived, the stage set restored, created agents deleted; the ledger shows
   the undo as the person.
6. Repeat the first-run path for the "Software" type and confirm the board matches the built-in flow the pane
   shows today.

A report says which results were end to end and what, if anything, was injected (no money is involved); a gate
mark or a task written by a script rather than through the front door is named as such.

## 9. Non-goals for this round

- Editing a factory's graph by dragging in the pane (the pane stays read-only; edits are `Factory change`).
- A foreman that routes work between stages by itself: `assign_next` is a call an agent makes, not a daemon.
- Automatic scoring of finished work, self-improvement of a factory, or benchmark suites (as in the Factory flow
  spec).
- A template marketplace or sharing outside packs.
- Per-stage budgets in dollars (token counts only, as everywhere).
- Importing a team's whole fleet definition (that is the fleet-as-code work, which can use the same loader).

## 10. Build notes

- **Templates are JSON documents in PR 4.** The workspace has no YAML parser, and adding one is a dependency and a lock file change. The built-in templates and an agent's inline `plan` use the same keys as the OFS mapping in §4.1 (stages with `takes`, `seat` and limits; gates with `after`, `who`, `needs` and `resets_on`; workers with a seat, harness, suggested model and instructions), flat in one document. The loader is one function (`factory::builtin::parse`); reading an OFS YAML tree into the same plan can be added later without changing any check.
- **The graph is source-based**, like the graph the Factory pane reads today: its nodes are the eight task sources, a gate comes after a source, and the board's stage set groups the sources into columns.
