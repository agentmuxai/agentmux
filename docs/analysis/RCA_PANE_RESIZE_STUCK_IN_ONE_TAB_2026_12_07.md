# RCA: pane resize by drag stuck in one window tab

**Status:** analysis. Fixed by the PR that carries this file. Written 2026-12-07.

## Symptom

In one window tab with about 27 panes (most of them tabs inside pane groups), two vertical borders would not move when
dragged: the borders on either side of a column that holds a row of two panes, one of them 111 px wide. Every
horizontal border in the tab, and every border in the other tabs, dragged normally.

## Cause (two defects that meet)

**1. A pane opened beside another gets a fixed weight, whatever the target weighs.** Pane sizes in a layout are
weights, not pixels: each node's share of its parent is `size / sum of the siblings' sizes`. `place_block`
(`crates/srv/src/server/service/layout_intents.rs`) makes the new leaf with `DEFAULT_NODE_SIZE` (10), and a split with
no `size_fraction` left it at 10 and the target at whatever it had (`split` in `crates/srv-core/src/backend/layout/intent.rs`,
and `applySizeFraction` in `frontend/layout/lib/layoutTree.ts`, which the window's mirror runs). Every path that opens a
pane beside another goes through it: `Agents spawn` (a worker "to the right of" its leader), `Agents open`, `Pane open`
with a split. The weights of a tab that has been resized and split for a while are on no fixed scale: in the stored tree
of this tab the siblings weighed 2.4 and 2.8. A target of weight 2.826 next to a new pane of weight 10 is left
2.826 / 12.826 = 22% of the slot. In a 542 px column that is 111 px, under the 128 px floor no pane may be dragged below
(`MinNodeSizePx`, `layoutResize.ts`).

**2. A border beside a group that is under its floor cannot move at all.** `onResizeMove` refused a tick when either
side's new size was under its floor. The floor of a group along its own axis is `floor x total weight / member weight`
for its most demanding member (`minExtentPx`): here 128 x 12.826 / 2.826 = 581 px for the row, and so for the column
that holds it. The column is drawn 542 px wide, under its own floor. Every new size for it was under the floor until the
pointer had gone about 39 px in the direction that grows it, and in the direction that shrinks it every size was under
it for good. The same check on the row's own border (the 111 px pane is under 128) refused every tick of that border
too. The border did not move, with no message.

## Trigger

An agent spawning a worker beside its leader in a tab whose weights had drifted (a tab that had been resized, split and
dragged into for a while). In a fresh tab the weights are all 10, the new pane takes half, and nothing goes under the
floor: this is why the other tabs worked and why the bug was not seen before.

## Why it went unnoticed

- The split tests use the default weights (10 against 10), where "the new pane takes the default weight" and "the new
  pane shares the slot" are the same thing.
- No test put a group under its floor and dragged a border beside it; the floor tests (`layoutResizeBrowserFloor.test.ts`)
  start from sizes over their floors.
- The stored state is valid (every weight positive), so nothing complained at load; only the drag refused.

## Fix

- **A pane opened beside another with no fraction weighs what its target does** (`split` in `intent.rs`,
  `applySizeFraction` in `layoutTree.ts`, kept equal in both because the window mirrors the server's tree): the two share
  the slot, as a drop does with its fraction. A fraction still carves the target's slot as before.
- **A side that is already under its floor may grow or stay, never shrink** (`sideStaysUsable`, `layoutResize.ts`).
  Refusing every size under the floor was right for a pane at its floor being pushed lower; it was wrong for one that
  started under it.

## Repairing a tab that is already in this state

No rebuild and no stored-state edit: with the second fix a border beside the narrow pane moves as soon as it is dragged
the way that grows the narrow pane (its own border, or its group's), and the pane comes back to a usable width. The
stored weights stay as they are; they are valid.

## Tests (each fails on the code before the fix)

- `frontend/layout/tests/layoutResizeUnderFloor.test.ts`: `sideStaysUsable` for a side under its floor and over it;
  the 581 px floor of the group against its 542 px width; a split with no fraction gives equal weights in the wrap and the
  splice branches; a fraction still carves.
- `crates/srv-core/src/backend/layout/intent/tests.rs`: the same two split cases on the server's tree.

## Not covered

- The floor itself (128 px, 250 px for a browser) is unchanged; a pane opened beside a very narrow target is still given
  half of it, which can be under the floor. It can now be dragged larger.
- The look of the tab was not checked on macOS or Linux: nothing is drawn differently, only where a new pane lands and
  whether a border moves.
