# A small panel over a browser page: the size tag, as a reusable "pane-attached panel"

**Status:** active — approved 2026-12-05 (Jory@narko, task 49237). Phase 0 (the pixel probe) ran on a Windows child-window build; phase 1 (geometry, registry, `PanePanel`, `panePanelMode`; tag unchanged) merged in PR #9171; phase 2 (the hole on Windows child windows, frontend only) is built in the PR that follows it (task 49238); phase 3 (macOS, Linux, Views; needs a probe on each first) is not built.
**Area:** layout, browser panes
**Code read at:** origin/main 1865407 (0.60.58).

## 1. Requirement

While a splitter is dragged, a browser pane shows its `W×H` size tag. The tag must be **only the small panel**, at the
pane's bottom-left, over the page. The page keeps the full height of the pane, and nothing the size of the pane's width
is painted under or around the tag. The mechanism must be one reusable facility, so that other small panels over a
native page (section 7) are built on it and not on a fresh set of platform conditions, and it must be robust: tested
without a person watching.

## 2. What happens today

A browser pane's page is a native surface that draws above the DOM whatever the CSS says. The tag is DOM at the pane's
bottom-left, so the page covers it (RCA 2026-10-12). The shipped answer is to make room: for the length of a drag, the
page stops 32 CSS px short of the pane's bottom (`use-pane-rect-sync.ts:31-36,282,295`), and the pane's own background
shows as a band the width of the pane with the tag in it. A Windows pane on the CEF Views backend is the exception: its
page draws its own copy of the tag (`size_badge.rs`, `setBadge` from `pane-size-badge.tsx:41-50`).

The tag is mounted in **every pane of the dragged tab**, not only the pane being dragged (`blockframe.tsx:1387`), and the
strip applies to every browser pane of that tab for the same reason (`splitterDragging` is the tab's).

## 3. The record: every attempt

| When | Change | What it did | Why it was not enough |
| --- | --- | --- | --- |
| 2026-05-26 | PR 1057 | DOM tag at every pane's bottom-left. | Never shown on a browser pane: the page covered it (no one noticed for four months). |
| 2026-10-12 | RCA (PR 4775) | Cause found: native surface above the DOM, nothing registers the tag as an overlay. Recommended drawing the tag over the browser's address bar instead. | The recommendation was not the one built. It rejected an overlay hole because "its rect changes every frame, so every pane is re-clipped every frame". |
| 2026-10-13 | PR 4788 | The strip: page 32 px short while dragging; the tag sits in the band. | Works, but paints a band the width of the pane under the page (the thing now asked to remove). The 32 is copied by hand from the tag's stylesheet. |
| 2026-11-05 | PR 6371 | CEF Views backend (opt-in on Windows): the page draws its own tag, text and colours sent from the DOM tag. | A second implementation; colours copied from computed style; a different path on one platform only. |
| 2026-11-24 | PR 8159 | Page held at its starting size while a pane grows. | Not a tag change, but it made the page smaller than the frame while the tag stays at the frame's corner: the tag and the page no longer share a corner. |
| 2026-12-04 | A hole in the page at the tag (reverted; patch kept) | Page full height; tag in a hole found by measuring the DOM tag every frame and sending it through the existing overlay clip. | **Never watched on screen**: the author could not capture a native window, and the person who tried it reported the result as wrong without a cause being found. See section 5. |

Related, and the facility to build on: the overlay registry (`pane-overlay.ts`) that every menu, popover, toast and
context menu already uses to cut a hole in a page.

## 4. How a hole works today, by backend

| Backend | Where | Mechanism | Moves with a pane the host moves? |
| --- | --- | --- | --- |
| Windows, child windows (the default) | `clip.rs:61-353` | `SetWindowRgn`: a rectangle of the pane's size minus each overlay (`RGN_DIFF`), applied to the page and to its wrapper. The pane's origin is read with `GetWindowRect` at the moment of the clip. | **No.** A move is a `DeferWindowPos` on the wrapper (`bounds.rs:888-995`) and never touches the region. A pane that grows keeps the old, smaller region until the next clip message: the new area is cut off. |
| Windows Views (opt-in), Linux, macOS Views | `views_clip.rs`, `clip.rs:401-639` | The host stores the overlay rects and recomputes the pane's holes (`pane_cut`) whenever the pane is placed (`apply_placed`). | Yes on Windows and Linux, in the same UI-thread call. |
| macOS | `pane_hole_mask.rs`, `clip.rs:544-626` | A `CAShapeLayer` mask on the pane's window. | **No.** `creation_views.rs:620-622` states it: a move or resize leaves the holes at their old pane-relative offset until the next clip message. |

The frontend side sends **one list of overlay rects for the whole window**, device px, once per animation frame, and only
when some overlay intersects some pane (`pane-overlay.ts:211-335`). A pane's rect travels in a **different message** (the
pane-rect batch, `use-pane-rect-sync.ts`, applied by `ApplyPaneBoundsTask`). The two have no ordering. A pane whose rect
changes does not cause a clip message (`pane-rect-registry.ts:42-46`), and an overlay whose own rect did not change is
deduplicated away (`pane-overlay.ts:329-335`).

