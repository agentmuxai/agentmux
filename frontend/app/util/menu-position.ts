// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// Menu positioning framework — Phase 1 primitive.
//
// Implements SPEC_MENU_PAINTABLE_AREA_GUARD_2026_05_20 §5: one hook every
// DOM menu routes through so menus offset away from BOTH window edges and
// native browser-pane child windows (which paint above the host webview's
// DOM and would otherwise clip/occlude a menu placed "inside the window").
//
// Phase 1 ships the primitive only — nothing calls it yet except the unit
// tests. Migration of FlyoutMenu/Popover/etc. is Phase 2-3.

import {
    computePosition,
    flip,
    offset,
    shift,
    platform,
    size,
    type Placement,
    type Platform,
} from "@floating-ui/dom";
import type { JSX } from "solid-js";
import { isRegisteredPaneOverlay } from "@/app/platform/pane-overlay";

// ── Public types (spec §5) ──────────────────────────────────────────────────

interface MenuPositionRequest {
    /** Element rect, a raw DOMRect, or a click point. */
    anchor: HTMLElement | DOMRect | { x: number; y: number };
    /** Preferred side; flips to the opposite side of the anchor if it doesn't fit. */
    placement?: Placement;
    /** Minimum gap from the anchor and from any paintable edge. Default 8. */
    gutter?: number;
    /**
     * Cross-axis nudge (px) — shifts the menu perpendicular to its placement
     * side, exactly like Floating UI's `offset({ crossAxis })`. Default 0.
     */
    offsetCrossAxis?: number;
    /**
     * Alignment-axis nudge (px) — overrides {@link offsetCrossAxis} for aligned
     * (`*-start` / `*-end`) placements, like Floating UI's
     * `offset({ alignmentAxis })`. Default: unset (crossAxis applies).
     */
    offsetAlignmentAxis?: number;
    /** Treat native browser-pane rects as boundaries. Default true. */
    avoidNativePanes?: boolean;
    /**
     * Keep the menu inside this element's rect when it fits (a browser pane's
     * menus stay in their pane), and inside the window when it doesn't. Never
     * flips above the anchor. Default: the window only.
     * SPEC_BROWSER_PANE_THIN_BAR_AND_MENUS_IN_PANE_2026_10_18.md §5.
     */
    containWithin?: HTMLElement;
    /**
     * With `containWithin`: open from the side the anchor is on, `-start` in
     * the container's left half and `-end` in its right half, so a button at
     * the right edge opens its menu leftward. An `-end` menu lines its right
     * edge up with the container's right edge, not the button's.
     */
    alignToAnchorSide?: boolean;
    /**
     * With `containWithin`: when there is no room below the anchor but more above, open above it (a row near the bottom of a pane).
     * Such a panel never slides over its anchor. Off by default: above a pane's bar is its header.
     */
    flipAbove?: boolean;
}

export interface MenuPositionResult {
    /** position:fixed + left/top — the computed offset, applied. */
    style: JSX.CSSProperties;
    /** Side chosen after any flip. */
    placement: Placement;
    /** Cap when the menu is taller than the free space (internal scroll). */
    maxHeight: number;
    /** Cap when the menu is wider than the free space. */
    maxWidth: number;
    /** For a contained menu above its anchor: the height it was placed for, which the one shown may not have yet. */
    height?: number;
}

const DEFAULT_GUTTER = 8;
/** Space kept between a contained menu and its container's bottom edge. Its
 *  sides line up with the container's own edges. */
const CONTAIN_MARGIN = 4;
/** Room below the anchor a contained menu needs to open below it and scroll in what is left (or less, if the menu is
 *  shorter). With less, it uses the container's whole height instead: it slides up over its anchor, and scrolls only
 *  if it is taller than the container. It never runs past the container's bottom. */
const CONTAIN_MIN_ROOM = 240;

// ── Native-pane rectangles (spec §5.3) ───────────────────────────────────────

