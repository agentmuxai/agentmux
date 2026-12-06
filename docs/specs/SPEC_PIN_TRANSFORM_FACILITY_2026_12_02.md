# SPEC: Pin as a layout transform: pinning changes nothing, other tabs lay out around the pane

**Author:** Rafe@narko
**Date:** 2026-12-02
**Status:** active - stage 0 (section 9: a pin is a flag, and the pane is drawn in a pin layer) is built by the PR that adds this spec (build task #48544); it replaces the pin shelf and the edge band of PR #8630 and its follow-ups. Sections 3 to 5 (the transform that lays the other tabs out around the pane) remain.
**Replaces:** the pin shelf and edge band of `SPEC_PIN_PANE_TO_WINDOW_2026_11_23.md` (its sections 4, 5.1 to 5.4 and D1). That spec is still the record of what pin is for and of its edge cases.

## 1. What is wanted

Said live by the operator on 2026-12-02: pinning (and unpinning) a pane changes nothing on screen; moving to another window tab keeps the pane in place and rearranges that tab's other panes around it; the pin is offered on any pane of a tab with more than one pane, except a maximized one. The measured failure of today's design (a pane in a three-pane tab, pinned): it snaps to a full-width band at the nearest edge, grows from 1073 to 2151 px wide, and its tab's other panes shrink from 525 to 246 px high.

## 2. Why today's design cannot do it

A pin is stored as an edge and a fraction, drawn by a CSS box beside the tabs, and the pane's old place closes. That keeps the position only for a pane that runs the full length of an edge. Layouts are nested splits, which tile only rectangles; what is left around a pane in the middle of a split is an L-shape. So the position of a nested pane cannot be kept by a band, and no band size (clamped or not) can make pin and unpin lossless.

## 3. The idea: the tab's tree is never rewritten; what is drawn is a function of it

Each tab keeps its own layout tree as the only truth. A pin adds a **frame**, and what a tab draws is `display = fit(tabTree, pins)`: a derived tree, memoised per tab, never saved. Pin and unpin then edit one small record, not any tab's tree, so they are lossless by construction, and closing the pinned pane, a restart or an unpin in any tab cannot corrupt a tab.

- **Frame.** At pin time, from the origin tab's tree (not from pixels): the pane's rectangle R as fractions of the content area, and the **slots**: the free space around R cut into rectangles by the splits on the path from the root to the pane. In a tab laid out `[A | [B / C]]`, pinning C gives R = the bottom right quarter and two slots, A's column and B's cell. Pinning A gives one slot (everything right of it): a strip, the case a band handled.
- **Origin tab.** It records which subtree filled which slot (slot 1 holds A, slot 2 holds B), so it draws exactly what it drew before the pin.
- **Other tabs.** `fit` distributes the tab's panes over the slots (section 5).
- **The pinned pane** is drawn once, in a layer at R (the pin layer), so a tab switch never remounts it. It keeps its header, ring and gap like any pane (done: `paneIsAlone`, the leaf gap).

## 4. Steps

1. **Rectangles from a tree.** A pure function `rectsOf(tree)`: each node's rectangle as fractions from its flex weights, the engine's gap rules included. Shared test vectors for the page and srv (the layout-edge vectors are the model). *Gate:* vectors pass; a tree with magnified, minimized and nested nodes agrees with what the engine draws.
2. **Frame extraction.** `frameFor(tree, nodeId)` returns R and the slots, plus the origin assignment. *Gate:* vectors for strip, corner, middle, stack, first and last child; slots tile the area minus R exactly, no gaps or overlap.
3. **Distribution.** `fit(tabTree, frame)`: put the tab's panes (stacks count as one) over the slots, in reading order, each slot getting a share proportional to its area (largest remainder), each slot's group built as a sub-tree by the engine's own insert operations, so the sizes the person set survive where they can. One slot: the whole tab goes in it unchanged (the band case). Fewer panes than slots: merge an empty slot into its split sibling, and if the free space cannot be tiled without blank space, see 5.3.
4. **Display tree and memo.** `displayTree(tab)` caches by (tab tree version, frames version); recomputed only when a pane is added or removed in that tab, a pin changes, or a pin is moved. A window resize recomputes nothing (fractions). A tab switch recomputes nothing.
5. **Render.** The layout engine draws `displayTree` for each tab; the pin layer draws the pinned pane at R above them. Remove the CSS band and `pinDirection`.
6. **Pin and unpin commands.** Pin: srv reads the origin tree, stores `{block, rect, slots, assignment}` on the workspace, takes the node out of the tab's tree and leaves nothing else changed on screen (the origin tab draws through its own assignment). Unpin in tab T: the pane becomes a leaf of T's tree at its slot, sized R, and the derived tree of T is now T's own tree, so nothing moves. Replaces `MoveToEdge` with a size; remove `nearestEdge`, `sizeFor`, `clamp_size` and the 10% to 50% rules (one set of limits, in srv).
7. **Edge cases** (section 5).
8. **Tests and look checks.** Unit vectors for steps 1 to 3; reducer tests for pin and unpin; a vitest that pins a corner pane and asserts every other pane's rectangle before and after; a measured run on Linux and macOS (the geometry probe used on 2026-12-02 reads each pane's rectangle and border).

