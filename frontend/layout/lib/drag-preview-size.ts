// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { pressOnControl } from "@/app/util/press-on-control";


/**
 * Size of the drag "ghost" — the native drag image you hold while dragging a
 * pane out of the tiled layout.
 *
 * Shared by all three platform TileLayout implementations
 * (`TileLayout.{win32,linux,darwin}.tsx`), which previously each hard-coded an
 * identical `DragPreviewWidth/Height = 300`. One definition rather than three
 * copies that agree today and drift later.
 *
 * **Why not the pane's literal size.** The obvious reading of "make the ghost
 * match the pane" is to use its full rect, but a ghost at true pane size
 * occludes the drop targets it is being aimed at — drag a half-screen pane and
 * you are holding a half-screen image over the split indicators and tab strip
 * you are trying to hit. It makes the drag harder, not more informative, and
 * `toPng` cost scales with area on a path that runs on every header hover.
 *
 * So: the pane's **aspect ratio**, scaled to fit a bounding box. A wide
 * terminal reads as wide, a tall pane reads as tall, and it stays out of the
 * way. The fixed 300×300 square this replaces was the thing that actually
 * looked wrong — every pane was held as a square regardless of its shape.
 */

/** Longest edge of the ghost, in CSS px. */
export const DRAG_PREVIEW_MAX_PX = 360;

/**
 * Shortest edge floor, in CSS px. An extreme aspect ratio (a very wide, short
 * pane) would otherwise scale to a sliver a few px tall that reads as a line
 * rather than a pane.
 *
 * Bounded by the pane's own dimension, so it can only ever undo part of a
 * shrink — it never enlarges an axis past its real size.
 */
export const DRAG_PREVIEW_MIN_PX = 96;

/**
 * Used when the source element can't be measured (not yet mounted, or a
 * degenerate 0×0 rect). Square, matching the previous fixed behaviour — the
 * honest answer when the real shape is unknown.
 */
export const DRAG_PREVIEW_FALLBACK: DragPreviewSize = { width: 300, height: 300 };

export type DragPreviewSize = { width: number; height: number };

/**
 * Scale `rect` down to fit within `DRAG_PREVIEW_MAX_PX` on its longest edge,
 * preserving aspect ratio.
 *
 * Never scales UP, on **either** axis: a pane already smaller than the box is
 * shown at its own size, since enlarging it would misrepresent what is being
 * dragged and blur the rasterised image. That applies to the short-edge floor
 * too — see the `Math.min(w, …)` clamp below.
 */
export function computeDragPreviewSize(rect: DragPreviewSize | null | undefined): DragPreviewSize {
    if (!rect || !Number.isFinite(rect.width) || !Number.isFinite(rect.height)) {
        return DRAG_PREVIEW_FALLBACK;
    }
    const w = Math.round(rect.width);
    const h = Math.round(rect.height);
    if (w <= 0 || h <= 0) {
        return DRAG_PREVIEW_FALLBACK;
    }

    // `Math.min(1, …)` is the never-scale-up rule.
    const scale = Math.min(1, DRAG_PREVIEW_MAX_PX / Math.max(w, h));
    const scaled = { width: Math.round(w * scale), height: Math.round(h * scale) };

    // Raise a collapsed edge back to the floor, but never past the pane's own
    // size. Both clamps are load-bearing:
    //
    //   `Math.max(…, floor)` rescues a genuine downscale sliver — a 4000x128
    //   pane scales to 360x12, which reads as a line rather than a pane, so
    //   the short edge is lifted to 96 and aspect ratio is deliberately broken.
    //
    //   `Math.min(w, …)` keeps the never-scale-up promise. Without it a 50x30
    //   pane (already inside the box, so scale === 1) came back as 96x96 —
    //   bigger than the thing being dragged, contradicting this function's own
    //   docstring. It also removes a discontinuity at the cap: 360x40 and
    //   361x40 now both yield 360x40 rather than jumping to 360x96.
    //
    // The floor is itself capped by MAX so the two constants cannot invert.
    const floor = Math.min(DRAG_PREVIEW_MIN_PX, DRAG_PREVIEW_MAX_PX);
    return {
        width: Math.min(w, Math.max(scaled.width, floor)),
        height: Math.min(h, Math.max(scaled.height, floor)),
    };
}

