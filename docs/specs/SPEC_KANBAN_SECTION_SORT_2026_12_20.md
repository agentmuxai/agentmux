# Spec: a sort button on each Kanban section (date, agent, task, state)

**Status:** implemented — PR #10880.
**Date:** 2026-12-20
**Author:** Mirin@narko
**Scope:** one small button and its menu on each section of the Kanban pane. Feature freeze applies: nothing else in the pane changes.
**Read first:** `frontend/app/view/kanban/kanban-board.tsx` (`ColumnSection`, `ColumnHead`, `WaitingList`, `ColumnList`), `kanban-stages.ts` (`stageTasks`), `kanban-columns.ts` (`columnTasks`, `backlogGroups`, `backlogOrder`, `rankOf`), `kanban-instance.tsx` (the pane's meta), `SPEC_KANBAN_STAGES_COLOURS_AND_NARROW_VIEW_2026_10_23.md`, `SPEC_KANBAN_CUSTOM_STAGES_2026_11_16.md`.

## 0. Requirement

On every section of the Kanban there is a well-placed sort button. It lets the person order that section's tasks by date, by agent, by task number or by state, and go back to the order the section has today. The choice stays where the person left it.

## 1. What is there today (read from main, 2026-12-20)

- A **section** is one stage of the board (`ColumnSection`): a head (`ColumnHead`: the stage name, in the wide layout a collapse chevron, and the count) and a list.
- **Order today.** A waiting stage (Backlog, Spec'd: `isWaitingStage`) draws one group per agent (`backlogGroups`), alphabetical with "Anyone" last, and inside a group `backlogOrder`: priority, then the person's rank (`rankOf`: the card's rank, else when it was filed). Every other stage draws `updated_at` newest first (`stageTasks`).
- **Drag.** Only a waiting task is draggable (`makeDraggable` in `kanban-card.tsx`). A drop lands on an agent's group (or on a collapsed waiting strip) and sends `move` with that group's agent and a rank after the group's last task (`rankBetween(last, undefined)`). There is no drop between two cards, so dragging today **gives a task to an agent**; the rank it gets is "end of that group".
- **Where the pane keeps view state.** In the pane's own meta, as `kanban:collapsed` (stage ids), `kanban:board`, `kanban:lanes`, `kanban:waits`. A change shows at once and is held until the meta says the same (`useCollapsedColumns` in `kanban-section-state.ts`).
- **Two layouts.** Wide: the stages are columns (160 px minimum each), a column can fold to a strip. Narrow (the pane at 760 px or less, `KANBAN_NARROW_PX`): one list, each section's head is a button that folds it.
- **Task fields a sort can use:** `created_at`, `updated_at`, `card.num` (the task number), `state`, the holder (`holder`, `claimed_by_name`) and the agent it is for (`target_agent`, `target_agent_name`). No new data is needed.

## 2. Decisions

D1. **One icon button in each section's head**, between the count and the collapse chevron (wide), or after the count at the right edge of the head (narrow). The same place on every section, so the eye finds it. It is a quiet icon button (`IconButton`, the same size and tone as the collapse chevron), 24 px target at 100% zoom, and it follows chrome zoom like every other control in the pane.

D2. **The icon says whether a sort is on.** Manual (nothing chosen): a plain "sort" icon in the muted tone. A sort on: the same icon in the accent tone with a small arrow for the direction (up: ascending, down: descending). Colour is never the only sign: the tooltip and the accessible name carry it in words.

D3. **Tooltip and accessible name** name the current sort: "Sort Review: manual order" or "Sort Review: Date updated, newest first". The menu's own items are described below.

D4. **The menu** (`MenuTrigger` with radio entries, as the board picker uses) lists: Manual order, Date updated, Date created, Agent, Task number, State. The chosen one is marked. **Choosing the chosen item again flips its direction** (the row shows the arrow); choosing Manual order clears the sort. Choosing another item starts at that item's default direction:

| Key | Default direction | Ascending / descending meaning |
|---|---|---|
| Date updated | newest first | oldest first / newest first |
| Date created | newest first | oldest first / newest first |
| Agent | A to Z | A to Z / Z to A, tasks with no agent always last |
| Task number | lowest first | lowest first / highest first |
| State | most in need of the person first | the order below / its reverse |

D5. **What each key reads.**
- *Date updated, Date created:* `updated_at` and `created_at`.
- *Agent:* the agent holding the task if there is one (display name, case-insensitive), else the agent it is for, else none. None sorts last in both directions.
- *Task number:* `card.num`, numerically; a task without a number sorts last.
- *State:* the task's own state, in this order: failed, blocked, held, open, claimed, review, done, cancelled (what needs a person's look comes first). Inside one section the states are few; this makes "everything blocked" a contiguous run.

D6. **Ties are broken by task number** (lowest first), and then by id, so the order is stable and two refreshes never swap two equal rows. In Manual order nothing changes: the tie rules stay as they are today.

D7. **Waiting sections sort inside each agent's group, not across them.** The groups are the drop targets that give a task to an agent, so they stay (alphabetical, "Anyone" last). The **Agent** key, for a waiting section, orders the groups themselves (A to Z or Z to A, "Anyone" last in both) and leaves the order inside a group to the tie rule (number). Every other key orders the tasks inside each group.

D8. **What a sort changes: only the order in which that section draws its tasks.** It never changes a task's rank, priority or any stored field, and it does not change counts, the Needs-you badge, the stage strip or what srv claims next. In the In progress section the untracked agents stay at the top, above the sorted tasks. In Merged, the cancelled tasks stay in their fold below, sorted by the same key. "Show older" (finished sections) loads more tasks, and the sort covers what is loaded.

D9. **It is kept per pane, per board, per section.** In the pane's meta, as `kanban:sort`: an object `{ "<board slug>": { "<stage id>": "<key>:<asc|desc>" } }`; Manual is the absence of an entry. This is the same place and the same pending-write behaviour as `kanban:collapsed` (a choice shows at once and is held until the meta says the same), it survives a restart, and it is view state, not task data. Entries for a board or stage that does not exist now are ignored and kept, as `kanban:collapsed` does, so switching boards, or renaming back a stage set, finds them again. Not per window and not global: two Kanban panes may sort differently, as they may fold differently.

D10. **Drag stays as it is.** Because a drop never chose a position (D7's groups give a task to an agent), a sorted waiting section needs no "drag off": a card can still be given to another agent, and in the new group it takes its sorted place. The rank a drop writes (end of the group) only matters in Manual order, and returning to Manual shows it there. The pane says nothing about dragging while sorted. (This replaces the earlier proposal to disable dragging in a sorted section: it would remove "give this task to an agent", which is the only thing dragging does.)

D11. **Narrow width.** The button is icon-only at every width (there is no label to drop). In a section head that is a fold button (the narrow list), pressing the sort button must not fold the section: it stops the press, as the collapse chevron does, and it is reachable by keyboard (Tab to it, Enter or Space opens the menu) without Enter on it folding. At the narrowest wide column (160 px at 200% zoom) the stage name and the count's text truncate with ellipses to fit: the name gives up room first down to a readable minimum (about four characters plus its dot), then the count's text shrinks (its number comes first, so a one-digit count stays whole and Review's spec count, oldest age and over-limit text trim first), while the sort button and the chevron stay inside the head and never shrink or wrap; the existing head rules for long names stay.

D12. **A folded or collapsed section** (narrow-folded head, wide strip) shows no sort button on the strip; the narrow folded head keeps it (the head is still shown), so a fold never hides the setting. The sort of a collapsed strip is kept and applies when it opens.

D13. **Focus and keys.** The menu is the shared menu (arrow keys, Escape, type-ahead), and returns focus to the button on close. No new keyboard shortcut.

D14. **Strings** (English, in `en.json`, all through `t()`): `kanbanBoard.sort.button` ("Sort {{name}}"), `kanbanBoard.sort.manual` ("Manual order"), `kanbanBoard.sort.updated` ("Date updated"), `kanbanBoard.sort.created` ("Date created"), `kanbanBoard.sort.agent` ("Agent"), `kanbanBoard.sort.number` ("Task number"), `kanbanBoard.sort.state` ("State"), and the direction words for the tooltip ("newest first", "oldest first", "A to Z", "Z to A", "lowest first", "highest first", "most in need first", "least in need first").

## 3. Build

One PR (the feature is small), in this order inside it:
1. `kanban-sort.ts` (pure): the keys, defaults, the comparator with the tie rules, `parseSort(meta, board)` and `withSort(meta, board, stage, choice)`, and the label for a choice. No UI imports; unit tested.
2. `stageTasks` and `backlogGroups` take an optional sort (default: Manual, today's behaviour byte for byte).
3. `ColumnHead` gets the button and menu; `BoardProps` gets `sorts` and `onSort`; `kanban-instance.tsx` reads and writes `kanban:sort`; `kanban-section-state.ts` holds the pending value like the collapsed ids.
4. Strings, a small stylesheet for the button's states, and the user-docs line in agentmux-docs for the Kanban page.

Files this touches: `kanban-board.tsx`, `kanban-stages.ts`, `kanban-columns.ts`, `kanban-instance.tsx`, `kanban-section-state.ts`, `kanban-props.ts`, `kanban.scss`, `en.json`, plus the new `kanban-sort.ts` and its test. Check Presence on the Kanban files before the build starts; an open Kanban list PR (#10698, counts and index callers) touches `kanban-board.tsx` and `kanban-model.ts`, so merge main before pushing.

## 4. Tests

- **Pure (vitest, no DOM):** each key in both directions on a fixture with ties, missing agents, missing numbers and all eight states; the tie rule (number, then id); stability across two calls; Manual returns today's order exactly (a golden test against the current `stageTasks` and `backlogGroups` output); Agent in a waiting section orders groups with "Anyone" last in both directions; the parse of a damaged `kanban:sort` (wrong types, unknown keys) is ignored without throwing, and entries of other boards are kept on write.
- **Render:** the button is in every section's head in the same place; the tooltip names the current sort; choosing the chosen item flips direction; Manual clears the entry; the choice is written to the pane's meta and read back after a remount (restart); a board switch shows the other board's sorts; pressing the button in a narrow head opens the menu and does not fold the section; the strip of a collapsed section has no button.
- **Drag:** a waiting task dropped on another agent's group moves there and shows in sorted place; its rank was written as today; going back to Manual shows it at the end of that group.
- **Width:** at a 160 px column and at 200% zoom the head's label truncates and the count, button and chevron stay inside the head (a layout test of the same kind as the existing 200% head tests).

## 5. Look checks

This changes how the pane looks (a new control in every head), so before merge: macOS (Tilda) and Linux (Maricon), through QTest, at 100% and 200% zoom, wide and narrow, the sort off and on, in the light and the dark theme. Pass or fail per item with a screenshot of anything wrong; the author fixes them.

## 6. Not in this change

Sorting the cards inside a lane (the repository lanes view); sorting the Held strip or the PR list; a custom or multi-key sort; a global default sort; sorting the Swarm; reordering tasks by dragging between cards; changing the manual order or any task field.

## 7. Open points, each with a recommendation

1. *Per pane or global?* Recommended per pane (D9), matching fold state. A global default can be added later without changing the stored shape.
2. *State order.* Recommended "most in need first" (D5). The alternative, the workflow order (open, claimed, review, done), is one constant to change.
3. *Should Manual be called "Default order"?* Recommended "Manual order": it is the order the person's own ranking gives in the waiting sections, and newest-change-first elsewhere.