## 5. Edge cases and what each does

1. **A strip** (A in the example): one slot; the other tabs lay out in the rest, as the band does today. Exact.
2. **A pane in a split** (B, C): two or more slots; tab panes are spread over them. This is the new work.
3. **More slots than panes** (a one-pane tab over a two-slot frame): the pane takes the larger slot, and the other slot is filled by an empty-slot marker the width of the slot; if the person prefers no blank, a later choice is to let the pinned pane cover it (overlay). *Decision for the operator.*
4. **No panes in the tab** (a new tab): the pinned pane is drawn alone; slots are empty; a new pane takes the largest slot.
5. **A slot smaller than the minimum pane size** (a narrow pin leaves a thin slot): merge it into its sibling slot; if none can hold a pane, refuse the pin with a message.
6. **Two pins that would overlap** (pinned from tabs that were laid out differently): refuse the second with "overlaps the pinned pane", never move the first.
7. **More than one pin** (stage 0 allows one per window): the free space is the area minus all rects; slots are computed from the union, cut guillotine-wise (vertical cuts first, then horizontal; the cut with fewer, larger slots wins).
8. **A maximized pane in a tab:** the tab's magnify covers the slots and not the pin layer; the pinned pane stays visible, on top. A tab with one pane has no pin button (done).
9. **A minimized pane:** a chip, it takes no slot.
10. **Stacks:** one pane, pinned and moved whole (existing rule).
11. **Pane added or closed in a tab:** `fit` recomputes for that tab only; new panes enter the largest slot.
12. **The person drags the pinned pane's border:** R and the frame change for every tab at once (one record); every display tree recomputes from the same tab trees.
13. **Closing the pinned pane:** the pin is removed; every tab draws its own tree again, as it was; the origin tab draws its own tree with the pane gone (neighbours close the gap, as for any closed pane).
14. **Restart and restore:** the pin record (rect, slots, assignment) is saved with the workspace; tab trees are untouched, so a bad record can be dropped and every tab still has its layout.
15. **Chrome zoom and window resize:** all fractions; nothing to recompute.
16. **Float and re-dock a pinned pane:** floating unpins first (existing), at its rectangle.

## 6. What the transform keeps from stage 0

Everything of section 9: the pin is a flag on a pane that stays in its own tab, the pin layer draws it in the other tabs, and no tab's stored layout is ever written for a pin. The transform only changes what the other tabs draw under and around the pane: a derived layout instead of their own, computed at display time.

## 7. Risks

- Step 3's distribution is the one new algorithm; its results for an arbitrary tab should look sensible, not only correct: keep it to reading order plus proportional shares, and test with real tab shapes.
- The layout engine draws one tree per tab today; drawing a derived tree must not break its animations (settling pass, minimize glide) or the focus model: the display tree reuses node ids from the tab tree.
- srv and the page must compute the same rectangles (step 1 vectors), or a pin made on one reads differently on the other.

## 8. Decisions for the operator

1. **Fewer panes than slots (5.3):** blank slot, or the pinned pane overlays it? I recommend blank for one slot and overlay only when the blank would be larger than half the tab.
2. **Overlap (5.6):** refuse the second pin (recommended), or nudge it?
3. **Order:** build steps 1 to 4 and 6 behind the existing band first (nothing visible changes), then switch the render (step 5)?

## 9. Stage 0: pin is a flag, and the pane is drawn in a pin layer (built)

The requirement: pinning a pane moves nothing on screen, for any pane of a tab (one that runs an edge, or one in the middle of a split), and neither does unpinning it in the same tab or switching tabs.

### 9.1 The model