/**
 * Cursor grab-point offsets for `nativeSetDragImage`.
 *
 * MUST be computed from the size the image was actually rasterised at, not
 * from a nominal constant — if the two disagree the ghost visibly detaches
 * from the cursor. That is why `TileLayout.*` stores the size alongside the
 * cached image rather than recomputing it at drag-start.
 *
 * Preserves the original `+ 10` nudge so the ghost sits slightly below-right
 * of the cursor instead of directly under it.
 */
export function dragPreviewCursorOffset(size: DragPreviewSize, dpr: number): { x: number; y: number } {
    const ratio = Number.isFinite(dpr) && dpr > 0 ? dpr : 1;
    return {
        x: (size.width * ratio - size.width) / 2 + 10,
        y: (size.height * ratio - size.height) / 2 + 10,
    };
}

/**
 * Which image a pane's drag shows. A minimized pane (a chip) is dragged as itself: its header,
 * given to `setDragImage` directly, so the ghost is the chip at its size and is ready at once. Any
 * other pane shows its cached ghost only if that was drawn at the size the pane has now: one
 * drawn before a minimize, a restore or a resize would show the pane as it was, so the header is
 * used instead (the ghost is redrawn asynchronously and a quick drag can start before it is).
 * SPEC_DRAG_MINIMIZED_PANES_2026_10_20.md §3 A.
 */
export function dragImageChoice(
    minimized: boolean,
    cached: DragPreviewSize | null | undefined,
    now: DragPreviewSize
): "cached" | "header" {
    if (minimized || !cached) return "header";
    return cached.width === now.width && cached.height === now.height ? "cached" : "header";
}

/** Where the cursor holds a header used as the drag image: the point the drag started from, inside it. */
export function headerGrabOffset(
    rect: { left: number; top: number; width: number; height: number },
    at: { clientX: number; clientY: number } | undefined
): { x: number; y: number } {
    if (!at) return { x: 10, y: 10 };
    const clamp = (v: number, max: number) => Math.min(Math.max(0, v), Math.max(0, max));
    return { x: clamp(at.clientX - rect.left, rect.width), y: clamp(at.clientY - rect.top, rect.height) };
}

/**
 * How long the pointer must rest on a pane's header before its drag ghost is
 * rasterised. `toPng` of a pane costs ~170 ms of main thread
 * (SPEC_AGENT_OPEN_LATENCY_2026_09_27.md F4), and it used to run the moment
 * the pointer entered any pane whose cached ghost was stale — every pane
 * after a layout change, e.g. opening an agent, as the pointer crossed them.
 * A pointer just passing through never pays for it now.
 */
export const DRAG_PREVIEW_HOVER_MS = 250;

/**
 * How long a press on a pane's header is held, with no drag started, before the drag ghost is rasterised. The raster
 * blocks the page's main thread for 100 to 260 ms, and a drag that starts inside that time starts late: its mouse moves
 * were all handled before its `dragstart`, so the operating system's drag begins with the pointer already still, and on
 * Windows it was ended by the system at once about half the time (a pane dragged 90 ms after the press did nothing).
 * Rasterised at the press itself, it ran across exactly the moment a drag starts. A resting hover has made the ghost
 * already for a drag that begins the usual way; one that starts before the ghost is ready shows the pane's header
 * (`dragImageChoice`). Longer than any drag's start, so a press that is going to drag never pays for it.
 */
export const DRAG_PREVIEW_PRESS_MS = 400;