/**
 * Rectangles of native child windows that paint ABOVE the host webview's DOM.
 *
 * Browser panes are `CefBrowserView` instances — native OS child windows, not
 * iframes — so a DOM menu overlapping one is drawn behind it. Editor panes are
 * CodeMirror rendered into a DOM `<div>` inside the webview (verified against
 * `frontend/app/view/editor/editor-view.tsx`: `new EditorView({...})` with
 * `@codemirror/*` extensions), so they do NOT occlude DOM menus and are NOT
 * included here.
 *
 * Geometry source: the layout reducer tracks per-block node *sizes*, but not
 * directly the on-screen client rects in DOM-pixel space. The browser pane's
 * own resize path (`browser-view.tsx`) derives its rect from a stable
 * `.browser-placeholder` element via `getBoundingClientRect()`. We mirror that:
 * query every `.browser-placeholder` in the document and measure it. This is
 * the exact rect the host already syncs to the native HWND, so it is the
 * authoritative on-screen geometry. Measured once per menu-open (cheap — a
 * tab rarely has more than ~6 panes; spec §10 risk row 5).
 */
export function getNativePaneRects(): DOMRect[] {
    if (typeof document === "undefined") return [];
    const rects: DOMRect[] = [];
    // `.browser-placeholder` is the wrapper div whose getBoundingClientRect()
    // browser-view.tsx feeds to `browser_pane_resize` — i.e. the live pane rect.
    const panes = document.querySelectorAll<HTMLElement>(".browser-placeholder");
    panes.forEach((el) => {
        const r = el.getBoundingClientRect();
        // Skip zero-area placeholders (pane not yet created / detached tab).
        if (r.width > 0 && r.height > 0) rects.push(r);
    });
    return rects;
}

// ── Paintable area (spec §5.1 step 3, §10 risk row 1) ────────────────────────

function makeRect(x: number, y: number, width: number, height: number): DOMRect {
    // DOMRect.fromRect isn't in every jsdom build — construct a plain rect.
    return {
        x,
        y,
        width,
        height,
        top: y,
        left: x,
        right: x + width,
        bottom: y + height,
        toJSON() {
            return { x, y, width, height };
        },
    } as DOMRect;
}

function intersects(a: DOMRect, b: DOMRect): boolean {
    return a.left < b.right && a.right > b.left && a.top < b.bottom && a.bottom > b.top;
}

function area(r: DOMRect): number {
    return Math.max(0, r.width) * Math.max(0, r.height);
}

/**
 * The window viewport minus native-pane rects, plus the largest inscribed
 * axis-aligned free rectangle.
 *
 * floating-ui's `boundary` accepts a single rect, but "viewport minus N panes"
 * is generally not one rect (spec §10 risk row 1). Heuristic for v1: take the
 * bounding union of all panes, then test the four viewport sub-regions around
 * that union (the strips above / below / left / right of the union) plus the
 * full viewport when no pane intersects it; pick the largest free one. This is
 * an approximation — it does not find the true maximal empty rectangle — but it
 * is correct for the common AgentMux layouts (panes tiled against an edge) and
 * cheap. The §5.1-step-5 residual check (Phase 2+) catches leftover overlap.
 */
export function getPaintableArea(): { rects: DOMRect[]; largestFreeRect: DOMRect } {
    const vw = typeof window !== "undefined" ? window.innerWidth : 0;
    const vh = typeof window !== "undefined" ? window.innerHeight : 0;
    const viewport = makeRect(0, 0, vw, vh);
    const rects = getNativePaneRects();

    // No panes — the whole viewport is paintable.
    if (rects.length === 0) {
        return { rects, largestFreeRect: viewport };
    }

    // Bounding union of every pane rect, clamped to the viewport.
    let uL = Infinity, uT = Infinity, uR = -Infinity, uB = -Infinity;
    for (const r of rects) {
        uL = Math.min(uL, r.left);
        uT = Math.min(uT, r.top);
        uR = Math.max(uR, r.right);
        uB = Math.max(uB, r.bottom);
    }
    uL = Math.max(0, uL);
    uT = Math.max(0, uT);
    uR = Math.min(vw, uR);
    uB = Math.min(vh, uB);

    // Candidate free strips around the pane union.
    const candidates: DOMRect[] = [
        makeRect(0, 0, vw, uT), // strip above the union
        makeRect(0, uB, vw, vh - uB), // strip below the union
        makeRect(0, 0, uL, vh), // strip left of the union
        makeRect(uR, 0, vw - uR, vh), // strip right of the union
    ];

    // Keep candidates that are non-degenerate and don't intersect any pane.
    let best = candidates[0];
    let bestArea = -1;
    for (const c of candidates) {
        if (c.width <= 0 || c.height <= 0) continue;
        if (rects.some((p) => intersects(c, p))) continue;
        const a = area(c);
        if (a > bestArea) {
            bestArea = a;
            best = c;
        }
    }

    // Fallback: panes cover every strip (e.g. a centered pane). Use the
    // viewport itself — Phase 2's residual check / shrink handles the rest.
    if (bestArea < 0) {
        return { rects, largestFreeRect: viewport };
    }
    return { rects, largestFreeRect: best };
}