- **A pin is a flag.** The workspace holds `pins: [{ blockid, order }]`. The pinned pane's block stays in its own tab and in that tab's layout tree. Pinning writes one small record and no layout; unpinning in the pane's own tab removes it. Both are lossless by construction, because nothing else was changed.
- **One owner of the pane's place and size.** The record holds no rectangle, no edge and no thickness. Where the pane sits is read from its own tab's layout, the one place a pane's size is kept (srv owns that tree; the page's layout engine turns it into pixels). There is no second copy to clamp, snap or drift.
- **The pane's own tab** draws it as it draws any pane.
- **Every other tab** shows it in the window's pin layer: one layer over the tab area, with one slot that takes the very box the pane's tile has in its own tab (the same pixel values, from the same layout pass). The tabs share one area, so the pane is at the same pixels whichever tab shows.
- **One DOM node.** The pane is mounted once. In another tab its leaf is moved into the slot, the way a maximized pane is moved into the magnify overlay, and moved back when its own tab shows. Its terminal, stream, page and scroll position are kept; the caret is put back after the move.
- **The other tabs are not rearranged.** The pinned pane covers what is under it there (an overlay). Rearranging them around it is the transform (sections 3 to 5).

### 9.2 The rules, all in srv's reducer

- One pinned pane per window. A second pin is refused: "One pane is pinned to a window at a time: unpin the pinned pane first."
- The only pane of a tab is not pinned (it would cover every other tab whole), and a pinned pane that is left the only pane of its tab is unpinned, whichever command emptied the tab around it.
- A maximized pane is not pinned, and a pinned pane has no Maximize (button, menu or key): it is drawn at its place in the layout.
- A floating pane is its own window and is not pinned.
- The pin goes with its pane: it follows the pane to another tab of the same window, and is dropped when the pane is closed, parked, floated or moved to another window, or when its tab is closed or moved to another window.
- A pane with several pane tabs is pinned whole; the flag is on one of its blocks and any of them finds it.

### 9.3 Unpin in a tab that is not the pane's own

Nothing moves. The pane stays a pane of its own tab, at the place and size that tab's layout has it now (including a move or a resize made while it was pinned), and the pin goes: the tab that is showing stops drawing it, and switching back to the pane's own tab shows it there. Unpinning is the same one reducer command in every tab, so the page sends no tab and srv reads none. (Until 2026-12-05 the pane moved into the tab that was showing, onto the edge it was on; the operator replaced that, see section 14.)

### 9.4 Focus

- A click in the pinned pane puts the caret in it, whichever tab shows. A click in a pane of the showing tab puts it there.
- A tab switch keeps the caret in the pinned pane when the person was working in it; otherwise the new tab's selected pane takes it.
- Pane commands from the keyboard or the palette (close, pin or unpin) act on the pane the person is working in. Directional pane navigation moves among the showing tab's own panes and does not enter the pin layer.
- A split is not offered from the pinned pane while a tab that is not its own shows: the new pane would open off screen, in its own tab.

### 9.5 What is on screen with it

- The pinned pane counts as displayed in every tab: its agent keeps rendering and its overlays cut their holes.
- A browser pane of the showing tab under a pinned DOM pane is cut away where the pinned pane is, as under any DOM overlay (on macOS and Linux a browser pane that is overlapped is hidden whole, as for any overlay there).
- **Open:** a pinned browser pane over a tab that has a browser pane in the same place puts two native views on top of each other; which one wins is not decided here.
- A maximized pane in any tab leaves the pinned pane on top of it.
- The pinned pane's own tab is always kept laid out while it is not showing, also during a window resize, because the other tabs draw the pane at the box that layout gives it.

### 9.6 Stored data from the pin band

A workspace stored by the pin band has a hidden shelf tab that holds its pinned panes. At boot a shelf that still holds panes joins the tab strip as the workspace's last tab, with its panes and its layout as they were, and an empty one is deleted; the stored edge and thickness are ignored. No pane is lost, and nothing is pinned after the upgrade until the person pins again.

### 9.7 The agent API

`Pane` `pin` and `unpin` take no edge and no size. `pin` answers `{ pane, pinned, tab_id, rect }` (the pane's own tab, and its place there as fractions of the tab's area). `whoami` says `pinned: true` and the pane's own tab; `layout` lists the pane in its tab and names it under the window as `pinned: [{ pane, view, tab_id }]`.

### 9.8 Removed

The pin shelf tab, the `BlockPinned` and `BlockUnpinned` events (one `PinsChanged` remains), `SetPin`, the pin band and its box in the page, the edge and thickness on the pin record, the 10% to 50% clamp (it was written twice, in srv and in the page), `nearestEdge` and `sizeFor` in the page (srv reads the edge from the tree when it needs one), and the "tab that is showing" indirection the agent-facing readers needed for a block that lived in no real tab.

### 9.9 Tests

