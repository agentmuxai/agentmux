# Spec: Factory flow — the whole workflow as a live, read-only graph

**Status:** active — step 1 (counts endpoint and strip) is in PR #10706; approved 2026-12-19 with a feature-freeze exception (before the beta), every recommendation in §6 taken, including the Factory pane (§4) and the strip on both surfaces (§4.3). Steps 2–3 follow as their own PRs.
**Date:** 2026-12-19. Repository: agentmux.

## 0. Requirement, in own words

AgentMux already runs a whole software factory: work enters as tasks on a Kanban board, passes through stages
(backlog, research, spec'd, in progress, needs you, review, merged, released), and leaves as merged pull requests
and releases. Some of those stages are gated: a spec waits for a person's approval, a pull request waits for
checks and a review verdict, a merge waits for the merge queue, a release waits for a person's word, and a
built artifact waits for a look check on other platforms before it ships.

Today a person can see the stages as board columns, but nothing shows the factory as one picture: which stages
exist, how work flows between them, where work is piling up, and which gates the waiting work is sitting at.
Several gates today are rules in text rather than anything the app draws or counts.

This spec proposes a read-only **Factory flow** view: a graph of the stages work passes through, with a live
count of work in each stage, gates drawn as gates, and a click on any node listing the tasks and pull requests
waiting there. It changes nothing about how agents work; it makes the existing flow visible. A comparable
product's public blueprint view shows its workflow the same way — stages as a graph with live run counts — and
that is the shape of interface wanted here, adapted to data AgentMux already has.

Explicitly out of scope for this round (see §7): an editor for the graph, an agent that routes work between
stages, automatic quality scoring of runs, self-improvement proposals, and benchmark suites.

## 1. What the view shows

### 1.1 Stages as nodes, in flow order, with nesting

- One node per Kanban stage source, in flow order: Backlog, Research, Spec'd, In progress, Needs you, Review,
  Merged, Released. The eight stage ids already exist (`ColumnId` in
  `frontend/app/view/kanban/kanban-columns.ts`) and boards may define a custom stage set; the graph reads the
  board's own stage set, so a custom board draws its own stages.
- The spec-then-build split is shown with edges: a spec task feeds its build task (`after` dependencies), so the
  Spec'd → build edge is visible rather than implied.
- Stages may nest where the stage graph definition (§3) says one stage is a sub-step of another; a nested stage
  draws inside its parent with its own count.
- "Needs you" is an overlay, not a flow step: work that is blocked on a person is badged on whichever node holds
  it, in addition to its count in the Needs column.

### 1.2 Live counts, and where work piles up

Each node shows:

- **Task count** — how many tasks are in that stage now, on the selected board.
- **Oldest wait** — how long the longest-waiting task in that stage has been there. A stage whose oldest wait
  grows faster than its count shrinks is where work is piling up; the view makes that one glanceable by
  sorting/highlighting on oldest wait.
- **Median token tally** — from the existing per-task token tally roll-up, per stage. Token counts only; there
  is no dollar figure anywhere in this view.

### 1.3 Gates drawn as gates

Between nodes, the gates work waits at are drawn as gate nodes (diamonds), each labelled with the rule in one
line and who answers it, and each showing how many items wait at it:

| Gate | Who answers | Data today |
|---|---|---|
| Spec approval | The operator | Task state (a spec task in Review). Countable from the board. |
| Pull-request checks | CI | PR check roll-up per head commit. Countable. |
| Review verdict | The review bot | PR review state per head commit. Countable. |
| Merge queue | The merge queue | PR queue state. Countable. |
| Look check (other platforms, with a deadline) | Testers | **Rule only, not tracked.** Shown labelled as such. |
| Operator's word (release, deploy, spend) | The operator | **Rule only, not tracked.** Shown labelled as such. |

For the tracked gates the count is real data (§2). For the rule-only gates the view says so plainly — that label
is itself useful: it shows exactly which parts of the factory are invisible. Clicking a gate shows its rule text
and the items waiting at it (for tracked gates) or an explanation that nothing records them yet (for rule-only
gates). Making a rule-only gate tracked requires a record of the answer (§2.3) and is a separate decision (§6).

### 1.4 Clicking through

- Clicking a stage node opens the Kanban filtered to that stage on that board (§2.2 counts are per board), so
  the tasks — and, for PR-bearing stages, their pull requests with check/review state — are listed by the
  Kanban's own UI, not a second list UI. The Kanban pane is brought forward, as a deep link there does today.
- Clicking a gate shows the items waiting at that gate in the same filtered Kanban, or the rule text for
  rule-only gates.
- A stage that a Drone automates (step 3, §5) links to the Drone pane at that Drone's run, so the factory
  picture and the automation that runs a stage are one click apart.
- The view is read-only: no dragging, editing, or reassigning from the graph. Anything that changes work happens
  in the Kanban, the Drone pane, or a task drawer, as today.

## 2. Where each number comes from

All of this data already exists except the counts endpoint (§2.2).

### 2.1 Existing sources

- **Stage membership** — the Kanban stage computation from task state, kind, `after` dependencies and PR state
  (the same computation that places a card in a column today). The graph must use this computation, never a
  second one, or the picture and the board will disagree.
- **Edges** — `kind` (spec vs build) and `after` dependencies on each task.
- **Oldest wait** — task timestamps and stage-entry events from the work-event log.
- **PR gates** — the per-task pull-request record: check roll-up, review verdict per head commit, merge-queue
  state, and who the PR waits on. This is the same data the PR chips on a card already show.
- **Token tally** — the existing per-task token tally (by stage, cause, agent and model), rolled up to a
  per-stage median.
- **Live updates** — the existing `workqueue:changed` event for board changes, and the existing run events for
  step 3 (§5). The view subscribes like the board does; it never polls.

### 2.2 The new counts endpoint (required)

`kanban.list` returns the whole board and is heavy — `SPEC_KANBAN_PERFORMANCE_2026_12_13` measured it as the
largest single cost in a busy install's log. The Factory flow view must not poll it, and must not need the whole
board to draw counts. So srv gains a small counts RPC, for example `kanban.stage-counts`, answering per board:

- per stage: task count, oldest task's entry time, median token tally;
- per tracked gate (§1.3): how many items wait at it;
- nothing else — no payloads, no results, no card text. The answer is a few hundred bytes.

The endpoint computes stage membership server-side with the same function the board uses, so counts and columns
cannot drift. Clicking a node then fetches the filtered task list through the normal board path (§1.4).

### 2.3 Records for rule-only gates (later, optional)

Counting a look check or an operator's word needs a record of the answer: who/when/what. That is a small new
record on the task or PR (answer, by whom, at what time), written when the answer happens through the existing
paths. This spec does not build it; §6 asks whether it should ever be built. Until then those gates draw as
"rule only, not tracked".

## 3. How the stage graph is defined

The graph — nodes, edges, nesting, gates — is data, not layout code in the view:

1. **Built-in default (first).** Step 1 ships with the graph for the default eight-stage flow hard-coded as
   data in srv (stages in order, spec→build edge, the six gates of §1.3). Custom board stage sets override the
   node list; gates attach by stage id where one exists.
2. **From fleet as code (later).** A separate spec defines the whole fleet — agents, schedules, hosts and the
   workflow blueprint — as files, in an open format for describing a software factory (the Open Factory Spec).
   When that exists, the Factory flow graph is read from its blueprint section (with product-specific extensions
   where the open format has no field), so the picture and the rules cannot drift apart: change the blueprint,
   change the graph. Until then the built-in default is the definition, and the view must work fully without
   the fleet-as-code spec.

Either way the definition is versioned data with a stable shape: `{ nodes: [{id, label, stage?, parent?}],
edges: [{from, to, kind}], gates: [{id, label, who, rule, tracked}] }`.

## 4. Where it lives: the Factory pane

> **Changed 2026-12-23.** The pane shows the factory's flow and nothing about Kanban tasks: no stage strip, no task counts,
> ages or token figures, no gate counts or marks. A tile says its stage's name, a gate its name
> and rule, and a stage that a Drone automates still opens it. The Kanban keeps its own stage strip.
>
> Every factory has a Kanban board of its own, an ordinary board. The pane links to it by name, and so does the note after
> a factory is made. A board that was archived or deleted is said to be, and no other board is opened in its place.
>
> The pane shows factories only: a board with no factory record is not offered in its picker or drawn. With none saved it
> opens on the first factory, and with no factory at all it shows only what a factory is and the templates. Where this
> section says otherwise, this note is the rule.

**Placement (decided): a new pane named "Factory" is the home of the live graph** — the place to see the whole
factory. Step 2 ships it; step 1 (below) is a counted strip that needs no new pane yet. Step 3 adds per-node
status to the existing Drone canvas and links to it from here; it does not move the graph there.

### 4.1 How the Factory pane opens

Like every other built-in pane, three ways, all landing on the same pane type:

- **Pane menu / new-pane flow** — "Factory" joins the list of pane types a person can open, beside Kanban and
  Drone.
- **Command palette** — a "Factory flow" command opens it (and, typed like other destinations, appears while
  browsing as well as while searching).
- **Deep link** — `agentmux://factory` opens/focuses the Factory pane, registered in the deep-link registry
  (`frontend/app/deeplinks/`) the same way `agentmux://kanban/...` and `agentmux://drone` are. A link may carry
  the board (`agentmux://factory/board/<slug>`), matching the counts endpoint's per-board answer (§2.2).

### 4.2 Sections of the Factory pane

1. **Stage strip** — the counted pipeline of step 1 (§5.1), as the pane's header: every stage with its count
   and oldest wait, readable at a glance before the graph is even looked at.
2. **The graph** — the stage graph (§3): nodes in flow order with nesting, edges from spec→build dependencies,
   gates as diamonds with waiting counts (§1.3). The pane's main surface.
3. **Stage/gate detail** — selecting a node or gate shows its detail beside or below the graph: the rule text
   for gates, waiting counts by kind, and the action that follows through (§1.4: open the stage in the Kanban,
   open its Drone). Detail is a selection panel, not a modal.

### 4.3 The counted strip: Kanban, Factory pane, or both?

**Recommendation: both, from the same component and the same endpoint.** Step 1 ships the counted strip at the
top of the Kanban board — counts where the work already is, with no new pane to build first, so step 1 stays
the smallest useful slice. Step 2's Factory pane carries the same strip as its header (§4.2.1) above the graph.
One component, one counts endpoint, one stage computation: the two surfaces cannot disagree, and neither is a
second implementation to maintain. The Kanban strip stays after step 2 — it is the glanceable version; the
Factory pane is the whole picture.

### 4.4 Zoom and narrow panes

**Update 2026-12-23.** The Factory pane draws the flow as one straight line, top to bottom, at every width, with the same
component as the template view: stages as boxes, and each gate between them in that view's words ("Stops for you" or
"Check"). A gate, and a stage that a Drone runs, can be pressed for its detail. There is no layout engine and no zoom or
fit control of the graph's own; the pane's zoom applies. This replaces the gate diamonds of §4.2 and the Zoom bullet below.