// ── Anchor resolution (spec §5.1 step 1) ─────────────────────────────────────

function isPoint(a: MenuPositionRequest["anchor"]): a is { x: number; y: number } {
    return (
        typeof (a as { x?: unknown }).x === "number" &&
        typeof (a as { y?: unknown }).y === "number" &&
        typeof (a as { width?: unknown }).width !== "number"
    );
}

/** Resolve any anchor form to a DOMRect. Point → zero-size rect at x/y. */
function resolveAnchorRect(anchor: MenuPositionRequest["anchor"]): DOMRect {
    if (anchor instanceof HTMLElement) {
        return anchor.getBoundingClientRect();
    }
    if (isPoint(anchor)) {
        return makeRect(anchor.x, anchor.y, 0, 0);
    }
    return anchor as DOMRect;
}

// ── Core computation — exported for direct/test use ─────────────────────────

/** floating-ui accepts a virtual element exposing getBoundingClientRect. */
function virtualReference(rect: DOMRect): { getBoundingClientRect: () => DOMRect } {
    return { getBoundingClientRect: () => rect };
}

/**
 * Run the fixed floating-ui middleware stack (spec §5.1 step 2):
 * offset({mainAxis:gutter, crossAxis, alignmentAxis}) → flip() →
 * shift({padding:gutter}) → size().
 *
 * When `avoidNativePanes` is true, every overflow-detecting middleware uses the
 * paintable area's largest free rect as `boundary` — this is the line that
 * makes flip/shift offset away from native panes, not just window edges.
 *
 * Async because computePosition is async; callers (and tests) await it.
 */
export async function computeMenuPosition(
    request: MenuPositionRequest,
    floatingEl: HTMLElement,
): Promise<MenuPositionResult> {
    if (request.containWithin) return computeContainedPosition(request, request.containWithin, floatingEl);
    const gutter = request.gutter ?? DEFAULT_GUTTER;
    const avoidNativePanes = request.avoidNativePanes ?? true;
    const placement = request.placement ?? "bottom-start";

    const anchorRect = resolveAnchorRect(request.anchor);
    const reference =
        request.anchor instanceof HTMLElement
            ? request.anchor
            : virtualReference(anchorRect);

    // boundary: the paintable area's largest free rect when avoiding panes;
    // otherwise the raw window viewport. We pass an explicit Rect in both
    // cases (rather than leaning on floating-ui's default "clippingAncestors")
    // so overflow detection is deterministic — clippingAncestors walks the DOM
    // and is unreliable for a portal'd, not-yet-laid-out menu. A plain Rect is
    // a valid floating-ui Boundary.
    const viewportRect = makeRect(
        0,
        0,
        typeof window !== "undefined" ? window.innerWidth : 0,
        typeof window !== "undefined" ? window.innerHeight : 0,
    );
    const boundary = avoidNativePanes
        ? getPaintableArea().largestFreeRect
        : viewportRect;
    const overflowOpts = { boundary: { ...boundary } as DOMRect, padding: gutter };

    let maxHeight = typeof window !== "undefined" ? window.innerHeight : 0;
    let maxWidth = typeof window !== "undefined" ? window.innerWidth : 0;

    const computed = await computePosition(reference as Element, floatingEl, {
        strategy: "fixed",
        placement,
        middleware: [
            offset({
                mainAxis: gutter,
                crossAxis: request.offsetCrossAxis ?? 0,
                alignmentAxis: request.offsetAlignmentAxis,
            }),
            flip({ ...overflowOpts }),
            // A menu opened beside its anchor (a submenu: right-start, left-start) is flipped to the roomier side,
            // and when neither side has room for it (a narrow window) it slides across its anchor to stay inside
            // the window, covering the parent menu, rather than being cut off at the edge.
            shift({ ...overflowOpts, crossAxis: /^(left|right)/.test(placement) }),
            size({
                ...overflowOpts,
                apply({ availableWidth, availableHeight }) {
                    // Capture the free space so a too-tall/wide menu can scroll
                    // internally instead of being placed partly outside (§5.2
                    // step 1 — shrink).
                    maxHeight = Math.max(0, Math.floor(availableHeight));
                    maxWidth = Math.max(0, Math.floor(availableWidth));
                },
            }),
        ],
    });

    // A menu opened at a point (a right-click) that fits the window but not the room on either side of the point
    // slides up over the point to fit whole, as a native context menu does, instead of scrolling in what is left.
    let y = computed.y;
    let finalPlacement = computed.placement;
    if (anchorRect.width === 0 && anchorRect.height === 0) {
        const height = naturalHeight(floatingEl);
        if (height > maxHeight + 1 && height <= boundary.height - 2 * gutter) {
            y = slideToFit(boundary, anchorRect, height, gutter);
            maxHeight = Math.floor(height);
            finalPlacement = computed.placement.replace(/^top/, "bottom") as Placement;
        }
    }
    return {
        style: {
            position: "fixed",
            left: `${Math.round(computed.x)}px`,
            top: `${Math.round(y)}px`,
        },
        placement: finalPlacement,
        maxHeight,
        maxWidth,
    };
}

