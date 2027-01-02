# Spec: Atlas, a map of every agent across machines and tiers

**Status:** active. Approved by the operator on 2026-11-13; the build (#47548) ships v1 as this spec's section 6 says.

Task #47547 (build: #47548, after this). Owner: Camper (panes, layout, Swarm). Written 2026-11-13 from origin/main
32d862d3d.

## 1. What the operator asked for

In their words (2026-11-13): "we want to be able to see a graph of our systems. ... it is a map of all the agents across
the tiers with data about what they are doing. essentially a geographic look at things (as opposed to the swarm's list
based)". The name is decided: "atlas is good".

Fixed by those words: a pane; a graph laid out in space; every agent, across the tiers; each agent shows what it is doing;
the spatial counterpart of the Swarm's list. Everything else below is a recommendation to decide.

## 2. What the app already has (the survey)

Read from the code, with file paths in the notes at the end. The short version: **most of what a map needs is already in
the frontend for the Swarm; two things are missing (message flow, PR/branch) and three are cheap to add.**

| Need | Exists today | Where |
|---|---|---|
| Every local agent, state, status line, current tool, context size, spend today, last failure, seat | yes | `AgentTreeNode` (`swarm-model.ts`), block meta `agent:*` |
| Agents on other machines (LAN, and this machine's other channels) | yes, thinner: name, status, line, provider, seat | `RemoteAgent` (`swarm-remote.ts`), srv `swarm_remote.rs` |
| Machines | yes | `HostInfo`, `LanInstance` (hostname, os, version, channel, last seen) |
| Seat, area, and who it reports to | yes | `AgentSeat` (`lead`, remote leads as `Name@host`), meta `agent:seat` |
| Spawned workers and subagents | yes | `agent:worker_of`; `ActiveSubagent.parent_agent` |
| Runtime (host or container) | in srv, not shown | `RuntimeKind` |
| The relay's health | yes, status bar only | `ConnectivityStatus` |
| An agent's repo, branch, goal, recent files | in srv, not read by the frontend | `work_facts` (`Agents conversations`) |
| Account per remote agent | srv sends it, the frontend drops it | `agent_accounts` |
| Messages between agents, task hand-overs | **no**: no list, no history | gap |
| The review bot, CI, containers as systems | **no** | gap |
| A "cloud" tier | typed in the frontend, srv never sends it | gap |
| Graph layout or pan/zoom to reuse | pan and zoom yes (the Drone canvas); auto-layout no; no graph library in `package.json` | `drone-view.tsx` |

Scale: about 70 agents on one machine, most stopped. The Swarm folds stopped agents into one "Stopped agents" section; every
row is in the DOM (no virtualisation), which is fine at this size.

## 3. Proposal in one paragraph

Atlas is a pane, available from the "+" menu like any widget and to every user (its data is what the Swarm already
shows; a user with no seats just gets machines and agents, no lines). It draws **machines as regions and agents as nodes
inside them**, with **lines for "reports to"** (and dashed lines for "spawned"), so a leader on one machine and its
workers on another read as one picture. A node shows state at a glance; hover or click gives the card. It is **read-only
apart from the Swarm row's own actions** (focus or open the agent's pane, Start a stopped one). A second layout, **By
seat**, redraws the same nodes as an org chart; the machine becomes a colour on the node. Messages in flight and task
hand-overs are the first thing added after v1, because they need a new srv event.

## 4. Layout sketches

### 4.1 By machine (the default)

```
 Atlas                                   [By machine | By seat]   [fit] [+] [-]   filter: ____
 ┌───────────────────────────────────────────────┐   ┌─────────────────────────┐
 │ desk  (this computer)  0.60.26  stable       │   │ lab-1     Linux  0.60.26│
 │                                               │   │                         │
 │        (Lead-A)●────┐          (Lead-B)●────┐  │   │      (Eve)●           │
 │          │          │             │         │  │   │        │                │
 │       (Ann)◐    (Bo)●        (Cy)●     (Di)◐│   │  (Fay)●   (Gus)○  │
 │          :                                    │   │                         │
 │      (Ann-sub)·                            │   │  3 stopped ▸            │
 │                                               │   └─────────────────────────┘
 │   52 stopped ▸                                │   ┌─────────────────────────┐
 └───────────────────────────────────────────────┘   │ lab-2   macOS  0.60.26│
        (Lead-B ──────────── reports to ─────────────▶ (cross-machine lines     │
                                                      │  cross the gap)         │
                                                      └─────────────────────────┘
  ● working   ◐ waiting / blocked   ○ idle   ✕ error or signed out   · subagent
```

- A region per machine (this computer first, then LAN peers, then this computer's other channels).
- Inside a region, leaders are placed on top and the agents that report to them below; agents with no lead sit in a row at
  the bottom. A solid line is "reports to"; a line that leaves a region is a cross-machine lead (`Lead@host`).
- Stopped agents are not nodes: each region has a "N stopped ▸" chip that unfolds them into a compact list.

### 4.2 By seat

```
                        (Operator)
                 ┌─────────┴─────────┐
              (Lead-A)            (Lead-B)
        product leader       platform leader
         ┌───┬───┐            ┌──────┬───────┬──────┐
        Ann  Bo  Cy        Di     Eve    Fay    Gus ...
         d    d   d          d      l1     l1     l2        d = desk, l1 = lab-1, l2 = lab-2
```

The same nodes as an org chart by lead. The machine is a small badge and a tint. This is the view for "who is doing
what for whom"; By machine is the view for "what is each computer doing".

### 4.3 A node and its card

At rest: provider icon, name, a state dot, a seat badge, and a small ring when the context is nearly full. On hover or
click, a card: status line (the Swarm's own line), the current tool, context size, spend today, the held Kanban task
(local agents only), the last failure or sign-in state, the machine and runtime (host or container), and the Swarm's
actions (focus or open, Start).

## 5. Decisions for the operator

Each has a recommendation; "yes" to all of them is a complete answer.

1. **What are the tiers?** Both: machines and seats, as two layouts of the same data. *Recommend:* build **By machine
   first** and By seat in the same PR if it stays small (it reuses the nodes and the lines); the toggle is saved in the
   pane's meta. *Alternative:* By machine only for v1.
2. **What does a node show?** State at rest; the card on hover or click (section 4.3). PR and branch are **not** in v1
   (the frontend has no source; see 5.5). *Recommend:* as written.
3. **What are the lines?** v1: **reports to** (solid) and **spawned** (dashed). **Messages in flight** (animated pulses)
   and **task hand-overs** are v2: no message or hand-over history exists today, so v2 needs an srv event that says
   "A sent B a message at T" (ids only, never text). *Recommend:* v1 as written; file the srv event now so v2 follows.
4. **Do non-agent systems appear?** v1: **machines** (the regions) and **MuxBus** as one badge on the title bar, from
   `ConnectivityStatus` (the status bar already has this). The review bot, CI and containers as their own nodes are v2:
   they have no status in the frontend. *Recommend:* as written.
5. **Where does the data come from?** The Swarm's own store (`AgentTreeNode` and `RemoteAgent`); no second data path.
   Three small additions, all in the frontend: show the account that srv already sends for remote agents, read
   `work_facts` for PR and branch on the card (after v1), and show runtime kind. Nothing new in srv for v1. *Recommend:*
   as written.
6. **What can you do from the map?** Read-only plus the Swarm row's own actions (focus or open the pane, Start a stopped
   agent). **No message, stop or broadcast from the map in v1**: the Swarm has no single-agent stop or message either, and
   the fleet toolbar acts on a selection, which a map could add later (lasso, then the same Broadcast and Bulk stop).
   *Recommend:* as written.
7. **Scale and stopped agents.** Stopped agents fold into a per-machine chip (matches the Swarm). Layout is computed
   in the pane by our own small deterministic layout (regions in a row or grid, leaders above reports, no physics), so
   it does not move on every refresh. No graph library is added: `package.json` has none, the Drone canvas shows
   hand-rolled SVG with pan and zoom is enough, and 70-ish nodes need no virtualisation. *Recommend:* as written.

## 6. Plan (the build, #47548)

One PR, in this order, each behind the pane existing:

1. The `atlas` view: registration, "+" menu entry, pane header, empty states (no agents, no peers).
2. The data adapter: one function from the Swarm's tree and remote rows to `{regions, nodes, edges}` (pure, unit tested,
   including remote leads written `Name@host` and agents whose lead is missing or unknown).
3. The layout: deterministic, pure, tested (stable positions across refreshes, no overlap, 0, 1 and 70 agents).
4. The SVG render and pan, zoom and fit (the Drone canvas's anchored wheel zoom pattern), keyboard focus on nodes.
5. The card, the filter (the Swarm's `name:` and `work:` prefixes), and the layout toggle.
6. Look checks on macOS and Linux (visual), light and dark, the narrow-pane rule (works down to 280 px: the card becomes a
   sheet, the map scrolls and zooms).

Out of v1, filed as follow-ups: the message-flow event and pulses; PR and branch on the card; review bot, CI and
container nodes; lasso select to Broadcast or Bulk stop; the cloud tier (typed, never sent).

### 6.1 After v1: selecting on the map (#47554)

Built as decision 6 foresaw. The map selects into **the Swarm's own selection** (the pane's `SwarmViewModel`), and the
actions are the Swarm's own components, so nothing about reach, approval or reporting is decided twice:

- **Selecting.** A drag on the background still pans. With **Shift** held it draws a box, and the agents the box
  touches join the selection when it is let go (Escape drops it). **Select**, a toggle in the bar, swaps the two for
  a trackpad or a touch screen: a drag selects and Shift pans. A Shift, Ctrl or Cmd click on a node (any click with
  Select on) adds or removes that one agent. A box only adds; "Select none" clears.
- **What can be selected** is what the Swarm can tick: this instance's agents that have a pane, and the agents of
  other instances whose machine is not stale. A stopped agent is not a node and is not selected from the map.
- **Acting.** While anything is selected (or Select is on), a strip under the map holds the Swarm's Select all and
  count, **Stop** (with the Swarm's confirmation, which lists every agent and what it cannot reach), the Supervisor
  **Mode** menu, and the **Broadcast** composer; the per-agent result panel follows. It is under the map, not over
  it, so the map's top left stays where it is when the strip appears. An agent on a LAN peer gets a broadcast and
  cannot be stopped from here, exactly as in the Swarm.

### 6.2 After v1: messages and task hand-overs on the map (#47554)

Decision 3's second half, on the two srv events that were filed for it: `message-flow` (#7173) and `task-flow` (#7192).
Both carry ids, hosts and times only, so the map shows that something passed between two agents and never what.

- **A message** draws a line from its sender's node to its receiver's as srv handles it: the line draws itself in that
  direction, lands on a dot, stays about 12 seconds and fades. Its colour says what became of it: the accent for
  delivered, muted for held or queued for later, the warning colour for refused. A repeat between the same two
  agents draws the line again; a message and its answer bow to opposite sides, so both show.
- **One end off the map** (the other agent is stopped, filtered out, or not an agent of a machine listed, such as
  the review bot until it has a node): a ring round the end that is, which fades.
- **A task one agent hands another** (filed for, moved to or started on it) is a dotted line with the task's
  number, for five minutes; at most twelve show, the oldest going first. A task the operator filed, or one for
  anyone, has one end and draws nothing.
- **When the pane opens** it reads srv's recent lists (`GET /api/v1/message-flow`, `/api/v1/task-flow`), so the last
  seconds of messages and the last minutes of hand-overs are already there.
- **Which node an end is.** srv names an end by the name messages reach the agent by and, when it knows it, its
  host. This instance's agents carry that name in their pane (it differs from the display name for a renamed
  agent); another instance's agent is matched by its name on its machine. An end that matches no node, or two, is
  not drawn: no line rather than a wrong one.
- **Lines run behind the nodes, and show through them.** A line between two agents that are not neighbours is
  drawn behind the nodes in between, so a card keeps its opaque face and its name stays readable; its ends show at
  the two nodes' edges. A faint copy of the line (the stroke only, with no number or end) is also drawn over the
  nodes, at 0.4 of the line's own 0.9, so about 36% of its strength, and that is the strength the look checks
  judged: a line that runs behind a card shows through it as a dim stroke and can be followed from one end to the
  other in a big fleet (the Linux look check on PR 8038, 49 agents). It does cross a name faintly; the name stays
  readable. A line between two agents of one row with another card between them arcs over the row instead, from the
  top of one card to the top of the other: its answer arcs higher, and each further line higher again, but never
  more than half the room above the row (so in a dense grid it stays clear of the cards over it).
- **A task's number** sits on a chip in its line's own colour, its text in the background's colour (a small number
  in the line's colour alone is dim on the dark theme), on the stretch of the line nearest the middle that no node
  covers. It keeps 12 px clear of the lines between other pairs of nodes and of the lines of reports-to, so on a
  crossing it is not read as another line's (the macOS look check on PR 8038), and clear of the numbers placed
  before it. Where no stretch is clear (a diagonal across a dense grid), the number goes just under or just over
  the node the line lands on, at the corner it lands on. Two tasks handed to one agent land on the same corner, so
  the second number takes the other side of the node, and a third goes a number's width along the node's edge. A
  task and one handed back between two agents close together bow apart by less than a number's width, so the
  second number goes next to the first.
- **Motion.** With the Animations setting on Off, a line appears whole and goes after its time; nothing travels.
  The operating system's own "reduce motion" preference alone does not change it, as everywhere in the app
  (the motion policy's 2026-10-15 decision).

### 6.3 After v1: more on the card (#47553)

Decision 5's three additions. Each is a row on the card that shows only when its fact is known; the node at rest
does not change.

- **Runtime.** Host or container, with the badge the agent pane uses, for this instance's agents (from the pane's
  own meta). Another instance's agents say nothing about it yet; that comes with the container status work
  (#47595).
- **Account**, for an agent of another machine. Its machine reports the account as an id every machine agrees on
  (a provider and a hash, never an email). srv now adds this computer's own label for it when the same account is
  signed in here (`swarm.other-instances`, `account_label`), so the row reads "Work"; otherwise it reads "Not
  signed in on this computer". Under it, the other agents on the map that run on the same account, since they
  use up the same quota. Nothing about an account leaves the machine that did not already.
- **Branch.** The repository and branch of the agent's clone, from srv's work facts (`GET /api/v1/work-facts`),
  else the branch its newest held task was filed with.
- **Tasks.** The Kanban tasks of the agent: those it holds (claimed, waiting on a question, or in review), newest first,
  then those waiting for it to take them, in the order srv hands them out. The card lists the first six and says how
  many more there are. Each task is a line with its number and title (a title is cut after two lines, and the whole
  of it is its hover label: the Linux look check had one title fill four lines of the card), a mark that says
  whether the agent holds it, and its pull request as a button that opens it.

Branch is this instance's fact, so it shows for its own agents only, read while a card is open: the work facts once
and then every 20 seconds.

#### The tasks on the node (#48661)

The same tasks are on the node itself, under its name and state, so the map can be read without opening a card:

- **A line each**, up to three: a mark in the board's colour of the column the task sits in (a ring, not a dot, for one
  that waits for the agent), the task as `#num title` cut with an ellipsis, with the whole of it as its hover label,
  and its pull request, when it has one, as a second link beside it. With more than three the last line says
  "+N more"; a click on it is a click on the node, which opens the card with the list. A node with no task has no row
  and keeps the height every node has.
- **Links.** The task opens its card on the Kanban (the same way a task link in a message does); the pull request
  opens the page. A click on either neither opens the node's card nor selects the node. A press on a node is not on the
  map's background, so it starts no pan and no selection box, and a link inside it inherits the map's
  `user-select: none`, so a press on one starts no text selection and the window's selection guard
  (pane-select.ts) has nothing to confine. Enter and Space on a link are the link's.
- **Taller nodes.** A node with tasks is `nodeHeight(lines)` tall (atlas-layout.ts: the usual height, a gap, 14 px a
  line and a little under the last); a row of the layout is as tall as its tallest node, and a level starts a gap under the level above it. With no
  task the layout is the same, to the pixel, as before. The lines from a lead, the messages and the rings follow each
  node's own height.
- **When the map is small.** A node lists its tasks from a scale of 0.8, where its 10 px lines are 8 px and a number
  and the start of a title still read. The fitted view lists them when the fitted map with the lines is at that scale or
  more; a busy map fits smaller, and there each node says how many tasks it has (a small count in its name line) and
  keeps its usual height. Zooming in to 0.8 or more lists them, as the gaps close up past the fitted view
  (§6.6): the layout is formed again at that scale and the zoom keeps the node under the pointer.
- **Whose.** This instance's own agents list the tasks of this instance's board, read while the map is open (the Kanban's
  own model: its change event and a 15 s poll). An agent on another of the person's own computers on the network lists the
  tasks of that computer's board:
  - **What is read.** srv asks the other computer (`tasks.by_agent`, a signed read) and hands the app what it said
    (`GET /api/v1/peer-tasks`, the app's own windows only). For each agent: the first six tasks in the order a node lists
    them (number, title, column, held or waiting, pull request) and how many there are; never a payload, a note or a
    result. A node lists three of them and the card six, as for a local agent.
  - **Whom it trusts.** The same as the board read the Tasks tool has (`tasks.list`): the asking computer must be an
    install approved there, and the board one the asking agent may see. An install that is not trusted here is not asked
    either, so another person's paired computer neither gives nor gets tasks this way.
  - **When.** Only while the map is on screen and shows an agent of another computer: every 15 s, and again after a second
    while an answer is on its way. srv never waits for a computer before it answers the app; each one is asked on its own
    and gets 4 s, so a slow one delays neither the map nor the others. The map's reads leave no audit row, as a read of the
    Audit does not: there would be one every few seconds. An agent that asks for the tasks itself leaves its row on its
    own computer, as for any read of a board.
  - **What is current.** An answer counts for 45 s and is kept in memory only. A computer that refuses, or is too old to
    know the question, shows nothing at once and is left alone for five minutes, or until it runs another version. One
    that could not check who asks (it has just started, say) is asked again within seconds, three times in a row and then
    after five minutes like one that refused, and its last answer stays while it is current. One that is off shows nothing once its last answer is 45 s old or it is itself shown as not seen lately. Nothing old is
    shown as current.
  - **What it says when it can't.** A computer of the person's own that has no current answer says why in its own note,
    beside its name in the hosts' key, on the map and on its agents' cards: "tasks not shown: it isn't answering", "update
    AgentMux on it", "it refused" or "its clock and this computer's differ"; and "this computer couldn't ask it" when the question was never sent (no agent runs
    here to ask in the name of, say), so a fault here is not put down to the other one. One that is not an install
    approved here is not asked, and nothing is said of it.
  - **Links.** Such a task is text, not a link: its number names nothing on this board, or another task. A click on it is
    a click on the node. Its pull request is a link as ever.
  - **Not covered.** A computer known only through the cloud, and this computer's other channels: their agents list
    nothing. The first needs a read over the relay, which there is none of.
- **Tests.** The choice and order of tasks (atlas-work.test.ts), the heights in the layout (atlas-layout.test.ts),
  the rule for when to list (atlas-node-tasks.test.ts), the nodes through the component, including that a click on a
  link opens neither the card nor a pan or a selection box (atlas-view.render.test.tsx), and the sizes in a real
  browser at two pane zooms (atlas-node-tasks.layout.test.ts). For the other computers: what is sent and to whom, and
  when an answer stops counting (`peer_tasks_tests.rs`), and when the app asks (atlas-peer-tasks.test.ts).

### 6.4 After v1: containers, the review bot, CI and the cloud tier (#47607)

> **Removed 2026-11-21 (#48343): the review bot and CI nodes, the "Pull requests" region and every line to or from them.**
> The map is agents and what passes between them; a bot and a service drew many connector lines across the background
> and said little about an agent. What the nodes showed (a pull request's review and checks) is better as an attribute
> of an agent's node or card, which is its own small task. The two bullets below that describe them ("The review bot
> and CI", "A review, and a pull request's checks") and the By seat row and gap that held them (§6.5) describe what was
> removed. srv still publishes the review, checks and merge events; the map no longer listens to them or reads
> `GET /api/v1/pr-flow`.

Decision 4's second half and the cloud tier, on the data three srv builds added: this machine's agent containers
(`SPEC_CONTAINER_STATUS_IN_THE_FRONTEND_2026_11_14.md`), the review, checks and merge events
(`SPEC_REVIEW_AND_CHECKS_FLOW_EVENTS_2026_11_14.md`) and the account's other machines
(`SPEC_SWARM_CLOUD_TIER_2026_11_14.md`). All three carry names, numbers, states and times only.

- **A container agent** has a dashed frame round its node and a box after its name, on this machine and on any
  other that says where its agents run. For this machine's agents the frame is in the colour of the container's
  state (muted while it runs, the accent while it starts, the warning colour when it has stopped under a running
  agent), and the card names the container, its state and since when, and its image.
- **A container no agent uses** (srv lists it as an orphan) is a node of its own in this machine's region, dashed,
  after the agents: its card says its state and image. It is not an agent, so no box selects it, and with a filter
  on it is not drawn.
- **The container runtime not running** is said after this machine's badge, when the machine uses containers at
  all (an agent of it runs in one, or one is listed).
- **The review bot and CI** are two pill-shaped nodes in a region of their own, "Pull requests", on a row of its
  own under the machines; in the By seat layout they stand in a row of their own under the agents. Beside the
  agents, in their row, every line to an agent ran along that row behind the nodes between, and none could be
  followed (the first look check); from under them a line crosses open map. Of several lines from one of them to
  the same agent (two pull requests of one agent), each bows further out than the one before. A line's label
  keeps inside the map, off a region's title and bottom line, and clear of the frame round a container agent as
  it does of a node. Neither is drawn until a notice has
  come, so a machine with no review bot has a map of agents only. Each node's second line is what needs attention
  ("2 need changes", "1 failing"), else when the last notice came, else that cloud messages are paused (MuxBus needs
  a sign-in, or has been out of reach for longer than the status bar stays quiet about). Its card lists the pull
  requests it has a line for, newest first: the number, what became of it, whose it is, and when.
- **A review, and a pull request's checks,** draw a dashed line from the node to the agent whose pull request it
  is, with the number ("#64"; "#64 Codex" or "#64 person" when the bot was not the reviewer): green for approved or
  passing, the warning colour for changes requested or failing, muted for anything else, a state this build does
  not know included. The newest review and the newest checks of a pull request replace the ones before. A line is
  bright for five minutes and then stays dim for as long as the pull request is open: its merge takes its lines
  away, and one this machine never hears the end of goes after two hours. At most twelve of each kind show. The
  agent is always one of this instance's own (srv reports the notices it delivered), so a line never lands on an
  agent of another machine that has the same name; with that agent stopped or filtered out, no line is drawn.
- **The cloud tier** needed no new drawing: srv now sends the account's other machines as hosts of the Swarm's
  third tier, so they are regions after the LAN's, with the badge "cloud" and a cloud mark, and no surface of their
  own (an outline). Their rows are thin: a state and a line, no seat, provider or account. They can be ticked as in
  the Swarm, whose confirmation says what a broadcast or a stop cannot reach. When srv's last read of them failed,
  the map says so in its bottom left corner.

### 6.5 After v1: the map fills its pane (#47702)

**The problem (the operator, 2026-11-15, 0.60.28).** In a tall narrow pane (about 640 by 1,700 px) the whole map sat in the top quarter as a wide, short strip with cards too small to read. The cause is in `atlas-layout.ts`: machines wrap into rows at a fixed `ROW_MAX_W` of 1,400 px whatever the pane is, and the agents with no lead stand in a grid of a fixed five columns. The fitted view then scales that strip down to the pane's width, and the height is left empty.

**What is measured.** For a layout and a pane, the fit scale `k = min(paneW / contentW, paneH / contentH)`. At a fixed card size the share of the pane the content covers is `k² x content area / pane area`, so for one packing a bigger `k` is both a larger card and more of the pane covered. The other two measures: how stable the picture is when one agent is added or changes state, and how the lead and message lines read.

**What the literature offers, and what it means for a map of five to eight machines holding about 35 agents.**

| Approach | What it gives | Why it is or isn't the answer here |
|---|---|---|
| Aspect-ratio-aware layered layout: [ELK](https://eclipse.dev/elk/reference/options/org-eclipse-elk-aspectRatio.html) `org.eclipse.elk.aspectRatio` (the desired width divided by height, set on the parent), [dagre](https://github.com/dagrejs/dagre) | Layered graph drawing for the lead lines; ELK can steer a drawing toward a target ratio, dagre has no such option (rank direction and separations only) | Our lead lines are trees of at most three levels inside one machine. A layered engine would re-route everything on any change, and ELK is a large dependency (a worker and about a megabyte; not measured here) for something three small steps do. Not chosen. |
| Rectangle packing: [ELK rectpacking](https://eclipse.dev/elk/reference/algorithms/org-eclipse-elk-rectpacking.html) (keeps the given box order, approximates a width, places boxes in rows, compacts; options `widthApproximation.targetWidth` and `aspectRatio`) | Packs unconnected boxes toward a target aspect ratio | The right shape of answer for the machines (unconnected boxes in a fixed order). The idea is taken, the library is not: row packing with a searched width is about thirty lines. |
| Squarified [treemaps](https://vanwijk.win.tue.nl/stm.pdf) (Bruls, Huizing, van Wijk 2000) | Fills a rectangle exactly, with near-square children | It fills by stretching boxes; for cards of a fixed size that means empty space inside each box instead of outside. The nodes are not areas. Not chosen; it would be the tool if a machine's box ever sized by agent count. |
| Strip and skyline packing; the "fit view" of flow editors ([React Flow `fitView`](https://reactflow.dev/api-reference/types/fit-view-options)) | Shelf (row) packing with a width choice; fit view is "scale and centre the bounding box, with a minimum zoom" | What is built: shelf packing of the machine boxes, then a fit. The first build stopped that fit at a readable card size; it no longer does. |
| Compact tree layouts: Reingold and Tilford, and the non-layered [tidy tree](https://onlinelibrary.wiley.com/doi/10.1002/spe.2213) of van der Ploeg (2014); radial and balloon layouts | Tight trees, a parent centred over its reports, linear time | `layoutRegion` already is a Reingold-Tilford style tree (a lead centred over its reports). Radial and balloon layouts fill a disc, which a rectangular pane does not, and they turn labels. The first build kept it; a wide lead made the map far wider than the pane, so reports now wrap (below). |
| Wrapping a wide level into rows | A level of 12 reports needs no 12 columns | Used for every lead's reports and for the agents with no lead (below). |
| Force and constraint layouts with a bounding box (d3-force with a box force, [cola](https://ialab.it.monash.edu/webcola/)) | Fill any box and find good aspect ratios | Not stable: one agent changing state can move many nodes, and the map must not jump. Rejected. |

> **Changed 2026-12-23: the choice below replaces the first one.** The first build packed the machine boxes in rows, left
> each lead's tree as wide as its reports made it, and stopped the fit at a scale of 0.6, so a map that needed less ran out
> of the pane. A later engine improved the picture in a worker and could answer too late. A lead whose reports lead others
> never wrapped, so one such lead made the map several times wider than any pane. All of that is gone.

**The choice: one grid of columns, every lead's reports wrap, and the whole map is always in the pane.**

1. **The rule that comes first.** The fitted view shows every node, whatever the pane's shape. There is no smallest scale
   at which it stops and leaves the rest to panning. This is so when the pane opens, when agents come or go, when the pane
   is resized, and after Refit.
2. **The layout.** Every card stands on one grid of columns. A lead stands above its reports. The reports fill the columns
   under it, row after row, each with its own reports under it as one block, so any lead can be as narrow as the pane
   needs. A block goes to the highest free place, the leftmost of them. Under a
   report that has its own reports the gap is clearly larger (28 px, not 16), so the next card is not taken for one of theirs. The agents with no lead and no reports come last.
   By machine, the agents of one host are one block, and the hosts are packed the same way.
3. **The search.** `fitMap` tries how many columns the map, a tree and a lead inside a tree may take, and keeps the
   picture with the largest cards; of two as large, the one with fewer wrapped reports. With more
   than 60 cards, and again with more than 120, fewer combinations are tried: by the count, never by a clock, so the same
   agents give the same picture on every computer. It is made in the page, in the
   same step as the change that asked for it: there is no worker and no later answer.
4. **When whole cards would be too small to read** (a scale under `MIN_READABLE_K`, 0.72, where a name is under
   8 px), what the cards say gives way
   before the map does, in this order: first the area, the host and the icon go, and the cards are 26 px high with the
   state and the name in letters as large as fit (`COMPACT_H`); then, when that still fits under 0.5, the gaps close to
   `MIN_SPREAD`. The host's ring and the tooltip still say what the card no longer does, and zooming in to a readable
   scale brings the words back.
5. **Stability.** The same agents and pane give the same picture. While agents come and go in one pane, the picture on
   show is kept, with each card in its column, for as long as its cards are within 7% of the largest they could be for the
   agents there are now; past that the best picture takes its place. The cards move to new places over about a quarter of a second (at once with reduced
   motion). A change of state or of a line moves nothing.
6. **A hand on the map comes first.** While the person drags, wheels or draws a selection, nothing moves: agents that came
   meanwhile are placed when the hand rests. In a view the person has panned or zoomed, the card nearest the pane's middle
   stays where it is when others come or go, and the others glide to their places as in the fitted view. Refit or a change of layout takes the fitted view back.
   A drag writes one style of one element, at most once a frame, and makes no card, line or layout work anything out again.
   While it lasts the map is a graphics layer of its own, so a step moves its picture instead of painting every card.
   The letters are the same before, during and after it, for two reasons. The map stands on whole pixels of the screen at all
   times (`onWholePixels`), and the layer (`.atlas-pan`) carries only where the map is: its scale is on the element inside
   (`.atlas-world`), so the browser draws the layer at the size it is shown.
   Nor does a drag change what the cards say: whole cards and task lines come back when the person zooms in past the fitted
   map, not when they only move it.
7. **The first paint is already fitted.** The pane is measured before the first draw and the layout is made for it. The
   size it is formed for is rounded to 16 px, and a resize is debounced (150 ms). The notes at the map's bottom keep a
   strip of their own, so none lies on a card.
8. **Refit** measures the pane again, forgets the picture it kept, lays the map out anew and shows all of it. It is the
   only such button: one that only took the fitted view back did nearly the same, and is gone.

**A small pane.** Under 420 px of width or 360 of height the rows over the map give way first (`atlas-fold.ts`): the bar is
one short row, the search is a magnifier that opens it, By machine and By seat are two icons, and the key to the hosts is
behind a button that says how many there are, and whether one of them needs a look. The two rows took 124 px of a narrow
pane; the folded one takes about 30. A small pane that is also zoomed has fewer pixels still: under 236 the bar's gaps close
and the hosts' button says only the number (or shows only its warning), so it stays one row down to 173 px, a 260 px pane at
150%. The button's name and tip say the rest. The controls are the same elements folded or not, so the one with the focus keeps it
and each keeps its name for a screen reader. A search that has text, or the focus, is never folded away.

**What it does not do.** With very many agents in a very small pane the names are no longer readable: the map is still
whole, and zooming in reads it.

**Checks.** For a wide, a tall, a small and a full pane, in both layouts, with a fleet of about 50 agents where one lead has
25 reports: every node is in the pane, no two overlap, and the map (its margin included) covers at least 75% of the
pane's area, unless the cards are already at their largest scale (1.5). The same after a zoom, a pan and a resize
followed by Refit, and while agents start and stop.

### 6.6 After v1: tighter boxes, and gaps that close when zoomed in (#47814)

**The problem (the operator, 2026-11-16).** The boxes had more room inside them than their words need, and zooming in made the gaps between them grow with the cards, so a zoomed map showed few of them.

**Tighter boxes.** An agent's box is 140 by 36 px (it was 48 high): its two lines are about 27 px, and the rest was empty. Its side padding is 4 px (it was 8). A machine's box keeps 10 px between its edge and its agents (it was 16), and its first row starts 40 px under its top edge, right under the title strip (it was 56): room for a container's frame, which reaches 7 px out of its node, and little more. A machine whose agents are all in a lead's tree ends 10 px under its lowest box, as one with a grid under the trees does (it kept the 40 px gap meant for that grid, empty). The gaps between boxes in the fitted view are as they were.

**Gaps that close.** The map is one picture scaled by the zoom, so every gap grew with the cards. Past the fitted view's scale, every gap now keeps the size it has on screen in the fitted view: at scale `k` each is `fitK / k` of its full size (`gapSpread` in `atlas-viewport.ts`, `gapsAt` in `atlas-layout.ts`), where `fitK` is the scale of the last fit. That is one share for all of them (`Gaps`): between two nodes of a row (14 px), between a lead's row and its reports' (40), between the rows a lead's reports are wrapped into (16), between a machine box's edge and its agents (10), between two machine boxes (28), and over the review bot and CI in By seat (72). A container's dashed frame reaches out of its node by the same share of its 7 px, so two containers side by side never touch. No gap closes under 0.4 of its full size (`MIN_SPREAD`): a line and a frame still fit in it. The cards, a machine box's title strip and its folded chip keep their size.

- **Nothing rearranges.** The picture is the one chosen for the pane at the full gaps (6.5), rebuilt with the smaller ones: the same columns for the agents with no lead, the same wrap of a lead's reports, and the rows of machine boxes break where they broke at the full gaps (the boxes are narrower now, so a width could not say where). No card moves to another row or column, and no machine box to another row.
- **A zoom keeps its place.** The layout is a new one at each scale, so a wheel zoom keeps the node nearest the pointer where it was in the pane, and a zoom button centres the map at the size it has after the step.
- **The fitted view is unchanged**: it has the full gaps (or the closed ones of a map too small to read, 6.5), so the scale it is fitted at does not depend on itself. Zooming out past it changes nothing either.
- A wrapped report's line runs along the middle of the gap under its lead's row and of the gap beside its column, whatever those gaps now are (`AtlasLayout.gaps`).

**Checks.** At half the gaps, in a tall, a square and a wide pane and both layouts: every node keeps its row and its place in it, every machine box its row, the map is no wider and no taller, and no node stands on another or outside its box. The share's floor. A wheel zoom keeps the node under the pointer in place while the gaps around it close; a zoom button's step leaves the map centred.

### 6.8 After v1: a host is an attribute of a node, not a box (#48370)

> **Changed 2026-11-22 (#48370): no box, title or fold chip per machine.** §3, §4.1, §4.3, §6.4 (the machine's region and the
> orphan container "in its region"), §6.5 (the machine boxes the layout packs) and §6.6 (tighter boxes) describe the
> boxes this replaces. What they say of the layout (the order, the columns, the gaps that close, the By seat picture) still
> holds; the box round each host does not exist.

**The requirement.** The Atlas draws no box for a host. Each node says its host as an attribute of the node, and wears
one more border, outside its own, in a colour that belongs to its host.

**What replaced the box.**

- **The host in words** on every node (an agent's and a container's), at the right of its name line, muted, cut with an
  ellipsis before the name is; in the node's tooltip (`..., on alpha`) and in its accessible name (`Ann, Idle, on alpha`).
  The card says "Host" with how the machine was found (this machine, LAN, cloud), its platform and any channel.
- **The ring**: a second border outside the node's own and a container agent's frame, with a gap of 2 px (a seventh of the
  gap between two nodes) and 2 px wide, never less than 1 px; both close in with the gaps as the map is zoomed in, so two
  neighbours' rings never meet. A container agent's ring stands outside its dashed frame, which would put its 2 px edge half
  a gap out and make two container neighbours' rings touch; its ring is 1 px wide, which leaves 2 px between them (`containerRing`, #48375). The node's own border (its state on the left), its selection and its focus ring (drawn inside the node's border) keep their
  meaning beside it. With **one host** there is nothing to tell apart: no ring, no legend, the label stays (chosen).
- **The colour of a host** is stable: a hash of the host's name (the computer's, so a machine's other channels share it),
  never the order hosts arrived in, so it is the same after a restart and on every computer that sees the same hosts.
  Hosts that hash to one slot are settled in the order of their names. Three hues (magenta, cyan and a violet between
  magenta and blue) that no state, line or the selection uses (working is red, waiting and selected are blue, idle is
  green, a limit is yellow or orange, a held line is grey), taken from the theme's terminal colours so they follow every
  theme, light and dark. With more hosts than hues the ring is **dashed**, then **dotted**, for nine rings in all; past
  nine hosts a ring is reused (chosen) and the label is what tells the two apart. The legend says which hosts share one.
- **A host with no name yet** (this computer before its name is known) is its own host, in the placeholder's name. This
  computer, a LAN host, a cloud host and a container agent (the host it runs on, not the container) are hosts the same way.
- **The legend**: a row under the bar, only with more than one host: each host's ring beside its name and how its machines
  were found, and what is wrong with a machine itself (its report is old, its container runtime is not running). With
  one host there is no legend, and that is said in the map's bottom left corner, by the host's name; with more it is
  said once, in the legend, so no line of it lies over the nodes.
- **The stopped agents**: one "N stopped" chip in that corner for the whole map, listing them with their host, to Open or
  Start (it was a chip in each box); in both layouts.
- **The layout**: the nodes of a host still stand together, as a group nothing draws; the groups are packed as the boxes
  were (the order, the wrapped rows, the gap between two). The title strip, the box's padding and least width, and the
  strip a label kept off are gone; the map keeps a margin of one gap round it, for a frame and a ring at its edge. A
  host with only stopped agents takes no room. By seat is unchanged, with the ring in the place of its tint.
- **Lines**: they no longer bend round a box; a line that passes behind a card still shows through it (§6.4's faint copy).

**Colour-vision differences.** The three hues are told apart by the dash as well as by colour, and the host's name is on
every node, so the colour is never the only cue. The pairing was not measured with a simulator.

### 6.9 After v1: framed computers, and links between them on demand (#53677)

The look of the new Kanban, on the map. It replaces §6.8's rings; a host's colour and line (§6.8) stay what they were.

- **A section per computer** (By machine), or per lead that has no lead of its own (By seat): an outline, and a strip with
  the name, the system and version where they are known, and how many need the person, are stuck, work or are idle. A computer's
  trouble is a mark on its strip, in words where there is room and in the strip's tooltip always; a
  computer with nothing drawn has no section, so its trouble is in the map's bottom left corner. There is no legend By machine.
- **A card** says its state as a shape, as a word (an idle agent says none, and a long name leaves it out whole) and as the colour of its edge. "Needs you" has the
  Kanban's colour for it (`--attention-color`). "Working" is in the quiet text colour: it is no alarm.
- **Lines** have right angles, and at rest stay inside a section. Two leads' lines down one column take a side each. A report whose lead is in another one says so ("↑ Rowan", a
  button that goes to it; its name alone when the lead is not on the map, or two there have its name), and the lead says how many it has elsewhere
  ("↓ 5 elsewhere", a line of its own on the card).
- **One agent's links** show while it is pointed at (after 120 ms), focused with the keyboard, or selected: its lines, those to
  other computers among them, in the gaps between sections and cards (`atlas-cross-route.ts`), the one from its lead apart from those to its reports, and the rest steps back. A card that
  needs the person steps back less. The route is worked out only then. Compact cards say neither half in words; their lines show.
- **A small map** opens its gaps, up to twice, to take the pane's room. Its cards grow no further than before.
- The frames, strips and cards are the Kanban's styles (`element/ui/_color-section.scss`);
  `themes/atlas-look-contrast.test.ts` measures the words, marks and lines on every theme.

## 7. Risks and notes

- **"Steward" is not a stored seat role** (`ROLES` is leader, worker, specialist, platform_tester, analyst, super), so a
  steward draws as a worker until a seat role is added. Not an Atlas problem; worth knowing when the By seat layout shows.
- **Remote rows are thinner** than local ones and go stale after 60 s (hidden after 10 min): a stale node is drawn muted
  with its age, the way the Swarm does.
- **Motion:** nodes do not glide on refresh unless animations are on; the pane uses the existing motion tokens and the
  reduced-motion setting.
- **Container agents and every user:** the pane only reads what the Swarm already reads, so it works for container agents
  and for users with no seats, no peers and one machine (one region, no lines).
- **The survey came from a read-only pass over the code** (file references below); the first thing the build does is
  re-read each of those so the adapter is written against the real types.

## 8. Where each fact lives (for the build)

- Local card data: `frontend/app/view/swarm/swarm-model.ts` (`AgentTreeNode`, `buildTree`), `swarm-agent-card.tsx`,
  `swarm-display-status.ts`, `frontend/app/store/swarm-line.ts`, meta `agent:context`, `agent:seat`, `agent:spend_today`,
  `agent:last_failure`.
- Remote: `swarm-remote.ts` (`RemoteAgent`), `crates/srv/src/backend/swarm_remote.rs`, `frontend/types/rpc/LanInstance.ts`.
- Seats and leads: `crates/srv/src/backend/agent_seat.rs`, `crates/srv/src/registry/def_schema.rs` (`AgentSeat`),
  `frontend/types/rpc/SeatSummary.ts`, `swarm-seats.tsx`, `swarm-seat-groups.ts`.
- Spawn: `frontend/app/agent-model/subagent-types.ts` (`ActiveSubagent`), `agent:worker_of`.
- Machines and relay: `frontend/app/statusbar/host-popover-state.ts`, `lan-peer.ts`, `frontend/app/store/connectivity.ts`.
- Work facts: `crates/srv/src/backend/work_facts/mod.rs`.
- Pan and zoom: `frontend/app/view/drone/drone-view.tsx` (`zoomByCenter`, `fitView`), `drone-model.ts`.
- Stopped-agent folding and order: `swarm-stopped-agents.tsx`, `swarm-agent-list.tsx`, `swarm-order.ts`.

Agent: Camper@narko