- **Zoom.** The graph pans and zooms (wheel/pinch and on-screen fit/reset controls), with a fit-to-pane action
  that restores the whole graph. Zoom level is per-pane view state, remembered like other pane state; it never
  changes the data.
- **Narrow panes.** Below a narrow width the graph reflows instead of shrinking to unreadable: stages stack in
  flow order as a vertical pipeline, gates stay between their stages with labels intact, and counts remain
  visible on every node. The strip (§4.2.1) is narrow-safe by construction and always fully visible.
- **No modals.** Selecting a stage or gate opens its detail in the pane (§4.2.3) or follows through to the
  Kanban/Drone (§1.4). No dialog blocks the factory picture.
- **Responds at once.** Counts come from the small endpoint (§2.2) and update on `workqueue:changed`; the
  strip/graph paints from cached counts immediately and refreshes when the answer lands. It never waits on a
  whole-board fetch.
- **Read-only.** No node editing, no moving work, no answering gates from this view. A gate that a person can
  answer stays answered where it is answered today.

### 4.5 Future sections (not this round)

The Factory pane is designed so later sections can join it without reshaping the pane. Candidates, **future
only, not built in steps 1–3**: the fleet-as-code definition and its blueprint (§3.2) shown as the graph's
source; quota/account state; and the agent roster (seats) with what each holds. Naming them now only reserves
the pane as the factory's home; none is in scope here (§7).