/** An element's own scale: its size on screen over its size in its own units (the chrome zoom, on an element that carries it). */
function screenScale(el: HTMLElement): number {
    const shown = el.getBoundingClientRect().height;
    return el.offsetHeight > 0 && shown > 0 ? shown / el.offsetHeight : 1;
}

/**
 * A menu's whole height in screen pixels, even when its own max-height has cut it to what showed. The zoom is on the
 * body inside the shell, not on the shell, so the body's content is scaled by the body's own scale.
 */
function naturalHeight(el: HTMLElement): number {
    const body = el.firstElementChild as HTMLElement | null;
    const shown = el.getBoundingClientRect().height;
    const content = body ? body.scrollHeight * screenScale(body) : el.scrollHeight * screenScale(el);
    return Math.max(shown, content);
}

/**
 * A menu's height were its room not capping it. A panel is capped by an inline max-height on itself or on the body in
 * it, so its own measure is then the cap, and measured capped it looks as if it fits where it was squeezed into. The cap
 * is lifted for the measure and put back before anything is painted; a cap from a style sheet still counts.
 */
function uncappedHeight(el: HTMLElement): number {
    const capped = [el, el.firstElementChild]
        .filter((e): e is HTMLElement => e instanceof HTMLElement && e.style.maxHeight !== "")
        .map((e) => ({ e, max: e.style.maxHeight, scrolled: e.scrollTop }));
    for (const { e } of capped) e.style.maxHeight = "";
    const height = el.scrollHeight;
    for (const { e, max, scrolled } of capped) {
        e.style.maxHeight = max;
        e.scrollTop = scrolled;
    }
    return height;
}

/** The top of a menu of `height` opened at a point: just below it, or as far up as the menu needs to sit inside `boundary`. */
export function slideToFit(boundary: DOMRect, point: DOMRect, height: number, gutter: number): number {
    return Math.max(boundary.top + gutter, Math.min(point.bottom + gutter, boundary.bottom - gutter - height));
}

/** `side-start` or `side-end` by which half of `container` the anchor's centre is in. */
export function placementBySide(placement: Placement, anchor: DOMRect, container: DOMRect): Placement {
    const side = placement.split("-")[0];
    const centre = anchor.left + anchor.width / 2;
    return `${side}-${centre > container.left + container.width / 2 ? "end" : "start"}` as Placement;
}

/**
 * The boundary a contained menu is positioned in: the container (less a margin, and within the window) vertically,
 * always, so it never draws outside its pane; and horizontally on the axis the menu fits in, the window on one it
 * doesn't (too wide, it keeps its anchored edge and runs past the container on the far side).
 */
function containedBoundary(
    container: DOMRect,
    viewport: DOMRect,
    menu: { width: number },
): DOMRect {
    const left = Math.max(viewport.left, container.left);
    const right = Math.min(viewport.right, container.right);
    const top = Math.max(viewport.top, container.top);
    const bottom = Math.min(viewport.bottom, container.bottom - CONTAIN_MARGIN);
    const fitsAcross = menu.width <= right - left;
    const l = fitsAcross ? left : viewport.left;
    const r = fitsAcross ? right : viewport.right;
    return makeRect(l, top, r - l, Math.max(0, bottom - top));
}

