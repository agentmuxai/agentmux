# Spec: Pane drop, full-height left and right docks

**Status:** active — approved by the operator 2026-12-12 ("looks good", with the recommendations of section 6); built in task #49448.
**Author:** Jory@narko, 2026-12-07. Task #49447 (spec), build #49448.

## 1. The requirement

While a pane is dragged over a tab, the picker offers, besides the five small targets on the pane under the pointer,
three large tiles for putting the pane across the **whole width** of the tab: a band at the top, a band across the
middle, a band at the bottom. A tile is offered only when its layout is a new one ("both when both apply": two tiles
that would leave the same layout, or one that leaves the layout as it is, are not both shown).

Wanted: the same for the vertical edges. The dragged pane can be dropped as a **full-height column** on the tab's left
edge or on its right edge, spanning top to bottom beside everything else, with the same rule for which tiles show.

## 2. What exists (read from main, 83f9dfa1)

The tree work for this is already done; only the picker lacks it.

| Layer | Horizontal (today) | Vertical |
| --- | --- | --- |
| Edge type | `LayoutEdge = top / bottom / middle / left / right` (`frontend/layout/lib/types.ts`) | already has `left`, `right` |
| Frontend reducer | `moveToEdge` (`layoutTree.ts`): a column of rows takes one more row; a lone pane or a row is wrapped; "a column down the left or right side is the same turned: one more column of a row of columns, first or last; else the rest is wrapped in a new row beside it" | implemented for `left`, `right` |
| srv | `move_to_edge` (`crates/srv-core/src/backend/layout/intent.rs`, tests in `intent/edge_tests.rs`), `place.rs` | implemented for `Left`, `Right`, with tests |
| Mirror to other windows | `mirrorMoveToEdge` (`layoutPersistence.ts`) | takes any edge |
| Drop direction | `DropDirection.WideTop / WideCenter / WideBottom` (9, 10, 11) | **missing** |
| Options | `wideOptionsOf`, `WIDE_ORDER`, `edgeOfDirection` (`dropOptions.ts`); `computeMoveToEdge` (`layoutTree.ts`) | **missing** |
| Tiles and zones | `wideZoneAt`, `wideGuideSpots`, `wideSize`, `clearOfWide`, `withWideSpots` (`dropGuides.ts`); `placementDirection` (`placementPreview.ts`); drawn by `DropGuideLayer.tsx` | **missing** |

So the build adds no tree operation and no srv change. The layout-tree operation asked for (a root-level split, the
mirror of the horizontal one) is `moveToEdge` with `left` or `right`, which a release already commits through the
move-to-edge intent.

## 3. Behaviour

### 3.1 The tiles

Two tiles: **full-height column on the left** (`WideLeft`) and **on the right** (`WideRight`). Each is drawn like the
horizontal tiles: the layout the drop leaves, small, with the dragged pane filled in (the same `picture` of the
future layout, so the tile is what a release makes). Hovering a tile shows the drop in the layout as any drop does;
releasing commits it.

A tile shows only when its layout differs from the layout as it is and from the other tile's (the existing signature
rule in `dropOptions.ts`). Examples, dragging `b`:

- `[a | b]` (a row): `WideLeft` gives `[b | a]`, `WideRight` is the layout as it is, so only the left tile shows.
- `[a / b]` (a column): both show; each wraps the rest in a new row beside the pane.
- one pane alone: none (nothing to put it beside).
- `b` already the first child of a root row: no left tile (the check of `computeMoveToEdge`, mirrored from the
  top/bottom one).

"Both if both apply" for columns is therefore: the left tile and the right tile each show when they are a new layout,
independent of the horizontal set, so zero, one or two vertical tiles show. A dragged pane inside an existing
full-height column gets the left or right tile as for any pane: the tile always means "across the whole layout",
never "within the pane's own group" (that stays with the existing outer spots).