## 5. The three steps — separate PRs, each useful alone

Each step is its own PR (from current `origin/main`, changeset, tests next to the change), and each ships value
without the next.

1. **Counted stage strip on the Kanban, plus the counts endpoint.**
   - srv: `kanban.stage-counts` (§2.2) with Rust tests (counts agree with `kanban.list` stage membership on a
     fixture board, including spec/build pairs and held tasks; answer stays small: no payload/result fields).
   - frontend: the strip above the board — stage nodes in flow order with count and oldest wait, click filters
     the board to that stage (§4.3: the same component becomes the Factory pane's header in step 2) — with
     vitest next to the Kanban views (strip renders counts from the endpoint, click filters, narrow width keeps
     counts visible, updates on `workqueue:changed` without a refetch of the whole board).
2. **The Factory pane: gate-aware live graph.**
   - A new built-in pane type (§4.1: pane menu, palette command, `agentmux://factory` deep link) carrying the
     counted strip as its header, the stage graph definition as data (§3, built-in default), and gates drawn
     as diamonds with waiting counts for the tracked gates and the rule-only label for the rest. Clicking a
     stage opens it in the Kanban; clicking a gate shows its rule and waiting items (§1.4, §4.2).
   - Tests: the pane opens all three ways (§4.1, incl. the deep-link registry entry); graph definition loads
     the default and a custom stage set; tracked-gate counts match PR roll-up fixtures (checks pending, review
     pending, in merge queue); rule-only gates render their label and rule text; zoom fit/reset and the
     narrow-pane reflow keep every count visible (component tests).
3. **Per-node status on the Drone canvas.**
   - The Drone backend already emits per-block run state (running, waiting, needs attention, loop iteration);
     the canvas frontend today keeps only a coarse run state and lists runs as text. This step draws that
     per-block state on the canvas nodes, and links a blueprint node to the Drone that automates it where one
     exists.
   - Tests: node status follows the run events (queued → running → waiting → done/failed), a block waiting on
     an Approval block reads as waiting-on-a-person, and an idle drone draws no stale status.

Step 2's graph switches to the fleet-as-code blueprint definition when that spec lands (§3) — a follow-up PR,
not part of step 2, so neither waits on the other.

## 6. Decisions for the operator

Each with a recommendation. Defaults below stand unless the operator says otherwise.

1. **Where the full graph lives (§4).** *Decided:* a new pane named "Factory" is its home (step 2). The counted
   strip shows on the Kanban from step 1 *and* as the Factory pane's header from step 2 — same component, same
   endpoint (§4.3) — rather than either surface alone. The Drone pane keeps step 3 only, linked from the
   Factory graph.
2. **What a node shows (§1.2).** *Recommend:* count + oldest wait on the node, median token tally in the
   node's detail. Reason: count and oldest wait are the "where is it piling up" signal; tokens are context,
   not flow.
3. **Rule-only gates (§1.3, §2.3).** *Recommend:* draw them labelled "rule only, not tracked" in steps 1–2;
   do not build answer records in this round. Reason: the label itself is the finding, and tracking answers is
   its own change to how those gates are answered — it should be decided on its own merits, later.
4. **Graph definition source (§3).** *Recommend:* built-in default data first, fleet-as-code blueprint second,
   behind the same shape. Reason: step 2 must not wait on the fleet-as-code spec, and the picture/rules
   anti-drift property is kept by having one definition either way.
5. **Freeze exception for step 1 (§5.1).** *Recommend:* ask only if the counted strip is wanted before the
   January beta; otherwise the whole feature waits. The strip is the smallest step and purely additive, but it
   is still new surface during the freeze.
6. **Agent dots from the live agent map (§1.1 optional).** *Recommend:* defer. "In progress" showing which
   agents hold its tasks is nice, but the counts endpoint is the critical path; add dots when the map feed is
   already being read by the Kanban pane.

## 7. Non-goals for this round

- Editing the graph or the blueprint from the app.
- An agent (foreman) that routes work between stages or judges transitions. AgentMux stages are advanced by
  people and agents through the task queue, and gates that matter are enforced where they are enforced today;
  nothing here weakens that.
- Automatic scoring of finished work, self-improvement proposals, and benchmark suites. Those need a scoring
  layer over ordinary runs that does not exist as a product yet; they are separate specs if ever.
- Modeling each task as a Drone run so the Drone canvas becomes the factory picture. A Drone is a deterministic
  executor; Kanban stages are agents and people working over days. Step 3 links the two where a Drone
  automates a stage; it does not fuse them.
- Dollar costs. Token counts only, as everywhere in the app today.