/** Whether there is room below the anchor to open below it, in the room that is there (a menu shorter than the minimum needs only its own height). */
function fitsBelowAnchor(boundary: DOMRect, anchor: DOMRect, menu: { height: number }, gutter: number): boolean {
    return boundary.bottom - (anchor.bottom + gutter) >= Math.min(CONTAIN_MIN_ROOM, menu.height);
}

/**
 * Where a contained menu goes, and how tall it may be, when there is not room to open below its anchor: it keeps
 * its natural height if the container is tall enough, starting under the anchor and sliding up over it as far as it
 * must; if the container is shorter than the menu it takes the container's whole height (and scrolls). Either way it
 * stays inside the container, and not in a sliver of the room that is left under the anchor.
 */
function slideUpInside(boundary: DOMRect, anchor: DOMRect, menu: { height: number }, gutter: number): { top: number; maxHeight: number } {
    const height = Math.floor(Math.min(menu.height, boundary.height));
    const top = Math.max(boundary.top, Math.min(anchor.bottom + gutter, boundary.bottom - height));
    return { top, maxHeight: height };
}

async function computeContainedPosition(
    request: MenuPositionRequest,
    container: HTMLElement,
    floatingEl: HTMLElement,
): Promise<MenuPositionResult> {
    const gutter = request.gutter ?? DEFAULT_GUTTER;
    const anchorRect = resolveAnchorRect(request.anchor);
    const viewport = makeRect(0, 0, window.innerWidth, window.innerHeight);
    const containerRect = container.getBoundingClientRect();
    let placement = request.placement ?? "bottom-start";
    if (request.alignToAnchorSide) placement = placementBySide(placement, anchorRect, containerRect);
    // Opening leftward, the menu's right edge is the container's right edge
    // (the pane's border), not the button's: the anchor is stretched to it.
    const toPaneEdge = Math.max(anchorRect.width, containerRect.right - anchorRect.left);
    const reference = placement.endsWith("-end")
        ? virtualReference(makeRect(anchorRect.left, anchorRect.top, toPaneEdge, anchorRect.height))
        : request.anchor instanceof HTMLElement
          ? request.anchor
          : virtualReference(anchorRect);
    // The menu's own size, not its last capped one.
    const menu = { width: floatingEl.offsetWidth, height: uncappedHeight(floatingEl) };
    const boundary = containedBoundary(containerRect, viewport, menu);
    let maxHeight = viewport.height;
    let maxWidth = viewport.width;
    // The flip and the room are judged by the whole menu, not by what the last cap left showing: floating-ui is told its
    // whole height each time it measures it.
    let judged = 0;
    const whole: Platform = {
        ...platform,
        getDimensions: async (el) => {
            const shown = await platform.getDimensions(el);
            if (el !== floatingEl) return shown;
            judged = Math.max(shown.height, menu.height);
            return { width: shown.width, height: judged };
        },
    };
    // No flip unless asked: above a pane's bar is its header, and the button that opened it.
    const computed = await computePosition(reference as Element, floatingEl, {
        strategy: "fixed",
        placement,
        platform: whole,
        middleware: [
            offset({
                mainAxis: gutter,
                crossAxis: request.offsetCrossAxis ?? 0,
                alignmentAxis: request.offsetAlignmentAxis,
            }),
            // By the pane's edges, as the rest: a panel that fits the window below a row but not the pane opens above.
            ...(request.flipAbove ? [flip({ boundary: { ...boundary } as DOMRect, padding: 0, crossAxis: false, fallbackStrategy: "bestFit" })] : []),
            shift({ boundary: { ...boundary } as DOMRect, padding: 0 }),
            size({
                boundary: { ...boundary } as DOMRect,
                padding: 0,
                apply({ availableWidth, availableHeight }) {
                    maxHeight = Math.max(0, Math.floor(availableHeight));
                    maxWidth = Math.max(0, Math.floor(availableWidth));
                },
            }),
        ],
    });
    // Opening below with too little room there: use the container's height, not the sliver under the anchor. A panel
    // that may flip stays off its anchor instead, capped on the side with more room.
    let y = computed.y;
    let height: number | undefined;
    // Above the anchor it is held by its bottom edge, at the height its room leaves it.
    if (computed.placement.startsWith("top")) {
        maxHeight = Math.min(maxHeight, Math.floor(boundary.height));
        height = Math.min(judged, maxHeight);
        // A window or pane made shorter can leave the anchor under its bottom edge: the menu stays inside all the same.
        y = Math.min(y + judged - height, boundary.bottom - height);
    }
    if (!request.flipAbove && computed.placement.startsWith("bottom") && menu.height > 0 && !fitsBelowAnchor(boundary, anchorRect, menu, gutter)) {
        const fit = slideUpInside(boundary, anchorRect, menu, gutter);
        y = fit.top;
        maxHeight = fit.maxHeight;
    }
    return {
        style: { position: "fixed", left: `${Math.round(computed.x)}px`, top: `${Math.round(y)}px` },
        placement: computed.placement,
        maxHeight,
        maxWidth,
        height,
    };
}