## 5. Why it keeps failing: what is established and what is not

Established by reading the code at the commit above:

1. **Three predicates decide where the tag goes, and a fourth place repeats one of them.** `isViewsPanesOnWindows`
   (`pane-backend.ts:16`), `hidesPaneUnderOverlay` (`:49`), the inline condition at `use-pane-rect-sync.ts:282` (device
   px) and again at `:295` (CSS px), and `pane-size-badge.tsx:35`. Each attempt added or edited one and left the rest.
2. **The tag's size is written down in three places** (the stylesheet, `SIZE_BADGE_STRIP_CSS`, a comment); nothing ties
   them.
3. **The hole and the pane it belongs to are separate messages**, so a hole can be computed against a pane that has moved
   or grown since (Windows: `GetWindowRect` at clip time on a worker thread; the move runs on the UI thread). On the
   child-window backend the region is not recomputed when the pane is resized, only when a clip message arrives.
4. **The tag is measured from the DOM, a frame late.** An element's observers fire when its own size changes. The tag
   moves with the pane's frame without changing size, so the hook that measures it (`usePaneOverlay`) does not see it
   (the hook's own comment says so, `pane-overlay.ts:421-424`); the previous attempt measured it every frame with
   `requestAnimationFrame`, one frame behind the pane rect it should agree with.
5. **Rounding is done twice, differently**: the pane's rect and the hole are each `round(css × dpr)` separately
   (`pane-overlay.ts:322-328`, `use-pane-rect-sync.ts:264-267`), and the Views path floors the start and ceils the end of
   a hole (`views_clip.rs:138-146`). At a fractional scale, a one-pixel seam of page around the tag, or a one-pixel bite
   out of the tag, is likely.
6. **The page and the frame differ during a drag** (the hold): the tag belongs to the frame's corner, the page may be
   smaller (a growing pane) or equal (a shrinking one). The hole must be "the tag's rectangle clipped to the page's", and
   when the tag is outside the page there is nothing to cut.

Not established: **what the person saw as wrong on 2026-12-04.** The candidates, each with the check that settles it:

| # | Hypothesis | Check |
| --- | --- | --- |
| H1 | Stale region while the pane grows (child-window backend): the new area of the page is not painted. | Pixel probe, section 9.3: a red page, drag to grow, count frames where the page's new area is not red. |
| H2 | The hole lags the pane by a frame or more: a band of page shows around the tag, or the tag is half covered. | Same probe: tag area is not tag-coloured, page elsewhere is. |
| H3 | The hole is the wrong size (rounding at the person's scale). | Probe at 100%, 125%, 150%, 200%. |
| H4 | Every pane of the tab cut a hole each frame and the per-frame re-clip of many panes slowed the drag. | `[perf] border-drag` lines with the tag on and off. |
| H5 | Something unrelated to the tag (the 120 ms pace change made in the same session). | Probe with the hole and the default pace. |

No design below depends on which hypothesis is right, but **phase 0 (section 10) settles it before anything is built**,
because this is the step that was skipped.

## 6. Design

### 6.1 One strategy, decided in one place

`panePanelMode(): "hole" | "in-page" | "strip"`, read by everything, replacing the four conditions of section 5.1.

| Mode | When | What |
| --- | --- | --- |
| `hole` | The host can cut the page: Windows child windows, macOS, Windows Views, Linux Views with clip support. | The page keeps its full rect; the panel is in a hole. |
| `in-page` | Never chosen by default. Kept as the existing Views-Windows path until the hole is proven there, then removed (it is a second implementation). | Page draws the panel. |
| `strip` | The host cannot cut (no clip support in the runtime, `AGENTMUX_PANE_CLIP=off`): `hidesPaneUnderOverlay()` is true. | The page stops short, as today; the one remaining use of the 32 px, now computed from the panel's measured size. |

### 6.2 The panel's rectangle is computed, not measured

`panelRect(frame, anchor, size, inset, dpr): DeviceRect` is a pure function: the frame's rectangle in device px, an anchor
(`bottom-left`, `top-right`, ...), the panel's size in CSS px, an inset in CSS px, and the scale. It returns the panel's
box **snapped outward to the device grid** (start floored, end ceiled), once. Everything else is derived from this one
box:

- the panel element's position (`left`/`top` in CSS px = box / dpr, so the painted box equals the cut box),
- the hole (the box intersected with the page's rect, in pane-local device px),
- the strip fallback (the box's height plus the inset).

The panel's own size (a width that changes with the digits) is measured by a `ResizeObserver` on the panel, and only its
size, which does change when it changes; its position never is, so the "element moved without resizing" blind spot of
section 5.4 does not arise.

### 6.3 The hole travels with the pane

The pane-rect message gains `holes: PaneLocalRect[]` (pane-local device px, usually zero or one). The host applies the
pane's move and its holes **in the same UI-thread task**: `SetWindowPos` then `SetWindowRgn` on Windows child windows;
`set_bounds` then the clip on Views; frame then mask on macOS. A pane that is placed is always placed with its holes.
This removes causes 5.3 on every backend and the macOS gap noted in the code, and removes the "re-clip every pane every
frame" objection of 2026-10-12: only the pane being updated is touched, and a pane with no panel sends no holes.

The overlay registry (menus, toasts) is left as it is: those overlays are not attached to a pane and are not
frame-synchronous. Where a menu is open over a pane that moves, the host recomputes the pane's registry holes together
with its attached holes (the "known spike gap" at `creation_views.rs:620-622` is closed by this).

### 6.4 Surface

```
anchorRect.ts          panelRect(), snapOut(), intersect()                      pure, no DOM
pane-panel-registry.ts  setPanePanel(blockId, panel | null); panelsFor(blockId)  the pane's attached panels
PanePanel.tsx          <PanePanel pane anchor> children </PanePanel>            positions itself from panelRect,
                                                                               registers its box, reports its size
use-pane-rect-sync.ts  reads panelsFor(blockId) when it builds the rect message (holes, or the strip)
host                   browser_pane_resize carries holes; the three backends apply them with the move
```

`PaneSizeBadge` becomes a `PanePanel` whose child is the text and whose lifetime is the drag. The Views-Windows in-page
copy (`size_badge.rs`, `setBadge`, the colour copying) is deleted once `hole` is proven on that backend.

## 7. Other panels this makes cheap

Each is a small DOM element tied to a pane's corner, over a native page, today impossible or solved ad hoc:

- link hover address (the status bubble at a page's bottom-left),
- page zoom level, and a "page is muted" or "recording" indicator,
- find-in-page match count,
- download or load progress for a pane,
- the "pane is asleep, click to wake" card (`browser-view.tsx:157`, today a `data-pane-overlay` that covers the whole page).

None is built in this task; the spec's acceptance only requires that adding one needs a `PanePanel` and no new platform
condition.

## 8. DRY analysis

| Duplicate today | Where | After |
| --- | --- | --- |
| Where the tag goes, four conditions | section 5.1 | `panePanelMode()` |
| Panel size in three places | stylesheet, `SIZE_BADGE_STRIP_CSS`, a comment | measured once, or the panel's declared token size; the strip derives from it |
| Device-px rounding of a rect, twice | `pane-overlay.ts:322-328`, `use-pane-rect-sync.ts:264-267` | `toDevice()` in `anchorRect.ts`, used by both |
| The same inset condition in CSS px and device px | `use-pane-rect-sync.ts:282,295` | one function, two units from one result |
| Observer wiring (ResizeObserver, style mutation, window resize, hidden-tab test) written three times | `pane-overlay.ts:467-474,592-619`, `pane-overlay-auto.ts:107-121` | out of scope here; noted for a follow-up, since the attached panel needs none of it |
| "Is this overlay hidden" decided differently in three places | `pane-overlay.ts:459,583`, `pane-overlay-auto.ts:81-88` | same, follow-up |
| Tag drawn twice (DOM and in-page) with copied colours | `pane-size-badge.tsx:41-47`, `size_badge.rs` | one DOM panel |
| Dual registration (`data-pane-overlay` and `usePaneOverlay`) | `browser-view.tsx:313`, `anchored-popover.tsx:230,296` | out of scope |

A panel primitive spec exists (`SPEC_UI_PANEL_PRIMITIVE_2026_10_29`), of which only the `Tag` family is built. `PanePanel`
is the positioning and cutting half only; its look comes from the tokens the tag already uses (`menu-frame`, the border,
the mono face), and it is a candidate to become the `docked`/`floating` kind's home when that primitive is built. It is
not a second panel visual.

## 9. Tests

1. **Pure** (`anchorRect.test.ts`): `panelRect` for every anchor at scales 1, 1.25, 1.5, 1.75, 2, 3; the box is never
   smaller than the panel's CSS size; start floored and end ceiled; the hole is the box clipped to the page; a panel
   wholly outside the page gives no hole; a zero or negative page gives none; a panel larger than the page is clipped.
2. **Frontend** (`PanePanel.test.tsx`, `pane-panel-registry.test.ts`, `use-pane-rect-sync` tests): the rect message carries
   the hole in `hole` mode and the shortened page in `strip` mode and nothing in neither; `panePanelMode()` by backend; a
   panel is removed on unmount and the next message carries no hole; the hole follows the frame when the pane moves
   (the rect and the hole come from one computation: assert they cannot disagree).
3. **Pixel probe** (the decisive test, run on each platform in section 10 phase 0 and kept as a script): a browser pane
   showing a page of one flat colour; the dev build driven with synthetic pointer events through one splitter drag
   (growing, then shrinking); a capture of the window at the display's rate. Assertions: in every frame the page's
   area is the page's colour except exactly the panel's box; the panel's box is the panel's colour; no frame has a band
   of page colour or of the pane's background beside the panel; the page's bottom edge is the pane's bottom edge.
   Run at 100%, 125%, 150%, 200%.
4. **Host** (Rust): region composition is a pure function of (pane size, holes) with tests for a hole at each corner, a
   hole larger than the pane, and several holes; a pane move with holes yields one region computed against the new
   origin. Windows: a test hook asks the pane's region (`GetRgnBox`, `PtInRegion` at the hole's corners and a point
   outside). macOS: the mask path's bounds. Linux/Views: the `pane_cut` result for the same cases.
5. **Perf**: `[perf] border-drag` with the panel on and off on a tab of four browser panes; no frame later than today's.

## 10. Phases and gates

- **Phase 0 (a lab; the operator's yes on narko, or run on the testbed hosts: Area54 Windows, starpower macOS, charlie
  Linux, which need only their custodians).** Build the pixel probe against current main and against the reverted hole
  attempt, on Windows child windows first. One run each, at two scales. Output: which of H1 to H5 is true, with frames.
  Gate: if H1 or H2 is true, section 6.3 is required, not optional; if only H3, the change is `panelRect` alone.
- **Phase 0 result (2026-12-05, Windows child windows, a dev build, 100% and 150%).** Run 1 on main: the page is short for exactly the frames the tag shows (the 32 px strip), as designed. Run 2 with the earlier hole attempt: a picture at the far end of a drag shows the red page to the pane's edge and the tag in a clean hole; the tag is present in one unbroken run of frames and the page never short, at both scales. So H1 and H2 are not seen on this backend, and **section 6.3 (the host applies a pane's holes with its move) is not needed there**. At 150% there is a 1 device-pixel fringe on the tag's edges: the earlier attempt rounded the origin and ceiled the size, while the browser paints each edge rounded to the grid. Phase 2 therefore cuts the box the browser paints (`paintBox`: each edge rounded), not a box snapped outward. Not seen: 125% and 200%, a fast drag on a quick window (the dev window was slow), and every other backend.
- **Phase 1.** `panelRect`, `PanePanel`, `panePanelMode`, the registry, the tests of sections 9.1 and 9.2, the strip as the
  fallback. Behaviour on screen unchanged on every backend (the strip is still used).
- **Phase 2.** Host change (6.3), the tests of 9.4, `hole` mode on for the child-window backend, probe passes.
- **Phase 3.** `hole` on macOS, Linux and Windows Views; the in-page copy deleted; look checks on macOS and Linux.

Each phase is its own PR; phases 2 and 3 may merge only with a green probe on the platform they enable.

## 11. Risks and what was not verified

- Windows child windows: `SetWindowRgn` on a window that the compositor also resizes can flicker; the probe must run at
  the display's rate to see it. The existing menus use the same call and show no such report.
- macOS: the mask's mouse-routing helper toggles the whole window's ignore-mouse state (`pane_hole_mask.rs:216,271`); a
  panel with `pointer-events: none` must not make the pane ignore the mouse. To test in phase 3.
- A panel over several panes at once (a tab-wide readout) is not covered: each panel belongs to one pane.
- Not read: the CEF fork's `set_clip_rects` itself; whether it carries a clip across a size change (the host sets
  `resend` for this, `views_clip.rs:188-189,249-259`, which is where a bug would show on Linux).
- The tag shows in every pane of a dragged tab. This keeps that (it is what the original design asked for), at the cost
  of one hole per browser pane; changing it to the dragged pane only is a separate decision.

## 12. Out of scope

The overlay registry's own duplication (menus, toasts); the transcript and pane-body hold; the native pane resize
architecture; a general panel visual (the UI panel primitive spec).
