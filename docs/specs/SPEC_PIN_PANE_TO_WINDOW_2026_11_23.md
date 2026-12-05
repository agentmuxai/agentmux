# Spec: Pin a pane to the window: it stays on screen, in the same place, in every window tab

**Date:** 2026-11-23
**Author:** Jory@narko
**Type:** Spec (task #48543; the build is #48544 and starts after the operator approves this)
**Status:** superseded - its design (a hidden pin shelf tab, and a band along one edge of the window; sections 4, 5.1 to 5.4 and D1) was built by PR #8630 and its follow-ups and is replaced: a pin is a flag on a pane that stays in its own tab. The requirements and the edge cases of section 6 are still what pin is for.
**Superseded-by:** [`SPEC_PIN_TRANSFORM_FACILITY_2026_12_02.md`](./SPEC_PIN_TRANSFORM_FACILITY_2026_12_02.md)
**Requested by:** the operator (2026-11-23). A person can pin a pane, and it stays on screen as they move from tab to tab, and the other panes make room. Unpinning leaves it where it is, in the tab that is showing. Pin, move to another tab, unpin is therefore also a quick way to move a pane to a different tab.
**Read at:** `origin/main` `486666bc`
**Related:** `SPEC_PANE_DRAG_TO_TAB_2026_07_10.md` (cross-tab pane drag, already built), `SPEC_FLOATING_PANE_REDOCK_2026-05-27.md` (the redock saga this reuses), `SPEC_AGENT_PANE_TAB_SWITCH_PERF_2026_05_27.md` and `docs/analysis/ANALYSIS_WINDOW_TAB_SWITCH_SMOOTHNESS_2026_09_24.md` (how window tabs hide and show today), `SPEC_STRONG_REDUCER_AUTHORITY_LAYOUT_2026_06_30.md` (srv owns layout writes).

---

## 1. What this is, in one paragraph

A pinned pane belongs to the window, not to a window tab. It is drawn once, in a band along one edge of the window's content area, above whichever tab is showing. Every tab lays its own panes out in the area that is left. Nothing is copied: there is one pane, one terminal session, one browser page. Switching tabs writes nothing and remounts nothing. Unpinning puts the pane into the tab that is showing, as a full-length band on the edge it was pinned to, at the size it had.

## 2. Where things are today (read at `origin/main` `486666bc`)

These facts decide the design.

- **Every window tab of a window is already mounted at once.** `workspace.tsx` renders a `TabContent` for each tab of the workspace, stacked, and shows one. With `window:keepinactivetabslaidout` (the default) an inactive tab stays laid out and is hidden with `visibility: hidden`; the other mode uses `content-visibility: hidden` (`window-tab-visibility.ts`). So a tab switch is a visibility change, not a mount, and a window-level layer above the tab stack stays mounted across switches for free.
- **A tab owns its panes.** `Tab.blockids` lists them and the reducer's `Block.tab_id` names the one tab a block belongs to (`MoveBlock` refuses a block whose `tab_id` is not the source). The backend reads `.blockids` in about 90 places (persistence, session restore, parked agents, window close, introspect, the pane app-API). A pane that belongs to no tab would break each of those assumptions.
- **A pane can already move between tabs.** Dragging a pane onto another tab's button commits through `RedockFloatingPane` (`MoveBlock`, then a layout insert in the target tab and a layout delete in the source tab; `crossTabDrag.ts`). `MoveBlockToTab` has an `auto_close` flag (default on) that closes the source tab when it empties. A pin must turn it off: nothing may close a tab the person did not close.
- **srv writes the layout.** Tree edits are `LayoutIntent`s applied by the reducer (`layout_intents.rs`); the window only sends intents. Node sizes in a tree are flex weights (`DefaultNodeSize`), not pixels, so changing the size of the container a tab lays out in needs no write to that tab's tree.
- **A workspace belongs to one window** (`Window.workspaceid`; `Workspace` holds `tabids`, `pinnedtabids`, `activetabid`). Window-level state belongs on the workspace.
- **The word "pinned" and its thumbtack are partly taken.** Pinned window tabs are not a live feature: `tabbar-state.ts` says "Pin feature removed" and `usePinnedTabsMigration` folds any legacy `Workspace.pinnedtabids` into `tabids`. The field still exists, so it is a code-name collision (`pinnedtabids`, and `window_close.rs` still reads it), not a UI one. The UI words in use are `docTabs.pinned` (the editor's document tabs), "Pinned widgets" and "Pinned senders" (settings). The floating pane's "Always on top" tack is a thumbtack in the pane header (`frontend/app/block/floating-ontop.tsx`, `SPEC_FLOATING_PANE_ALWAYS_ON_TOP_2026_09_27.md`), Windows only today, and `RedockFloatingPane` clears it when the floater docks (`pane:floating_ontop`). This feature shares that icon and place on purpose (section 8).
- **A floating pane is its own OS window** with its own workspace. It is already on top of its own window's content and is not pinnable (section 6, n); the two features meet at float and dock (section 6, h).
- **The last window tab cannot be closed.** The tab strip ignores a close when one tab is left (`requestClose`), and the reducer's `DeleteTab` refuses with `force: false` when the workspace has one tab (`reducer/tab.rs`). Closing a *window* keeps its workspace with its tabs and panes (the agents stop) or deletes the workspace when the window was removed from it (`window_close.rs`, `session_closed::keep_workspace`).
- **`MoveToEdge` handles only `top`, `bottom` and `middle`** (`LayoutEdge` in `layout/lib/types.ts`). A full-height column on the left or right edge has no intent today; unpin needs one (section 5.4).

## 3. Requirements

R1. A person pins a pane from the pane header, the pane's menu, a keyboard shortcut and the command palette. An agent pins and unpins through MuxAPI, native and container agents alike (no host file or exec is involved).
R2. A pinned pane is shown, in the same place on screen, in whichever tab of its window is showing. It is one pane: its content never reloads or remounts on a tab switch (terminal session, agent stream, a browser page or playing video, an editor's unsaved text and scroll all continue).
R3. In every other tab, that tab's own panes make room for it.
R4. Unpin: the pane becomes an ordinary pane of the tab that is showing, in the place it has. No other tab has it. Its earlier tab is forgotten.
R5. The UI says so: pin, switch tab, unpin moves a pane to another tab.
R6. Pin state survives restart, upgrade and crash recovery.

## 4. Design choice: a pin shelf, not a pane without a tab

**Recommended: the window keeps one hidden "pin shelf" tab.** The workspace gets a `pinshelftabid`. The shelf is an ordinary `Tab` object (it has `blockids` and a `layoutstate`), is never listed in `tabids` or `pinnedtabids`, and is never shown in the tab strip. Pinning moves the pane's block from its tab into the shelf; unpinning moves it from the shelf into the showing tab. The window draws the shelf's panes in the pin layer.

Why this and not "the window holds the block, and the block has no tab":

- Every one of the ~90 `.blockids` readers, the persistence subscriber, session restore, parked-agent handling, `Pane whoami`, close and the orphan checks keep working, because a pinned block still has a valid `tab_id`. A tab-less block needs each of them changed, and a missed one loses a pane at restart.
- Pin and unpin are the move that already exists (`RedockFloatingPane`), with `auto_close` off, so the saga, its tests and its failure handling are reused.
- The cost: code that lists "all tabs of a workspace" from the store (not from `tabids`) must skip the shelf, and workspace delete and window close must delete it. Section 11 lists the places.

**The alternative, the window holds pins in a list on the workspace and the block has no tab, is what the brief recommended.** It makes the pin itself one write, but it is the more invasive of the two and gains nothing the user can see: the shelf's pin is also one reducer command and a tab switch writes nothing in either design. The decision is in section 12 (D3).

**What does not change in the shelf design:** a pin or unpin remounts the pane once, because the pane moves from one `TabContent` to another, exactly like today's drag to another tab. A tab switch never remounts. The build must measure the one remount for a terminal, an agent pane and a browser pane, and the PR says what each lost (a browser page reloads; a terminal reattaches to its running session). If the operator wants no remount even at pin time, that needs the pane's view hoisted above `TabContent`, which is a much larger change (D4).

### 4.1 The pin record

On the workspace (reducer state, persisted with it):

```
Workspace.pins: [{ block_id, edge: "left" | "right" | "top" | "bottom", size: fraction (0..1) of the window content area along the cross axis, order: u32 }]
```

`size` is a fraction so a window resize keeps the proportion. `order` is the stacking order on an edge (section 5.2). The shelf tab's own layout tree is not used for geometry; the shelf holds ownership, the record holds the place. (The shelf's `layoutstate` stays an empty tree. The build must make the orphan and invariant checks accept a shelf block that is in no tree: that is a rule on `Tab.kind`/the workspace's `pinshelftabid`, tested in section 10.)

## 5. Behaviour

### 5.1 Where a pinned pane sits ("the same position")

"Same position in a tiled layout" has one well-defined meaning: the pane spans the full length of one edge of the content area (a full-height column or a full-width row). So:

- A pinned pane docks to an edge of the window's content area (below the tab strip, above the status bar) at its current size.
- If the pane spans an edge when pinned, it keeps that edge and size; nothing moves except the pane's old neighbours closing the gap, as they do today when a pane closes.
- If it does not (it is in the middle of a grid), it snaps to the **nearest edge** and keeps its current width (left or right edge) or height (top or bottom edge), clamped to the limits in 5.2. The motion is shown (a short slide, skipped under reduced motion).
- The cost of the alternative, holding an exact rectangle in the middle of the window: the area left for a tab is then a frame or an L shape that the tab's tree cannot tile, so either tabs' panes would be covered by the pin (overlay), or the tree would need non-rectangular regions. Overlay is a different feature (D1).

### 5.2 More than one pin, and limits

- Allowed: up to **3 pins per window**, at most 2 on one edge.
- On one edge, pins share the band along the cross axis in `order`, outermost first, each taking an equal share of the band's length unless the person resizes the border between them. (Two pins on the left edge are two stacked boxes in one left column.)
- The pinned layer may take at most **50% of the content area along each axis**. Pinning a pane that would exceed it is refused with a message in the pane's own panel (not a window modal): "No room to pin here: unpin another pane first."
- Each tab's own area is the rest. It must hold at least one pane at the layout's existing minimum pane size; a pin that would leave less is clamped to what fits.

### 5.3 What each tab shows

> [!NOTE]
> **Correction, 2026-12-04** (audit `docs/reports/REPORT_PANE_RESIZE_DOC_AUDIT_2026_12_04.md`). "Follows live while the border is dragged" (below, and in §6 g) is not what a held body does: the showing tab's panes are held at their starting size and catch up on the drag clock (`frontend/app/block/pane-body-hold.ts`; `docs/specs/SPEC_PANE_RESIZE_LIVE_CONTENT_2026_12_04.md`). No document named "pane-border-drag" exists; the behaviour is in that spec.

- A tab is shown already laid out around the pin band. The workspace wraps the whole tab stack in one container whose insets are the pin bands; a pin, an unpin or a pin-border drag changes that one container's insets. No tab's tree is written. Hidden, laid-out tabs resize with the container and settle once; the showing tab follows live while the border is dragged (the held-body repaint from the pane-border-drag work applies to its panes).
- There is no "moving out of the way" animation on a tab switch. The area was already that size.
- **A tab with no panes** (b, c): its area shows the empty-tab identity panel (`EmptyTabIdentity`) in the area that is left. The tab is not closed, and an emptied origin tab stays.

### 5.4 Pin and unpin, step by step

**Pin** (`PinBlockToWindow`, a reducer command, one saga):
1. Validate: the block is a pane of a tab of this workspace, not a floating pane, not already pinned, the pin limits hold.
2. `MoveBlock` from its tab to the shelf, with `auto_close` off; delete its node from the source tab's tree (the existing `queue_source_layout_delete`); append the pin record with the edge and size from 5.1.
3. Events: `BlockPinned`. The window draws the pane in the pin layer; the other tabs' container insets change.

**Unpin** (`UnpinBlockFromWindow`):
1. The destination is the tab that is showing in the window that asked (a pinned pane has no tab of its own to return to).
2. `MoveBlock` from the shelf to that tab; remove the pin record; insert the node in that tab's tree as a full-length band on the pin's edge at the pin's size. For top and bottom this is `MoveToEdge`; **left and right need a new intent** (a root-level column insert: wrap the root in a row when it is a column). If the tab has no panes, the pane simply fills it.
3. Event: `BlockUnpinned`. Nothing else changes: the other tabs just get their full area back.

The origin tab is never recorded, so unpinning never returns a pane "home".

### 5.5 Move-to-tab

The task asks whether a direct "Move to tab" belongs here. **Recommend: no, a later piece.** Dragging a pane onto a tab button already moves it, and pin, switch, unpin works from the keyboard. A menu item "Move to tab > Tab 3" is a small addition on the same saga and is easier to build once pin exists, but it is not part of it. The pin's tooltip and menu text carry the shortcut meaning (section 9, S).

## 6. Edge cases

Each has the behaviour and the test that proves it (section 10 names the files).

a. **The example.** Pin on Tab 1, switch to Tabs 2 and 3, unpin on Tab 4: the pane is in Tab 4's tree at its pinned edge and size, in no other tab; Tabs 1 to 3 are laid out without it. *Test: reducer + frontend, tab 1..4.*
b. **The pinned pane was its tab's only pane.** The tab is kept, empty, showing the empty-tab panel in the area left of the pin. `auto_close` is off for pin. Never closes a tab. *Test: saga leaves the tab; tab count unchanged.*
c. **A tab with no panes while a pin exists.** The empty-tab panel fills the area that is left.
d. **Several pins.** Section 5.2: 3 total, 2 per edge, 50% of an axis, refused with a panel message beyond that. Stacking order is pin order.
e. **Window too small.** As the window shrinks, pinned bands keep their fractions until a pinned pane would fall below the layout's minimum pane size or a tab's area would. At that point the pinned panes minimize to header chips in the pin layer (the existing minimized display, `layoutMinimize.ts`), still pinned, restored when there is room. A tab's own panes never go below minimum because of a pin.
f. **Magnify.** A magnified pane in a tab covers that tab's area, not the pin band: the pinned pane stays visible. Magnifying the pinned pane covers the whole content area, with the tab behind it not interactive. Magnify state stays per tab (`LayoutState.magnifiednodeid`); the shelf's magnify state is the pinned pane's.
g. **Resize.** Dragging the border between a pin and the tab area changes the pin's `size`; it applies in every tab at once (one container inset). The size belongs to the pane's pin record. The drag follows the pane-border-drag behaviour (instant grab, live repaint of the showing tab, other tabs settle on release).
h. **Dragging.** The pinned pane's header drag shows guides on the four content edges (drop there = stays pinned, moves to that edge) and on the tab area (drop in a tab's layout = unpins there, in that spot). Dropping on a tab button unpins it into that tab (the existing cross-tab drop). Dragging it to another window unpins on arrival (the existing cross-window redock). **Float and dock:** floating a pinned pane (tear-off, by drag or the float control) unpins it first (the pin record goes, the block moves from the shelf into its own floating window) and it floats as an ordinary floater. Docking a floater always lands it **unpinned**, in the tab that is showing, by the redock rules that apply today; `RedockFloatingPane` already clears the always-on-top tack on dock, and the pin never comes back from a floater's past. A pane is therefore never both pinned and floating, and never both pinned and tacked. **A tab's pane dragged over the pinned pane gets no guides on it:** the pinned band is not a drop target, so a pane can never silently become pinned (or join a pinned pane stack) by being dropped on it. Pinning is only the pin action.
i. **Closing.**
   - Closing the pinned pane closes it once, everywhere, with today's confirm (a panel inside the pane).
   - Closing a window tab leaves the pinned pane: it is on the shelf, so it shows in the next tab.
   - **Closing the last tab does nothing today** (the strip ignores the click and the reducer refuses `DeleteTab` for a workspace's only tab), so there is no state where a window has no tab. With a pin the same holds: the last tab stays, the pinned pane stays beside it. The build adds no new close path and the test asserts the refusal is unchanged when a pin exists.
   - **Closing the window** keeps the workspace today: its tabs and panes stay, its agents stop, and the window is a closed window of the workspace. The shelf is part of the workspace, so the pinned pane stays with it, its agent stops like any other, and it comes back pinned when the window is reopened. When the window was removed from the workspace and the workspace is deleted, the shelf and its blocks are deleted with it. `window_close.rs` collects a workspace's blocks from `tabids` and `pinnedtabids`; it must read the shelf too, or a pinned agent would keep running after its window is gone.
j. **New tab.** A new tab opens inside the pin container: the pinned pane is there from the start and the new tab's first pane opens in the area that is left.
k. **Windows and workspaces.** A pin belongs to one window's workspace. Tearing a tab off into a new window creates a new workspace; the pinned pane stays with the old window. Switching workspace in a window shows that workspace's own pins (the shelf is per workspace).
l. **Restart, upgrade, crash.** `Workspace.pins` and the shelf tab persist like any workspace object; session restore restores the shelf with the workspace. A pin whose block no longer exists is dropped silently when the workspace loads; a block on the shelf with no pin record is unpinned into the active tab (it is never lost).
m. **Focus and keyboard.** If the pinned pane has focus when the tab changes, it keeps it (window-level focus); otherwise the new tab's last focused pane gets it. Directional focus (`pane:focus:*`) considers the pinned pane's rectangle with the tab's panes, so moving left from a tab's leftmost pane reaches a left pin. `pane:focus:next` and `prev` (F6) cycle the tab's panes and then the pinned panes. If pane-number shortcuts exist at build time, pinned panes take the highest numbers so a tab's own numbers do not shift when a pin is added.
n. **What can be pinned.** Any docked pane leaf: terminal, agent, browser, editor (its document tabs travel inside it), widgets, Swarm, Kanban and the other views. A pane with several pane tabs (a stack) pins whole, with all its tabs. **Not pinnable:** a floating pane (it is its own window and has the "Always on top" tack in the same header place instead; docking it is the way to bring it into a window, where it can then be pinned) and the pane's own sub-blocks (a shell drawer). A minimized pane is restored first, then pinned. A pinned pane can be minimized to its chip (e).
o. **An agent pinned in its own pane.** `Pane whoami` answers with `pinned: true`, the workspace, and the tab that is showing now (`tab` is the showing tab, not an owner). "Open next to me" (`Pane open`, `Browser open`, `Terminal open`) lands in the tab that is showing, in the default placement for that tab, because the agent's pane has no tab of its own. The pinned pane's attention and unread marks show on the pane and are not repeated on tab chips (it is on screen in every tab).
p. **Browser panes.** The native browser view takes its rectangle from the pane's DOM box in the pin layer. The layer sits outside the per-tab containers, so a tab switch never hides it and never moves it (the `data-window-tab-hidden` overlay handling in `pane-overlay.ts` is per tab and does not apply). Test: a Browser pane keeps its rectangle and its page across 10 tab switches with no flash and no reload (see #47927 and PR 7741 for the failure mode this guards against). Pin and unpin themselves reload the page once (section 4).
q. **Duplicating a tab, reset layout, saved layouts.** They copy or reset a tab's own tree only. The shelf is never copied and a layout reset never moves a pin.
r. **AgentMux Web and Mobile.** Pin state is workspace state in srv, so it syncs to every client of the window. AgentMux Web is the same frontend and draws the same pin layer. **AgentMux Mobile:** not read for this spec (the mobile app's layout model was not checked); the build does not change it, and the mobile seat decides whether a pinned pane appears in every tab's list (recommended, with a pin mark). Stated out of scope for this build.
s. **Naming.** Section 9, S.
t. **No window modal.** Every refusal and confirm here (no room to pin, close confirm, busy-agent confirm) is a panel inside the pane or the pin layer, per the `ui-confirm-panels` skill.

Further cases the build must handle:

u. **A race: pin while the pane's tab closes, or two windows' clients pin at once.** `PinBlockToWindow` carries the source tab and is refused if the block's `tab_id` is not that tab (the reducer's existing check). The loser sees "that pane moved" in its pane panel and re-reads.
v. **Unpin with no tab showing** (window just opened, empty workspace): refused with "Open a tab to unpin into."
w. **Agent panes and attention.** A pinned agent pane keeps streaming across tab switches because it is never hidden by one. The visibility signal that pauses a hidden tab's streaming agents (`usePaneTabVisibility`) must read the pin layer as always displayed.
x. **Pane history (`pane:history:back`).** Pin and unpin are not entries in pane focus history; focusing a pinned pane is.
y. **A deleted shelf.** If the shelf row is missing at load, it is recreated empty and any pin records are dropped.

## 7. MuxAPI

New `Pane` actions (routes `pane.pin` and `pane.unpin` in `app_api/pane.rs`, next to `pane.close`):

- `Pane pin { pane, edge?, size? }`: pins the pane (the caller's own when `pane` is omitted). `edge` is `left|right|top|bottom` (default: the nearest edge, 5.1); `size` is a fraction. Answers `{ pinned: true, edge, size, order }` or the refusal and its reason.
- `Pane unpin { pane }`: into the window's showing tab.
- `Pane layout` gains `pinned: [{ pane, view, edge, size, order }]` for the window and `pinned: true` on a pane in `Pane whoami`.
- Container agents are allowed: nothing here runs or reads on the host.
- Reducer: `Command::PinBlockToWindow`, `Command::UnpinBlockFromWindow`, `Command::SetPin` (edge and size, used by the border drag and by an agent re-pinning); events `BlockPinned`, `BlockUnpinned`, `PinChanged`, added to the mux-events generator (`scripts/gen-mux-events.mjs --check`) and the RPC stubs (`scripts/gen-rpc-stubs.mjs --check`).
- Pane commands for keybindings and the palette: `pane:pinToWindow` and `pane:unpinFromWindow` (a toggle, `pane:togglePin`, is the one bound to the shortcut).

## 8. UI

- **Pane header:** the **thumbtack**, the same icon and the same place as a floating pane's "Always on top" tack (`floating-ontop.tsx`: a toggle icon button with the window controls, highlighted in the theme accent while on). One control, two meanings by pane kind: on a **docked** pane its tooltip is "Pin to window: keep this pane on screen in every tab" (unpinned) or "Unpin: leave this pane in the tab you are on" (pinned, highlighted); on a **floating** pane it stays "Always on top" as today. It shows on hover on a docked pane and always while pinned. The always-on-top tack is Windows only today; the pin works on every platform, so on macOS and Linux a docked pane has the thumbtack and a floater has none. The icon is a plain thumbtack, not a custom pane-and-pin glyph.
- **Pane menu:** "Pin to window" / "Unpin from window", with the same hint line: "Unpin in another tab to move the pane there".
- **Palette:** "Pane: Pin to window", "Pane: Unpin from window".
- **Shortcut:** one chord for toggle, chosen at build against `defaults.ts` and the existing keybinding conflict test (D6 asks the operator to confirm). Skipped in a shell like the other pane commands (`skipShell: true`).
- **Pin layer:** a quiet divider line between the band and the tab area, the same border handle as an ordinary pane border.
- A look check on macOS and Linux is required before merge.

## 9. Words

S. The label is **"Pin to window"** (state: "Pinned to window") on a docked pane, and **"Always on top"** on a floating pane, one thumbtack for both (the operator agreed this on 2026-11-23). The existing UI uses of the word are `docTabs.pinned` ("Pinned", the editor's document tabs), "Pinned widgets" and "Pinned senders" in settings; the full phrase "Pin to window" keeps them apart. Pinned window tabs are gone from the UI (`Pin feature removed` in `tabbar-state.ts`), so only the code name collides: `Workspace.pinnedtabids` and `usePinnedTabsMigration` stay what they are. In code the new field is `pins` and the shelf `pinshelf`, the commands `pinToWindow`, never `pinned` alone. The build checks `en.json` for collisions and adds keys under `pane.pin.*`.

## 10. Tests

Reducer and saga (Rust):
- `PinBlockToWindow` / `UnpinBlockFromWindow`: block ownership (`tab_id` = shelf, then = destination), `auto_close` never closes the source tab, pin record, limits (3, 2 per edge, 50%), refusal of a floating or already pinned pane, a stale source tab (u).
- Case a end to end; b and c (empty tab kept); i (closing a tab; closing the last tab is still refused with a pin present; closing the window keeps the shelf with the workspace, deleting the workspace deletes the shelf and its blocks, and `window_close.rs` collects the shelf's blocks); k (tab tear-off leaves the pin); l (restore, dropped pin for a missing block, shelf block with no record); y.
- **Float while pinned:** tearing off a pinned pane clears its pin record, moves the block out of the shelf, and the floater is unpinned (and not tacked). **Dock with tack:** a floater with `pane:floating_ontop` set docks unpinned with the tack cleared, and a floater that was once pinned docks unpinned. A pane never has both a pin record and `pane:floating_ontop`.
- Shelf is skipped by anything that lists tabs from the store, and deleted with the workspace and the window (grep-gated list in section 11).
- Invariants accept a shelf block in no tree.

Frontend (vitest):
- Pin container insets for each edge and with two or three pins; resize border changes insets only and writes no tab tree.
- Tab switch does not mount or unmount the pin layer or its block (a mount counter), for terminal, agent and browser fixtures.
- Focus rules (m), drop targets (h: pinned band not a target; pinned header guides), unpin intent for left, right, top, bottom and an empty tab.
- Magnify (f), minimize on small windows (e), reduced motion.
- Keybinding command and palette entries exist and do not collide.
- The thumbtack: one component, tooltip "Pin to window" / "Unpin" on a docked pane and "Always on top" on a floater, in the same header place; absent on a floater off Windows; highlighted state follows the pin record (docked) or the tack meta (floater).

MuxAPI: `Pane pin`, `Pane unpin`, `Pane layout` and `Pane whoami` shape, container agent allowed.

Visual (macOS and Linux look check, per the standing rule): pin on each edge, three pins, drag the pin border, tab switch, unpin, light and dark, two chrome zooms.

## 11. Places the build must touch

- `crates/srv-core/src/backend/obj.rs` (`Workspace.pins`, `pinshelftabid`), the reducer (`reducer/block.rs`, `reducer/layout.rs`, new pin commands and events), `crates/common/src/ipc/command.rs`.
- The saga: reuse `redock_floating_pane.rs` and `layout_helpers.rs` (`queue_source_layout_delete`, `queue_target_layout_insert`); `tab_move.rs` `auto_close`.
- Readers of "all tabs" that must skip or include the shelf: `persist_subscriber.rs` and `persist_subscriber/parked.rs`, `session_restore.rs`, `window_close.rs` (it reads blocks from `tabids` and `pinnedtabids`), `window_create.rs`, `tear_off.rs` and `sagas/tear_off_block.rs` (a tear-off whose source is the shelf), `sagas/redock_floating_pane.rs` (dock lands unpinned), `introspect.rs`, `app_api/layout.rs`, `app_api/pane_open_tab.rs`, `deeplink_guard.rs` (`tab_of_block`).
- `frontend/app/workspace/workspace.tsx` (the container with insets and the pin layer above the tab stack), `frontend/app/tab/tabcontent.tsx` (a shelf `TabContent` variant), `frontend/layout/lib` (`layoutIntents.ts` and `layoutTree.ts` for the left and right edge insert, `dropGuides.ts` for the pinned header guides and the non-target band, `layoutFocus.ts` for directional focus), `frontend/app/keybindings/defaults.ts`, `frontend/app/i18n/locales/en.json`.
- `app_api/pane.rs` for `pane.pin`, `pane.unpin`, `layout` and `whoami`.

## 12. Decisions for the operator

Each with a recommendation.

- **D1. What "same position" means.** Recommend **dock to an edge** at the pane's current size, snapping to the nearest edge when it was in the middle (5.1). The alternative, an exact rectangle that floats over the tabs' panes, covers other panes instead of moving them aside and is closer to a floating pane.
- **D2. How many pins.** Recommend up to 3 per window, 2 per edge, never more than half of an axis.
- **D3. Where a pinned pane lives.** Recommend the **hidden pin shelf tab** (section 4): keeps every pane-owns-a-tab rule true, reuses the move saga. The alternative (the window holds the block with no tab) is cleaner on paper and touches about 90 places.
- **D4. One remount at pin and at unpin.** Recommend accepting it (a browser page reloads once, a terminal reattaches). Tab switches never remount. Avoiding it needs the pane's view hoisted out of `TabContent`, a much larger change.
- **D5. Dropping on a pinned pane.** Recommend the pinned band is not a drop target, so a pane can only be pinned with the pin action.
- **D6. The shortcut.** Recommend one toggle chord, chosen at build so it collides with nothing in `defaults.ts`; the operator may name one.
- **D7. Attention on tab chips.** Recommend a pinned pane's attention shows on the pane only, not repeated on tab chips.
- **D8. A direct "Move to tab" menu.** Recommend later (5.5).
- **D9. Mobile.** Recommend the mobile seat decides how to show it; this build does not touch mobile.

## 13. Out of scope

- Pinning to chosen tabs only ("show in tabs 1 and 3"), and pinning across windows.
- Pinned panes that float over tabs' panes (overlay), and non-edge rectangles (D1).
- A direct "Move to tab" menu, and any change to floating panes.
- AgentMux Mobile's display of pins.
- Hoisting views to avoid the remount at pin time (D4).
- Reordering tabs, document-tab pinning and pinned window tabs (a separate, existing feature).

## 14. Decisions taken in the build

The operator approved the spec and left every numbered decision to the recommendation. Building it showed one place where the recommendation does not fit the layout engine; this is what was done instead (2026-11-30).

- **One pin band per window, up to three panes in it (replaces the 2-per-edge, 3-total limit of 5.2).** The pinned panes are drawn by the layout engine from the shelf tab's own layout tree, the way a tab's panes are, so they keep every pane control (header, close, magnify, resize). One tree is one rectangle, so the pins share one band on one edge: the first pin names the edge and the thickness, and a pane pinned after it joins the band (stacked down a left or right band, side by side along a top or bottom band). The band still takes at most half of the content area along its axis. A pin on a second edge needs a second layout and is left for later.
- **`SetPin` moves or resizes the whole band** (the edge and size apply to every pinned pane).
- **A pinned pane that is closed or parked loses its pin;** the tab commands (`MoveBlock`) refuse a pinned pane, which moves only with the pin commands. Floating a pinned pane (5.4, 6 h) unpins it first.

Agent: Jory@narko