// ── Dev-mode guard (spec §6.1) ───────────────────────────────────────────────

/** True only in dev builds. Vite static-replaces `import.meta.env.DEV`, so the
 *  whole guard body is dead-code-eliminated from release bundles. */
function isDevBuild(): boolean {
    try {
        return import.meta.env.DEV === true;
    } catch {
        return false;
    }
}

/** Elements that have already logged a violation this open — debounce so the
 *  guard logs at most once per element per open (spec §10 risk row 4). A
 *  WeakSet keeps no element alive past unmount. */
const guardedElements = new WeakSet<HTMLElement>();

/**
 * Dev-only runtime assertion (spec §6.1): one RAF after a menu opens, measure
 * its rect and confirm the whole body lands inside the paintable area — i.e.
 * within the window and not behind a native browser-pane child window. Any
 * violation is a `console.error` tagged `[menu-guard]` (surfaces via
 * `muxlog host '[menu-guard]'`).
 *
 * Zero-cost in release builds: the `isDevBuild()` gate is static-replaced to
 * `false` by Vite and the whole body is dropped. Callers still gate the call
 * site too so the RAF schedule itself is elided.
 *
 * @param el    the menu's floating DOM node
 * @param label short identifier for the menu surface, e.g. "flyout-menu"
 */
export function assertMenuInPaintableArea(el: HTMLElement, label: string): void {
    if (!isDevBuild()) return;
    if (typeof requestAnimationFrame === "undefined") return;
    requestAnimationFrame(() => {
        if (!el.isConnected) return;
        if (guardedElements.has(el)) return;

        const rect = el.getBoundingClientRect();
        // A not-yet-laid-out menu reports a zero rect — skip, RAF was too early.
        if (rect.width <= 0 || rect.height <= 0) return;

        const vw = typeof window !== "undefined" ? window.innerWidth : 0;
        const vh = typeof window !== "undefined" ? window.innerHeight : 0;

        const violations: string[] = [];

        // 1. Window edges.
        if (rect.left < 0) violations.push(`left edge (left=${Math.round(rect.left)})`);
        if (rect.top < 0) violations.push(`top edge (top=${Math.round(rect.top)})`);
        if (rect.right > vw) {
            violations.push(`right edge (right=${Math.round(rect.right)} > ${vw})`);
        }
        if (rect.bottom > vh) {
            violations.push(`bottom edge (bottom=${Math.round(rect.bottom)} > ${vh})`);
        }

        // 2. Native-pane rects — a menu overlapping one is drawn behind it,
        //    unless it is registered to punch a hole through the pane (the
        //    right-click context menu, which must open where the user clicked).
        for (const pane of isRegisteredPaneOverlay(el) ? [] : getNativePaneRects()) {
            if (intersects(rect, pane)) {
                violations.push(
                    `behind native pane (pane ${Math.round(pane.left)},` +
                        `${Math.round(pane.top)} ${Math.round(pane.width)}x` +
                        `${Math.round(pane.height)})`,
                );
            }
        }

        if (violations.length > 0) {
            guardedElements.add(el);
            // eslint-disable-next-line no-console
            console.error(
                `[menu-guard] "${label}" rendered outside the paintable area: ` +
                    violations.join("; ") +
                    ` — menu rect ${Math.round(rect.left)},${Math.round(rect.top)} ` +
                    `${Math.round(rect.width)}x${Math.round(rect.height)}`,
            );
        }
    });
}