### 3.2 Where the tiles sit (recommended: mirror the horizontal set)

The horizontal tiles appear when the pointer is in the top or bottom centre strip of the layout, side by side. The
vertical tiles mirror that: they appear when the pointer is in the left or right middle strip of the layout, stacked
top to bottom, in the middle of the layout's height and against its edge.

```
 +--------------------------------------------------------+
 |        [ top ][ mid ][ bottom ]   <- horizontal set    |
 |                                      (pointer in zone) |
 | [ left  ]      pane under the pointer      [ right ]   |
 | [ column]        (its five small targets)  [ column]   |
 |                                                        |
 |        [ top ][ mid ][ bottom ]                        |
 +--------------------------------------------------------+
   ^ vertical set, left strip           right strip ^
```

- Size: the same tile size as the horizontal ones (`wideSize`: the same share of the layout, floor and ceiling, the same
  proportions as the layout), so the two sets look like one family.
- Zone: from the layout's edge to `inset + 2 * tile width` inward (the transposed `zoneHeight`), and
  `halfHeight` of the stack either side of the layout's vertical middle (the transposed `halfWidth`).
- Too small a layout: none, by the transposed rule of `wideSize` (the stack may not take more than 0.6 of the layout's
  height, nor the two zones 0.45 of its width). The two sets never share a zone in a layout that passes both rules.
- The pane's own compass is kept clear of the vertical set exactly as of the horizontal one (`clearOfWide`, rule 2
  turned: moves along the pane away from the layout edge the set stands at, then above or below it, then the spots
  under the set go, `withWideSpots`).

Alternative considered: a second row of tiles under the horizontal ones (always visible with the compass). Rejected:
it crowds the picker, shows the vertical set even where the pointer is nowhere near an edge, and breaks the rule that
the set shows where the layout's edge is.

### 3.3 Keyboard and accessibility

The drop guides are pointer-only today (`DropGuideLayer` is `aria-hidden`, pane drag has no keyboard path) and the
vertical tiles keep that: no focus stops, no new announcements. Reduced motion follows the existing guides (no new
animation). The keyboard way to the same layout is the existing move-to-edge intent (`move_block_to_edge`, MuxAPI
`Pane`); a pane-menu entry "Dock left / right" would be the keyboard-accessible form, and is an open question
(section 6), not part of this build.

### 3.4 Maximized, pinned, minimized and floating panes

All as for the horizontal tiles, because the options come from the same function and the same guard:

- **Foreign nodes (a pane or tab from another window tab, a tab pill, a floating pane):** no tall tiles, as no wide
  tiles (`listOptions` returns none when `wide && (foreignNode || pill)`). A floating pane can therefore not be docked
  as a full-height column by a drag; that is already true of the bands.
- **Minimized strip of chips:** `moveToEdge` refuses a strip of chips; `computeMoveToEdge` returns none for it.
- **Pinned pane:** a pinned pane lives in its own window, not in the tree, so it is a foreign node: none.
- **Maximized (magnified) pane:** the tile layout is hidden while a pane is magnified (`tile-hidden`), so the guides
  do not show. The build confirms this with a test rather than assuming it; no special case is added.

## 4. Design of the change (build #49448)

All in `frontend/layout/lib/`; no srv, no RPC, no generated types.

1. `types.ts`: `DropDirection.WideLeft = 12`, `WideRight = 13`. They never go to srv (a wide drop commits as the
   move-to-edge intent), so the numbers are free; the build checks `sentDirection` and the drop record for them.
2. `dropOptions.ts`: `edgeOfDirection` maps them to `"left"` / `"right"`; `TALL_ORDER = [WideLeft, WideRight]`;
   `listOptions` takes the order as a parameter (wide or tall); `tallOptionsOf` is `wideOptionsOf` for it, cached with
   its own key. `dropActionOf` already routes any edge direction to the tree.
