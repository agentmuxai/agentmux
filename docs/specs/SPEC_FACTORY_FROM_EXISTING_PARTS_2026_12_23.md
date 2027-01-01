# Spec: a Factory built from the Kanban and the Drone, that works like the Drone

**Status:** active. Approved 2026-12-30; the pane already offers factories only, links to each board and asks before it runs (PR #11507 and earlier). §1 to §4 and §8 are built; §5 is decided and not built.
Companion specs: `SPEC_FACTORY_FLOW_LIVE_GRAPH_2026_12_19.md` (pane and graph) and
`SPEC_FACTORY_MUXAPI_TEMPLATES_AND_FIRST_RUN_2026_12_20.md` (templates, ledger, gates as data). Where they disagree with this
one about how a person uses the pane, this one wins.

## 0. Requirement

1. Every factory has a Kanban board of its own: an ordinary board like any other. The factory links to it.
2. The Factory pane holds no Kanban: nothing in it moves, holds or edits a task.
3. The Factory **works like the Drone**: a person who knows one pane knows the other.
4. The pane has two tabs, as the Drone has: **Factories** and **Work**.

A factory is built from parts that already exist, the Kanban for tasks and the Drone for graphs and runs. When a factory
needs something a part lacks, it is added to that part. A piece of work is a task on the factory's board and nothing else:
there is no "factory run", no run table and no second copy of any work. The one thing saved for the pane is when each task
was in which step (§4), which no existing record holds.

## 1. Factories

The pane opens on the cards: **My factories** (filter, and sort by last used or name), then **Templates** with a picture
each, and Blank. A template shows its flow and asks before anything is made. With no factory, two sentences say what one is.

One factory's page has a bar (All factories, the name, **Run**, **Save**, the board link) and three tabs:

| Tab | Shows | Changes |
|---|---|---|
| Steps | The line of steps and checks, each step with the seat that works it | Click a step: who works on it, and the most tasks at once. Click a check: who lets work past it (you, an agent, or counted automatically where the Kanban can count it), which agent, and whether to ask again when the work changes |
| When to run | The drones that add work to the board, with their triggers on or off | "Add when to run" makes a drone whose trigger files a task on the board. Nothing runs until it is saved |
| History | The factory's ledger | Undo |

The steps and checks are read with `factory.export` and saved with `factory.change`, as one change set that History can
undo. A board that was not made as a factory has nothing to change and says so. Steps are named and ordered in the board's
stage editor, so there is one editor for them.

**Run** asks one free agent to make an agent for each empty seat and to start the waiting work. It asks before it sends,
because it can start several agents. With no agent free it offers to open one.

## 2. Work

A row is one task on a factory's board, from filing to done. The tab reads it; it keeps nothing and changes nothing. It is
not called "Runs": a factory is always running, and what moves through it is work.

Filters: factory, asked by (you, agents, automatic), result, and a time range (24 hours, 7 days, 30 days, all). A row
opens to its gates and its time in each step, with "Open task" and "Open factory". Drone's **Runs** stays what it is, one
execution of a graph.

## 3. Timeline

The Work tab switches between **List** and **Timeline**. Timeline is one row for each task that has started: time across, a
part for each step in that step's colour, stripes where it waited for a person, and a line for now. It draws what happened
and what runs, never what comes. Tasks not started yet are counted under it and listed only in List. The same bar, with
each part written out, is in a task's details on the Kanban and on the Work tab.

Each step name among the factories has its own colour, up to eleven, with the steps that have run first; the colour of
waiting is never used for a step. Past eleven they repeat, and the legend's names and the emoji in the bar tell them apart.

## 4. The saved steps

A card's step is worked out when it is read, and the task's history does not name it and is trimmed 30 days after the task
ends. So each change of step, holder or "waits for a person" is saved as one row for the task, on every board:

- written by the Kanban's 30-second loop for the tasks that changed, and by a read before it answers;
- a task from before this is rebuilt from what its history still holds, a few hundred a loop, and marked as rebuilt;
- kept until the task is deleted;
- returned by `kanban.task`, and by `kanban.list` when asked for `steps` (then also finished tasks back to `finished_since`).

**Not recorded**, and the pane says so: an agent waiting inside its own pane (a permission prompt, a sign-in), which shows as
work. A step entered and left between two looks of the loop is recovered from the task's history. A rebuilt history cannot say when a task became
specified.

## 5. Decided, not built

- **Kanban:** a task's gate marks in its drawer, and a stage's limit and hold on the board.
- **Drone:** a link to the runs of one drone, and a run's task opening on its board.
- **Factory MuxAPI:** `list` (so the pane stops asking each board's ledger which are factories) and `work` for agents, with
  what §2 and §4 list.

## 6. Existing factories and agents

Nothing migrates. A factory stays a record on its board, existing ones work as they are, and the Factory MuxAPI keeps its
calls. Retiring a factory still archives its board, reversibly.

## 7. Non-goals

- A Kanban of the Factory's own, or a second record of any work.
- Moving a task between stages by itself.
- A free-form factory canvas, or making a factory and a drone one object.
- Migrating, deleting or hiding any existing task or board.

## 8. Adding a task starts work

A task filed on, or moved to, a factory's board is given to one of the factory's agents. There is no Start button and nobody is messaged by hand.

- **What waits for it** is a row of its own, written only when the task is added to a board that is a factory then. So no task already on a board starts when this comes to the app, or when a board becomes a factory, and other boards are as they were.
- **Once.** A claim by anyone ends the wait, so a task is started once, across restarts and edits. A task handed back, or whose Start failed to reach its agent, is not started again by itself. The start's own claim keeps the row until the message has arrived.
- **Who.** An agent holding the seat of the step the task goes to, chosen as `Factory assign_next` chooses: idle, holding nothing, able to see the board, the task's aim and group respected. When the factory lists agents in that seat, only those. A closed agent is not opened.
- **Limits** are the board's: a held stage, an enforced limit, a gate, an account out of quota or signed out, and quota mode: while it is tight, only what a claim with no id would take. The task's row says in words why it has not started.
- **Not yet:** a task on hold, after another task, or with a later start time.
- **Delivery** is the same message a start by `assign_next` sends. If it does not arrive the claim is taken back and tried again five minutes later.
- **Several AgentMux programs** on one computer share a board, two versions of one channel included. Each run of a program has its own name, and one with no agent in the seat leaves another's reason in place.
- **Who finishes a start.** The run that makes it marks its row, and re-stamps the mark every 10 seconds while it lives: a delivery has no fixed upper time, so only silence says a program ended. A mark quiet for a minute is taken over by one other run, in one write that checks the old name and stamp. After a sleep (a run's own looks more than 30 seconds apart) that minute is counted from the wake, so the maker stamps first.

| Step of a start | If the program ends after it | While it runs, however slow |
|---|---|---|
| 1. Mark the row | After a minute another clears the mark; the task waits again. | Others leave the row alone. |
| 2. Claim the task | After a minute, a run where the agent is open takes the mark over and sends the message. A run that sees the agent nowhere takes the claim back ten minutes after the later of the mark and its own start. | Others leave the row alone. |
| 3. Deliver the message | As after step 2: if it had arrived, the agent gets it a second time. | Others leave the row alone. |
| 4a. It arrived: remove the row | Nothing is left to do. | A row that could not be removed is removed on the next look, and nothing is sent. |
| 4b. It did not: give the claim back, then clear the mark | Between the two: after a minute another clears the mark; the task waits again. | Others leave the row alone. A claim that could not be given back keeps its mark, and the message is tried again. |