/**
 * Run `rasterise` once the pointer has rested on the pane for `delayMs` (`enter`), or once a press on its header has been
 * held for `pressMs` with no drag started (`press`).
 *
 * The two waits are separate. A press never lets a hover's raster land while the button is down (that is the moment a drag
 * starts, and a raster then starts it late), so it sets the hover's wait aside with the time it had left; `release` (a click
 * that did not become a drag) gives the hover what was left, so a click on the header before the rest was over still ends
 * with the pane's picture ready for a drag that follows. `leave` (the pointer leaving, the drag's start, a cancelled pointer)
 * ends both.
 */
export function createDragPreviewIntent(
    rasterise: () => void,
    delayMs: number = DRAG_PREVIEW_HOVER_MS,
    pressMs: number = DRAG_PREVIEW_PRESS_MS
): { enter: () => void; leave: () => void; press: () => void; release: () => void; dispose: () => void } {
    let hoverTimer: ReturnType<typeof setTimeout> | undefined;
    let pressTimer: ReturnType<typeof setTimeout> | undefined;
    let hoverDueAt = 0;
    // What a hover had left when a press set it aside; undefined when no hover is waiting.
    let hoverLeft: number | undefined;
    let pressed = false;
    const stopHover = () => {
        if (hoverTimer !== undefined) clearTimeout(hoverTimer);
        hoverTimer = undefined;
    };
    const stopPress = () => {
        if (pressTimer !== undefined) clearTimeout(pressTimer);
        pressTimer = undefined;
    };
    const armHover = (ms: number) => {
        stopHover();
        hoverDueAt = Date.now() + ms;
        hoverTimer = setTimeout(() => {
            hoverTimer = undefined;
            hoverLeft = undefined;
            rasterise();
        }, ms);
    };
    const leave = () => {
        stopHover();
        stopPress();
        hoverLeft = undefined;
        pressed = false;
    };
    return {
        enter: () => {
            hoverLeft = delayMs;
            // With the button down a hover is not started: the press holds it until the release.
            if (pressed) stopHover();
            else armHover(delayMs);
        },
        leave,
        press: () => {
            if (hoverTimer !== undefined) hoverLeft = Math.max(0, hoverDueAt - Date.now());
            stopHover();
            stopPress();
            pressed = true;
            pressTimer = setTimeout(() => {
                pressTimer = undefined;
                hoverLeft = undefined;
                rasterise();
            }, pressMs);
        },
        release: () => {
            // Only a press that set a hover aside gives it back: a release over the header of a press that began elsewhere
            // (a button, the body) leaves a running hover to run.
            const wasPressed = pressed;
            pressed = false;
            stopPress();
            if (wasPressed && hoverLeft !== undefined) armHover(hoverLeft);
        },
        dispose: leave,
    };
}

/**
 * Whether `target` is in a pane's header, the only place a whole-pane drag starts from. A pointer resting anywhere else on
 * the pane (its body, where the person clicks and types) has no use for the drag ghost, and making it costs the main
 * thread 100 to 260 ms for a pane with much on screen.
 */
export function overPaneHeader(target: Element | null): boolean {
    return !!target?.closest?.('[data-role="block-header"]');
}

/**
 * What a whole-pane drag can't start from, though it sits in the header:
 * a Pane Tab pill (it has its own draggable) and the tab strip's "+".
 * Shared by the pane's `canDrag` and {@link pressCanStartPaneDrag}.
 */
export const PANE_DRAG_EXCLUDED = ".pane-tab, .pane-tab-strip-add";

/**
 * Could a press on `target` start a whole-pane drag — on the pane's header,
 * but not on a tab pill, "+" or a control (Minimize, Close, a menu button)? Only
 * then is it worth rasterising the ghost for a held press: switching tabs is a header
 * click too (#3940), and so is a click on Minimize (#48231).
 */
export function pressCanStartPaneDrag(target: Element | null): boolean {
    const header = target?.closest?.('[data-role="block-header"]');
    if (!target || !header) return false;
    // A press on one of the header's controls (Minimize, Close, a menu) is never a pane drag (`guardControlPress`), and
    // the picture it would start costs the click that is being made: the main thread is busy drawing it.
    return !target.closest(PANE_DRAG_EXCLUDED) && !pressOnControl(target, header);
}