- srv reducer: pin and unpin move nothing; one pin per window; the lone and maximized refusals; a pane left alone is unpinned; the pin follows a move inside the window and is dropped across windows, on close, park, tab close and tab move.
- srv service: every tab's layout tree, block list and block parent are identical before and after a pin, and after an unpin; an unpin changes no tab, layout or block whichever tab is showing, including for a pane moved or resized while it was pinned and for a pane with several pane tabs; refusals change nothing.
- srv boot: a stored shelf becomes a tab; pins that name no pane of the workspace are dropped.
- Page: the leaf moves into the slot and back, keeps the caret, and is removed with its pane; the slot has the tile's exact box; focus follows the rules of 9.4.

### 9.10 Then

Sections 3 to 5 (the transform) replace "covers what is under it" in the other tabs with a layout derived around the pane. Nothing of stage 0 changes for it: the flag, the layer and the one node stay.

## 10. Decisions taken (the operator, 2026-12-02: looks good, at the recommendations)

1. **Fewer panes than slots (5.3):** the unused slot is blank; the pinned pane overlays it only when the blank would be more than half the tab.
2. **Overlap (5.6):** the second pin is refused ("overlaps the pinned pane"); the first is never moved. (Stage 0 allows one pin per window, so this applies when more than one is allowed.)
3. **Order:** steps 1 to 4 and 6 of section 4 are built behind the current behaviour first (nothing visible changes), then the render (step 5) is switched.

## 11. PR order

Each PR is small, from current `origin/main`, with a changeset, and checked before its one push (`tsc`, vitest on the touched folders, `cargo check --tests` and `cargo nextest run` on the touched crates, `gen-rpc-stubs --check`, `gen-mux-events --check`, the function and file size checks).