3. `layoutTree.ts`: `isWideDirection` and `computeMoveToEdge` take the two directions; the "already there" check
   mirrors the top/bottom one against a root **row** (`at === 0` for left, last for right).
4. `dropGuides.ts`: `wideZoneAt` returns `"top" | "bottom" | "left" | "right"`; `wideSize` gains the transposed gate
   and zone numbers; `wideGuideSpots` stacks the tiles for a vertical zone; `clearOfWide` and `wideBoxes` cover the two
   new boxes; `wideSpotsFor` keys include the zone.
5. `placementPreview.ts`: `placementDirection` picks `wideOptionsOf` or `tallOptionsOf` by zone (the rest unchanged).
6. `DropGuideLayer.tsx` / `tilelayout.scss`: no change expected (a spot is a spot); the build checks the picture's
   proportions in a tall stack.

Cost: two more `futureLayoutOf` runs per layout shape, cached for the drag like the wide ones.

## 5. Tests

- `tests/dropOptions.test.ts`: tall options for a row, a column, a lone pane (none), a pane already at the edge (no
  tile), the dedupe against the layout as it is, none for a foreign node or a tab pill, none for a strip of chips.
- `tests/dropGuides` (next to the wide ones): `wideZoneAt` returns left and right in the strips and nothing outside; the
  stack is centred on the layout's height and inside the zone; a layout too small shows none; the compass moves clear of
  the vertical set; the two sets never overlap.
- `layoutTree` tests: `computeMoveToEdge` for `left` and `right` (including the already-there refusal), and one
  end-to-end drop whose resulting tree equals srv's `edge_tests` tree for the same input (the repo's replay pattern).
- `TileLayout.core.test.tsx`: a drag in the left strip shows the tile and a release commits `moveToEdge left`; while
  a pane is magnified no guide shows.
- Look checks (visual change): macOS (Clare, Masty or Maop) and Linux (Maricon, Opaz or Parlo) on the build, at
  1x and a zoomed pane, in a light and a dark theme: sizes of the tiles, the stack's centring, the compass moving clear.
  Windows is checked by the author on the dev build.

## 6. Open questions for the operator

1. **A middle column tile** (the mirror of "a band across the middle"): the layout tree has no "vertical middle" edge,
   so it is a new tree operation in the frontend and srv. Not in this spec; say so if wanted.
2. **Stacked or side by side:** the vertical set is stacked top to bottom (the mirror of side by side). Two tiles side
   by side against the left edge would read as a row, so stacked is recommended.
3. **A menu or keyboard entry** ("Dock left", "Dock right") on a pane, over the existing intent, for people who do not
   drag. Small and separate; recommended as its own task.
4. **Floating panes:** docking one as a full-height column needs the foreign-node path to learn the edge move. Not
   in scope; the horizontal bands have the same limit.

## 7. As built

Built as section 4 says, in `frontend/layout/lib/` only: `DropDirection.WideLeft = 12` and `WideRight = 13` (`types.ts`); the shared edge
mapping `edgeOfWideDirection` and the mirrored "already the first or last column of a root row" check in `computeMoveToEdge`
(`layoutTree.ts`); `tallOptionsOf` with a drop set parameter in place of the old wide flag (`dropOptions.ts`); `tallSize`,
`setPlaces` (the places both sets stand in, and the way a compass moves off each), `wideZoneAt` now answering left and right, and
`tallGuideSpots` (`dropGuides.ts`); the zone picks the option set in `placementDirection` (`placementPreview.ts`). Two choices the
text left open: the tall zone's reach along the layout is 1.5 spots plus a gap either side of the middle, and the tall set is not
shown at all where its zones would share ground with the wide set's (a layout with room for only one of the two). Under a maximized
pane the tall set behaves as the wide set does today (the same zone test, no special case was added). Not in this build, as agreed:
a middle column tile, floating panes, and the "Dock left / Dock right" menu entry (its own task).

Agent: Jory@narko
