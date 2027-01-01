# Epics in the Kanban

**Status:** active: slice 1 (see them) is built; slices 2 and 3 are not. It uses the framed sections of PR #11975. **Date:** 2026-12-31.

A large board says what each task is doing, not what the work is for. An **epic** is a goal with an end: a name, an owner (an agent), a goal, "done when" points and its tasks. It is not a board (a place) and not an initiative (a standing instruction with no end).

## The shape

- One level. A task is in one epic at most; no epic inside an epic.
- An epic belongs to this AgentMux, not to a board, so tasks of several boards can be in it.
- **Under way** → **To check** (the owner handed it in, with evidence for each done-when point) → **Closed** (accepted, as a task in Review is). Sent back, it is under way again. The person can close one at any time.
- **The points decide, not the tasks.** Follow-ups keep arriving, so "every task finished" may never come. The owner hands in when the points are met; tasks still open are listed there, and on closing they stay normal tasks with no epic. Only an epic with no points waits for its tasks.

**Data.** A table `db_work_epics` (num, name, goal, done_when, owner, owner_uid, state, created_by, created_at, closed_by, closed_at) and a link table `db_work_card_epics` (work_id, epic_num, added_at), so a task's row is unchanged. The done-when points live on the epic; history reuses `db_work_events`. An epic is not a task row: claiming, auto-start, reminders and every count would have to learn to skip it.

| When a task… | the epic… |
|---|---|
| moves to another board | keeps it: the new task has the epic, the closed original is not counted |
| is cancelled | stops counting it; the detail still lists it |
| is reopened | counts it again. "To check" goes back to under way; a closed epic stays closed and shows it |
| is filed on another computer's board | can't take it (first version): that board is the other computer's |
| starts `after` another | nothing changes: `after` orders tasks, an epic groups them |
| is a spec with its build | holds both |

## What an agent learns: one field

- `epic` on `Tasks enqueue` and `edit`: an epic's ref (`E3`) or `none`.
- `enqueue` with `kind: "epic"` makes one (title, payload as the goal, `done_when`, `target_agent` as owner) and answers `E3`. `get`, `edit`, `submit`, `accept`, `send_back` and `list` take `E3`.
- **Follow-ups join by themselves:** a task filed by an agent goes into the epic of the tasks it holds on that board, when those that are in an epic are all in one. The answer says so, and `epic: "none"` leaves it out. A side finding that doesn't belong shows in "+N added" and comes out with one click.
- **Cost:** `claim` and `get` of a task in an epic add one line, `Part of E3: <name>`. The goal and points are read only with `get E3`. Nothing else changes for a task with no epic.

## Who sees one, and who changes it

Boards can be limited to some agents, and an outside assistant sees only its own. So a reader sees an epic only if it can see every board the epic's tasks are on. Otherwise it gets no claim line, `get E3` answers that there is no such epic, no list shows it, and its follow-ups don't join. An epic with no task yet is seen by its owner, its maker, foremen and leaders. A task put on a board the epic's owner can't see takes the epic from its owner, and whoever puts it there is told. One test covers this.

| | owner | foreman, leaders | other agents | person |
|---|---|---|---|---|
| make | | yes | | yes (**New epic** in the view) |
| edit name, goal, points | yes | yes | | yes |
| add or remove a task | yes | yes | a task it filed or holds | yes |
| hand in | yes | yes | | |
| close (accept) or send back | yes | yes | yes | yes |
| reopen, within a week of closing | yes | yes | yes | yes |

Each change is recorded as whoever made it.

## Progress that doesn't lie

A count of tasks says little when one takes a week and one a minute, and when tasks are added on the way. So, in this order:
1. **Done-when points met**, each with its evidence. The owner can fill them in during the work.
2. Tasks: done, in progress, not started. A bar with its numbers, never a percentage, no estimates.
3. **What moved:** "+3 added this week", and "nothing for 3 days" when that is so.

Then the one line that matters: what waits on the person, else the next task, else "Was the goal met?", with any tasks still open.

## Where it shows, and where it doesn't

- **Kanban:** one of the two pictured versions (decision 1). A click on an epic shows its tasks in the usual columns, with its done-when line and a way back. The pane opens on the view used last; the first time, on Epics once there is one.
- **Factory pane, Work:** an epic filter, and the epic's name on a task's row. Nothing else.
- **Status bar:** the Factory item is unchanged. A task that waits is already counted in Needs you; an epic adds one only when it is To check.

## The first epics

No sorting of old tasks. The foreman makes five to ten for what is being worked on now and adds only the open and held tasks it is sure belong. A task with no epic is normal and stays so. The person corrects: rename, close, take a task out (the task's drawer), or tell the foreman.

## How others do it

- **Jira** ([epics](https://support.atlassian.com/jira-software-cloud/docs/what-is-an-epic/)): an epic is a large work item that others hang under. Its users ask about progress bars that mislead when work is unestimated ([thread](https://community.atlassian.com/forums/Jira-questions/Advanced-roadmaps-progress-bar-showing-wrong-metrics/qaq-p/2020016), seen only as a search excerpt).
- **Linear** ([projects](https://linear.app/docs/projects), [graph](https://linear.app/docs/project-graph)): one lead, a clear outcome, an issue in one project only. Its graph draws scope as its own line, so added work shows; we take that as "+N added".
- **GitHub** ([sub-issues](https://docs.github.com/en/issues/tracking-your-work-with-issues/using-issues/adding-sub-issues)): up to eight levels and 100 children. Users report that [closed children still use up the 100](https://github.com/orgs/community/discussions/207865). We keep one level and no limit on tasks.
- **Trello:** no epics of its own; people build them from linked cards or add-ons ([one add-on](https://screenful.com/epics-for-trello), seen only as a search excerpt). Grouping has to be built in to be used.

## Build, in slices

1. **See them.** Storage, the `epic` field and `kind: "epic"`, the claim line, follow-ups, who sees what, the chosen view with counts and click-through, **New epic**, and taking a task out with one click. Useful on its own: the foreman files, the person sees what is being worked toward.
2. **Decide them.** Owner told when the tasks finish, hand-in with evidence and the open tasks, To check, accept or send back.
3. **Around it.** Move a task between epics in its drawer, the Work filter, "nothing for 3 days".

Each slice ships with pictures, and tests for the counts and for who may change an epic. The counts come from one grouped query, so a large board reads no slower; that is checked on the running app.

## Decided

1. **A view of its own** (**Tasks | Epics**), with the count that waits on you on the switch, not a row above the columns.
2. **Closing is as for a task in Review.** A finished epic asks "Was the goal met?"; an agent may close it too, recorded as that agent, never as the person, and it can be reopened for a week.
3. **Follow-ups join by themselves.**