1. **Stage 0 (this PR; built):** sections 9.1 to 9.9. Look check on Linux (Maricon) with the pixel numbers of 11.1; macOS goes to the held list (#49014).
2. **Step 1, rectangles from a tree (built):** `crates/srv-core/src/backend/layout/place.rs` already has `frac_rect_of` for srv. Add the page's twin `frontend/layout/lib/rectsOf.ts` and shared vectors `frontend/layout/tests/fixtures/layout-rects-vectors.json` (read by a vitest and a Rust test, as `layout-edge-vectors.json` is). Gate: both sides agree on every vector, including a tree with a magnified, a minimized and a nested node.
3. **Step 2, frame extraction (built):** `frame_for(tree, node_id)` in `place.rs` (R, the slots, the origin assignment: each slot is the sibling subtree the pane's own tab already draws there) with its vectors as tests there (strip, corner, middle, stack, first and last child; every node of every step 1 case; slots tile the area minus R exactly). No caller yet, and no page twin: the shared-vector file comes with the first caller on the page.
4. **Step 3, distribution:** `fit(tabTree, frame)` in a new `crates/srv-core/src/backend/layout/fit.rs` (reading order, shares proportional to slot area by largest remainder, each slot's group built with the engine's own insert operations; fewer panes than slots per section 10.1). No caller yet.
5. **Step 4, display tree and memo:** `displayTree(tab)` in the page, cached by (tab tree version, pin version), behind a setting that is off, drawn by nothing yet.
6. **Step 6, pin and unpin commands:** unpin in another tab stops using `edge_band_of` and puts the pane at its slot, sized R (the derived tree of the tab is then the tab's own). `PinRecord` gains `rect` and `slots` (srv computes them at pin time from the origin tab's tree); `edge_band_of` and `LayoutIntent::MoveToEdge`'s size go if nothing else uses them.
7. **Step 5, render switch:** the layout engine draws `displayTree` of each tab, the pin layer keeps drawing the pane at R; the setting goes on. Look checks on Linux and macOS. This is the only PR whose result is visible in the other tabs.

## 12. Checks

### 12.1 The pixel check (srv and page agree, and nothing moves)

Done in the author's own `task dev` on its own data home, never in the operator's instance. The probe is read-only (it reads each pane frame's `getBoundingClientRect`, border width and colour, and the pin slot's box). Procedure for a tab laid out `[A | [B / C]]` with real content, at 100% and at one other chrome zoom:

1. Record every pane's frame box and border, for A, B and C, before pinning.
2. Pin A; wait one second; record again. Unpin A in its own tab; record again. Repeat for B and C. **Bar: every number identical (0 px), for every pane, at all three moments.**
3. Pin A, switch to another tab, record the pin slot's box and the pane's frame box in it; switch back and record A's frame box. **Bar: the slot's box equals A's box in its own tab to the pixel; A's box in its own tab is unchanged.** Repeat for B and C.
4. In the other tab, record the tab's own panes' boxes before and after the pin (the pinned pane covers them; they must not move). **Bar: identical.**
5. Resize the window and change the chrome zoom with the pin on; the slot's box must keep equalling the pane's own-tab box.
6. Report the before and after numbers in the PR body and to the Linux and macOS testers.

### 12.2 Tests

Section 9.9 lists them. Add per transform step the vectors named in 11. The stage 0 tests are: reducer (`crates/srv-core/src/reducer/pin.rs`), service (`crates/srv/src/server/service/pin_tests.rs`), agent API (`pane_pin_tests.rs`), boot (`persist/pins.rs`, `persist_subscriber/pins.rs`, `resync/tests.rs`), layout place (`place.rs`), page (`pin-state.test.ts`, `pin-actions.test.ts`, `pin-focus.test.ts`, `pin-region.test.ts`, `pin-layer.test.tsx`, `pin-menu.test.ts`, `block-body-turn.test.ts`, `mounted-panes.test.ts`, `focusManager.test.ts`, `TileLayout.core.test.tsx`, `blockframe.paths.test.tsx`).

## 13. Stage 0 file list

- **Common:** `crates/common/src/pin.rs` (record `{blockid, order}`, limits, refusals), `ipc/command.rs` (`PinBlock`, `UnpinBlock` without edge, size or members), `ipc/event.rs` and `event_log.rs` (one `PinsChanged`), `place_args.rs`, `layout_intent.rs` (comment), `lib.rs`.
- **srv-core:** `reducer/pin.rs` (commands and `settle`), `reducer.rs` (settle after every command), `reducer/block.rs`, `reducer/workspace.rs`, `state.rs`, `backend/layout/place.rs` (new), `backend/layout/mod.rs`, `backend/obj.rs` (`pinshelftabid` read-only), `backend/wcore/workspace.rs`, `persist.rs`, `persist/pins.rs` (boot reconcile and shelf adoption), `persist_subscriber.rs`, `persist_subscriber/pins.rs`, `persist_subscriber/resync.rs` and its tests.
- **srv:** `server/service/pin.rs` and `pin_tests.rs` (new), `service/workspace.rs`, `service/mod.rs`, `pin_shelf.rs` (deleted), `introspect.rs`, `tear_off.rs`, `window_close.rs`, `zoom.rs`, `pane_pin.rs` and its tests, `app_api/{agent_tab_default,pane,pane_open_tab}.rs`, `deeplink_guard.rs`, `mux_obj_bridge.rs`, `sagas/delete_workspace.rs`.
- **launcher and mcp:** `launcher/src/{diag.rs,ipc/server.rs,reducer/mod.rs,reducer/tests.rs}`, `mcp/src/{tool_schemas.rs,tools/panes.rs,tests/tool_list.snapshot.json}`.
- **Page:** `app/store/{pin-state,pin-actions,pin-focus,pin-region,services,command-registry,focusManager,keymodel-nav,keymodel-blockcreate,block-layout-actions}.ts`, `app/workspace/{pin-layer.tsx,pinned-pane-displayed.tsx,workspace.tsx,mounted-panes.ts}`, `app/block/{block-body-turn.ts,blockframe.tsx,pin-menu.ts,pin-to-window.tsx}`, `app/element/{pane-alone.ts,PaneChrome.tsx}`, `app/tab/{tabcontent.tsx,pane-leaf-members.tsx}`, `app/mixins.scss`, `layout/lib/{TileLayout.core.tsx,layoutModel.ts,tilelayout.scss}`, `types/srv-types.d.ts`; deleted `app/workspace/{pin-band.ts,pin-band-view.tsx,pin-band.test.ts}`.
- **Docs and bookkeeping:** this spec, `SPEC_PIN_PANE_TO_WINDOW_2026_11_23.md` (superseded), `docs/specs/INDEX.md`, `scripts/function-sizes.baseline`, one changeset.

## 14. Deferred: fitting the pinned pane into the other tabs' layouts (2026-12-05)

Sections 3 to 5 (the transform: the other tabs lay themselves out around a pinned pane) are shelved. The operator's direction on 2026-12-05: a pinned pane stays what stage 0 built, a convenience overlay drawn over the other tabs of its window, and nothing tries to fit it into their layouts for now. The operator also changed unpinning: when a pane is pinned, another tab is shown, and the pane is then unpinned, it goes back to its own tab and its original place, simply disappears from the tab showing, and is there again when the person switches back to its own tab. Nothing moves into the tab that was showing. Section 9.3 is that rule; the transform stays here as an idea to take up again if the overlay is not enough.
