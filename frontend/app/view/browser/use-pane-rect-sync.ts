// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { panePanelMode } from "@/app/platform/pane-backend";
import { DEFAULT_STRIP_CSS, stripCssFor } from "@/app/platform/pane-panel-registry";
import { createEffect, createMemo, createSignal, on, onCleanup, onMount, type Accessor } from "solid-js";
import { getApi } from "@/util/app-api";
import { FLOATER_BROWSER_EDGE_INSET } from "@/app/workspace/floater-resize";
import { registerPaneRect, unregisterPaneRect } from "@/app/platform/pane-rect-registry";
import { paneReflowActive, notifyPaneReflow } from "@/app/platform/pane-anim";
import { dragRefreshTick, splitterDragActive } from "@/app/block/pane-body-hold";
import { usePaneTabVisibility } from "@/app/block/pane-tab-visibility";
import { focusManager } from "@/app/store/focusManager";
import { takePaneOpenTiming } from "@/app/store/pane-open-marks";
import type { BrowserViewModel } from "./browser-model";
import { afterDiscard } from "./hibernation";
import { paneRectBatcher } from "./pane-rect-batcher";
import { visibleRect } from "./pane-visible-rect";
import { observePaneElement } from "./pane-resize-observer";
import { logAddress } from "@/util/log-address";

/** How long a hidden pane parked at its real size settles before a discard:
 *  Chromium reports a page's scroll position to the browser about a second
 *  after it changes. */
const DISCARD_SETTLE_MS = 1500;

/** CSS px the native page stops short of the pane's bottom while a splitter is dragged, until the size tag has
 *  registered its own size (`stripCssFor`; the tag mounts a moment after the drag begins). The page is a native
 *  window above the DOM and would cover the tag otherwise
 *  (docs/reports/REPORT_PANE_SIZE_BADGE_HIDDEN_ON_BROWSER_PANES_RCA_2026_10_12.md). A rect inset, not an overlay
 *  clip: the rect is already sent every frame of a drag. */
export const SIZE_BADGE_STRIP_CSS = DEFAULT_STRIP_CSS;

/** The strip (CSS px) a pane's page leaves at its bottom during a drag: what its panels need, else the default. */
const stripFor = (blockId: string): number => stripCssFor(blockId) || SIZE_BADGE_STRIP_CSS;

/** `rect` (device px) without the bottom strip the size badge needs (`stripCss` CSS px). */
export function insetForSizeBadge(rect: PaneRect, dpr: number, stripCss: number = SIZE_BADGE_STRIP_CSS): PaneRect {
    return { ...rect, height: Math.max(1, rect.height - Math.round(stripCss * dpr)) };
}

/** The rect the native page takes while a splitter is dragged: where its pane is, but never larger than the
 *  pane was when the drag began. A pane that grows leaves the page at its starting size, with the pane's
 *  background around it (the page lays out once, on release, like every other pane's body); a pane that
 *  shrinks takes the page along, because the page is a native window above the DOM and would otherwise
 *  cover the next pane. `start` is the pane's size in device px when the drag began; none leaves `rect` as it is. */
export function holdRectDuringDrag(rect: PaneRect, start: { width: number; height: number } | null): PaneRect {
    if (!start || rect.width <= 0 || rect.height <= 0) return rect;
    return { ...rect, width: Math.min(rect.width, start.width), height: Math.min(rect.height, start.height) };
}

/** The page's hold for one splitter drag: the pane's size when the drag began, taken at the first rect of the drag
 *  and dropped when the drag ends. `apply` holds a rect in device px (holdRectDuringDrag); `sizeCss` is the held
 *  page's size in CSS px, rounded, from the placeholder's own rect. */
export function createDragHold(dragging: () => boolean, refresh?: () => number) {
    let start: { width: number; height: number } | null = null;
    let seen = refresh?.() ?? 0;
    return {
        apply(rect: PaneRect): PaneRect {
            if (!dragging()) {
                start = null;
                return rect;
            }
            // On each tick of the drag's refresh clock the page catches up with its pane (it lays out once more),
            // so a browser repaints during the drag at the pace the other panes' bodies do; between ticks it holds.
            const tick = refresh?.() ?? 0;
            if (tick !== seen) {
                seen = tick;
                start = null;
            }
            start ??= { width: rect.width, height: rect.height };
            return holdRectDuringDrag(rect, start);
        },
        sizeCss(r: { width: number; height: number }, dpr: number): { w: number; h: number } {
            const cap = dragging() ? start : null;
            return {
                w: Math.round(cap ? Math.min(r.width, cap.width / dpr) : r.width),
                h: Math.round(cap ? Math.min(r.height, cap.height / dpr) : r.height),
            };
        },
    };
}

/** After a splitter drag ends, ask for every pane's final rect to be sent again, a few times.
 *  The sync below sends a rect once and then skips it as unchanged; the host can miss an update
 *  that lands while a pane is mid-resize, and the pane then stays at its old size until another
 *  drag moves it ("it takes another drag to snap into place"). `resend` clears that memory and
 *  syncs. */
function resendAfterSplitterDrag(dragging: () => boolean, resend: () => void): void {
    createEffect(
        on(
            dragging,
            (now, was) => {
                if (now || !was) return;
                for (const ms of [0, 150, 600]) {
                    const timer = setTimeout(resend, ms);
                    onCleanup(() => clearTimeout(timer));
                }
            },
            { defer: true },
        ),
    );
}

export interface PaneRect {
    x: number;
    y: number;
    width: number;
    height: number;
}

export interface PaneRectSync {
    paneCreated: () => boolean;
    createPane: (url: string) => Promise<void>;
    syncPosition: () => void;
    paneRect: () => PaneRect;
    /** Where the native page is now, in CSS px of the window, or none while it is collapsed or not made. Reactive. */
    pageRectCss: Accessor<{ x: number; y: number; w: number; h: number } | undefined>;
}

/**
 * Which mount of a block's browser view owns its native page. The host keys
 * the page by block id, and a view can mount again before an earlier mount's
 * `browser_pane_create` returns (a split, a layout rebuild, a hot reload); the
 * host then answers the newer create with `create-already-live` and the newer
 * mount adopts the page. The LATEST mount to request it owns it: an older
 * mount must not close it on unmount or as a "finished after unmount" orphan,
 * or the newer mount is left with no page — a black pane
 * (REPORT_SYSINFO_PLOT_TYPE_AND_BROWSER_PREVIEW_VM_2026_09_25.md §2.4).
 */
const nativePaneOwners = new Map<string, symbol>();

/** Releases `token`'s claim on `blockId`'s native page; true when it still
 *  owned it, i.e. the caller should close the page. */
function releaseNativePane(blockId: string, token: symbol | null): boolean {
    if (token == null || nativePaneOwners.get(blockId) !== token) return false;
    nativePaneOwners.delete(blockId);
    return true;
}

/** What `usePaneRectSync` is given. */
interface PaneRectSyncParams {
    model: BrowserViewModel;
    placeholderRef: () => HTMLDivElement | undefined;
    windowLabel: string;
    diag: (msg: string) => void;
    /** The pane is hibernated: it has no native page until this turns false
     *  (SPEC_BROWSER_PANE_HIBERNATION_2026_10_20.md §4). */
    asleep?: Accessor<boolean>;
    /** A wake that needs no load: the page was alive (woken during the discard park, or
     *  its discard didn't happen), so no load will end the sleep. The view applies the
     *  same policy as for a loaded wake. Without it the sleep ends at once. */
    onWakeWithoutLoad?: () => void;
    /**
     * The page stays where it is, wherever its placeholder is drawn: an in-app drag has cut it away behind a
     * picture, and the live reflow moves the pane's tile under it (liveReflow.ts). A page that was resized to
     * every drop the drag passes over would lay itself out again each time, unseen. Hiding and showing still
     * go through (a tab switched under the drag); the real rect is sent once this turns false.
     */
    held?: Accessor<boolean>;
    /**
     * While `held` and this is true (a window resize), the page is not left where it was: each rect it is sent
     * is the held rect cut to where its pane is now, so it is never drawn outside its pane, and is hidden when
     * the two no longer meet. An in-app drag leaves this off: its hole hides the page before its tile moves.
     */
    keepInside?: Accessor<boolean>;
}

/** The part of `a` that is also in `b` (device px); an empty box when they do not meet. */
function intersectRects(a: PaneRect, b: PaneRect): PaneRect {
    const left = Math.max(a.x, b.x);
    const top = Math.max(a.y, b.y);
    const right = Math.min(a.x + a.width, b.x + b.width);
    const bottom = Math.min(a.y + a.height, b.y + b.height);
    if (right <= left || bottom <= top) return { x: 0, y: 0, width: 0, height: 0 };
    return { x: left, y: top, width: right - left, height: bottom - top };
}

/**
 * What the page is sent while it is held. Not held: the pane's rect. Held and kept inside (a window resize):
 * the rect it had when the hold began, cut to the pane's rect now. Held otherwise (an in-app drag): nothing
 * (`null`), the page stays where it is. A page with no real rect yet is sent the pane's rect, held or not.
 * `onRelease` is called when a cut hold ends, so the caller sends the pane's rect even if it equals the last one cut to.
 */
function createPageHold(keepInside: () => boolean, onRelease: () => void = () => {}) {
    let start: PaneRect | null = null;
    const release = (): void => {
        if (start != null) onRelease(); // the cut page is not at its pane's rect: the next sync must send it
        start = null;
    };
    return {
        /** True while a held page is being cut to its pane: the host is not told a new place for its hole. */
        holding: (): boolean => start != null,
        rect(held: boolean, paneRect: () => PaneRect, lastSent: PaneRect | null): PaneRect | null {
            if (!held) {
                release();
                return paneRect();
            }
            if (!keepInside()) {
                release();
                return lastSent && lastSent.width > 0 && lastSent.height > 0 ? null : paneRect();
            }
            if (start == null) {
                if (!lastSent || lastSent.width <= 0 || lastSent.height <= 0) return paneRect();
                start = lastSent;
            }
            return intersectRects(start, paneRect());
        },
    };
}

/**
 * The safety-net poll's step: not while a border is dragged. The observer and the drag's own catch-up
 * (`dragRefreshTick`) keep the page on its pane then, and this poll's rect read lays out a page the drag has just
 * made dirty, every 200 ms.
 */
function pollUnlessDragging(syncPosition: () => void): () => void {
    return () => {
        if (!splitterDragActive()) syncPosition();
    };
}

/**
 * Native browser-pane HWND settle on a layout change. `notifyPaneReflow()` opens a short window during which
 * the pane's placeholder rect is sampled again each frame and pushed to the host (`syncPosition` dedupes, so
 * unchanged frames are free), with one more after it closes, so the HWND lands exactly on the final rect.
 */
function settleOnPaneReflow(syncPosition: () => void): void {
    let frame: number | null = null;
    const sample = () => {
        syncPosition();
        if (paneReflowActive()) {
            frame = requestAnimationFrame(sample);
        } else {
            frame = null;
            syncPosition();
        }
    };
    createEffect(() => {
        if (paneReflowActive() && frame == null) frame = requestAnimationFrame(sample);
    });
    onCleanup(() => {
        if (frame != null) cancelAnimationFrame(frame);
    });
}

/**
 * The hold is over (`held` turned false): the page goes to where its pane is now, and once more a frame
 * later, when the tiles the drag had moved are back in their own places.
 */
function syncWhenReleased(held: Accessor<boolean>, syncPosition: () => void): void {
    createEffect(
        on(
            held,
            (now) => {
                if (now) return;
                syncPosition();
                const frame = requestAnimationFrame(syncPosition);
                onCleanup(() => cancelAnimationFrame(frame));
            },
            { defer: true },
        ),
    );
}

/** The mount that owns a block's native page closes it: its unsent rectangle goes, and the model is told it has no page. */
function closeOwnedPage(model: BrowserViewModel, windowLabel: string, rects: { forget(blockId: string): void }): void {
    rects.forget(model.blockId);
    model.setPageLive(false);
    getApi().browserPanes.close(model.blockId, windowLabel).catch(() => {});
}

/**
 * Syncs the native browser-pane HWND's position/size to this pane's
 * placeholder div, and owns pane creation. A native browser-pane HWND
 * can't be moved by CSS, so this polls (ResizeObserver + a safety-net
 * interval) and hands the window's `pane-rect-batcher` the placeholder's rect
 * whenever it changes, plus a settle loop after layout reflows
 * (docs/specs/SPEC_PANE_REFLOW_ANIMATION_2026_05_29.md).
 */
export function usePaneRectSync(params: PaneRectSyncParams): PaneRectSync {
    const { model, placeholderRef, windowLabel, diag } = params;
    const held = params.held ?? (() => false);
    const pageHold = createPageHold(params.keepInside ?? (() => false), () => { lastSentRect = null; });
    const [pageRectCss, setPageRectCss] = createSignal<{ x: number; y: number; w: number; h: number } | undefined>(undefined);
    // A memo, so the sleep effect below runs when the pane goes to sleep or
    // wakes, not each time the sleep record is rewritten (marking it kept).
    const asleep = createMemo(params.asleep ?? (() => false));
    // The tab's one visibility signal (Pane Tab contract Phase 3): the native
    // page is collapsed whenever the tab isn't "active".
    const visibility = usePaneTabVisibility(model.blockId);
    // Every pane in this window shares one host request per batch.
    const rects = paneRectBatcher(windowLabel, () => getApi().browserPanes);

    let stopObserving: (() => void) | null = null;
    let positionInterval: ReturnType<typeof setInterval> | null = null;
    // Last rect we actually sent to the host. syncPosition compares against
    // this and skips the IPC when nothing changed — without this gate the
    // safety-net interval fired browser_pane_resize 5x/sec even when the
    // pane was steady, visible as a 200ms DOM blink on every tick.
    let lastSentRect: PaneRect | null = null;
    // The last real-size rect the page was laid out at; and whether it is parked offscreen at it for a discard.
    let lastRealRect: PaneRect | null = null;
    let parkedForDiscard = false;
    // Reactive, so <Show when={!paneCreated()}> re-runs when the pane is created and hides the empty state.
    const [paneCreated, setPaneCreated] = createSignal(false);

    // getBoundingClientRect() returns CSS pixels (device-INdependent); CEF
    // and Win32 SetWindowPos expect physical / device pixels. Multiply by
    // devicePixelRatio to convert. On HiDPI displays (dpr > 1) the pane
    // would be mispositioned/missized without this.
    const dragHold = createDragHold(() => model.splitterDragging?.() ?? false, dragRefreshTick);
    const paneRect = (): PaneRect => {
        const r = visibleRect(placeholderRef()!, placeholderRef()!.getBoundingClientRect()).rect;
        const dpr = window.devicePixelRatio || 1;
        let x = Math.round(r.x * dpr);
        const y = Math.round(r.y * dpr);
        let width = Math.round(r.width * dpr);
        let height = Math.round(r.height * dpr);
        // Floating browser pane: the floater's frontend DOM owns an invisible
        // edge grab band for edge-resize, but this pane's web-content child is
        // a separate OS window layered on top of it — so inset the child by the
        // band depth on the three window-edge sides (left/right/bottom; the top
        // edge is over the 33px header, already frontend) to expose the band.
        // SPEC_FLOATING_PANE_EDGE_RESIZE.
        if (windowLabel.startsWith("floating-") && width > 0 && height > 0) { // an empty box stays hidden, not a 1x1 page
            const b = Math.round(FLOATER_BROWSER_EDGE_INSET * dpr);
            x += b;
            width = Math.max(1, width - 2 * b);
            height = Math.max(1, height - b);
        }
        const rect = { x, y, width, height };
        const held = dragHold.apply(rect);
        return model.splitterDragging?.() && panePanelMode() === "strip" ? insetForSizeBadge(held, dpr, stripFor(model.blockId)) : held;
    };

    /** CSS-pixel rect (same coordinate space as `getBoundingClientRect`
     *  on overlay elements). Stored in `pane-rect-registry` so
     *  `sendClip` can short-circuit when no overlay intersects a pane. */
    const paneRectCss = () => {
        const r = visibleRect(placeholderRef()!, placeholderRef()!.getBoundingClientRect()).rect;
        const { w, h } = dragHold.sizeCss(r, window.devicePixelRatio || 1);
        return {
            x: Math.round(r.x),
            y: Math.round(r.y),
            w,
            h: model.splitterDragging?.() && panePanelMode() === "strip" ? Math.max(1, h - stripFor(model.blockId)) : h,
        };
    };

    const syncPosition = () => {
        if (!placeholderRef() || !paneCreated() || model.closed || parkedForDiscard) return;
        // Collapse whenever the tab isn't visible (`usePaneTabVisibility`):
        // its window tab isn't displayed, or it's a kept-alive tab that isn't
        // its pane's active one. The placeholder's rect can't tell:
        //
        // Inside an inactive workspace tab (content-visibility:hidden since
        // PR #3239 — workspace.tsx), the placeholder's getBoundingClientRect()
        // keeps returning its last-known REAL size — unlike the display:none
        // this replaced, which zeroed it, content-visibility:hidden does not
        // collapse a descendant with an explicit (non-content-derived) size.
        // Without this check, the safety-net interval below (every 200ms,
        // unconditional on visibility) keeps pushing that stale non-zero rect
        // to the host, which keeps the native browser-pane HWND/surface sized
        // and composited — invisible to any DOM-level fix (content-visibility,
        // pointer-events), since native panes composite ABOVE the DOM
        // entirely, independent of it. codex P1 on PR #3239.
        //
        // Same for a browser that is a kept-alive but INACTIVE pane tab
        // (pane-leaf-chrome keeps it mounted and only hides it with
        // `visibility`, which doesn't change this rect). Without this its
        // native page stayed drawn over whichever tab was active in the pane.
        const shown = visibility() === "active";
        const rect = shown ? pageHold.rect(held(), paneRect, lastSentRect) : { x: 0, y: 0, width: 0, height: 0 };
        if (rect == null) return; // held: the page stays where it is
        if (
            lastSentRect &&
            lastSentRect.x === rect.x &&
            lastSentRect.y === rect.y &&
            lastSentRect.width === rect.width &&
            lastSentRect.height === rect.height
        ) {
            return;
        }
        lastSentRect = rect;
        if (pageHold.holding()) return void rects.set(model.blockId, rect); // the hole stays where it was cut
        if (rect.width > 0 && rect.height > 0) lastRealRect = rect;
        rects.set(model.blockId, rect);
        // Keep the overlay-clip short-circuit registry in sync with the
        // host's actual HWND rect. Cheap (two property reads + a Map write).
        const css = paneRectCss();
        registerPaneRect(model.blockId, css);
        setPageRectCss(shown ? css : undefined);
    };

    syncWhenReleased(held, syncPosition);
    settleOnPaneReflow(syncPosition);

    // Set on unmount. `browser_pane_create` is async: if the view unmounts
    // (its tab switched away) while the create is still in flight, the
    // unmount's close is skipped (`paneCreated()` is still false), and the
    // native page would be created afterwards and never closed, left drawn
    // over whatever tab is active.
    let disposed = false;
    // This mount's claim on the block's native page (`nativePaneOwners`).
    let ownerToken: symbol | null = null;

    const createPane = async (url: string) => {
        if (!placeholderRef()) return;
        const token = Symbol(model.blockId);
        ownerToken = token;
        nativePaneOwners.set(model.blockId, token);
        try {
            diag(`createPane url=${logAddress(url, model.identityAtom?.())} window_label=${windowLabel}${takePaneOpenTiming(model.blockId)}`);
            await getApi().browserPanes.create(
                model.blockId,
                url || "about:blank",
                windowLabel,
                // A pane that can't be seen (a wake on hover, a tab loaded
                // hidden) is created collapsed, so its page never shows over
                // the tab that is; the first sync on show lays it out.
                visibility() === "active" ? paneRect() : { x: 0, y: 0, width: 0, height: 0 },
                {
                    // Only while an agent drives the pane: Take over ends the
                    // limit but leaves the meta key behind.
                    allowedOrigins: model.driverAgentAtom() ? model.allowedOriginsAtom() : undefined,
                    // The jar this tab browses as, fixed for its life.
                    identity: model.identityAtom(),
                },
            );
            if (disposed || asleep()) {
                if (releaseNativePane(model.blockId, token)) {
                    diag(`createPane finished after unmount — closing the orphan`);
                    getApi().browserPanes.close(model.blockId, windowLabel).catch(() => {});
                } else {
                    diag(`createPane finished after unmount — a newer mount owns the page, leaving it open`);
                }
                return;
            }
            setPaneCreated(true);
            model.setPageLive(true);
            diag(`paneCreated=true`);
            // The HWND is now live — open a fresh settle window in case the
            // layout changed while the async create was in-flight.
            notifyPaneReflow();
            registerPaneRect(model.blockId, paneRectCss());
            if (visibility() === "active") setPageRectCss(paneRectCss());
            // The page exists now, so it can take the keyboard: if this pane
            // is the selected one (opened with focus, e.g. `muxsh web`), move
            // the caret into it, as terminal/editor panes do on mount. This is
            // the one request for a new pane's keyboard: a giveFocus() before
            // this point asks the host for nothing (BrowserViewModel.giveFocus).
            // claimFocusOnMount skips a background tab's pane and a caret the
            // user already put in this pane's own URL bar.
            focusManager.claimFocusOnMount(model.blockId, () => model.giveFocus());
            // NOTE: does NOT call model.onLoad() here. Real load-finished
            // comes from the browser-pane-nav-state listener in
            // browser-model.ts. See
            // docs/specs/SPEC_BROWSER_PANE_LOADING_BRAIN_INDICATOR_2026_07_11.md §4.2.
        } catch (e) {
            model.onError(`Failed to create browser pane: ${e}`);
        }
    };

    onMount(() => {
        const ph = placeholderRef();
        if (ph) {
            // The window's one observer: this pane's rect is recorded and the window's batch
            // goes out in the rendering step that laid it out (pane-resize-observer.ts).
            stopObserving = observePaneElement(windowLabel, ph, syncPosition, rects.flushNow);
            positionInterval = setInterval(pollUnlessDragging(syncPosition), 200);
        }
        // macOS/Linux: after a JS-driven drag moves the floating pane window,
        // paneRect() returns the same client coords (unchanged by window
        // movement), so syncPosition's dedupe guard skips the re-send.
        // floating-pane-workspace.tsx dispatches "floating-pane-js-drag-ended"
        // after every JS-driven drag so we can clear the dedupe guard here.
        if (windowLabel.startsWith("floating-")) {
            const onJsDragEnded = (ev: Event) => {
                const detail = (ev as CustomEvent<{ label: string }>).detail;
                if (detail?.label !== windowLabel) return;
                lastSentRect = null;
                syncPosition();
            };
            window.addEventListener("floating-pane-js-drag-ended", onJsDragEnded);
            onCleanup(() => window.removeEventListener("floating-pane-js-drag-ended", onJsDragEnded));
        }
        const url = model.urlAtom();
        if (url && !asleep()) createPane(url);
    });

    // Hibernation: going to sleep discards the native page in place, or closes
    // it (its renderer ends); waking loads it again, or creates it from the
    // pane's address, with its jar. True while the page is discarded in place.
    let discarded = false;
    const closeNative = (why: string) => {
        if (!paneCreated()) return;
        diag(`close-native why=${why}`);
        unregisterPaneRect(model.blockId);
        discarded = false;
        if (releaseNativePane(model.blockId, ownerToken)) closeOwnedPage(model, windowLabel, rects);
        ownerToken = null;
        lastSentRect = null;
        setPageRectCss(undefined);
        setPaneCreated(false);
    };
    // Where the browser engine has the Discard API, sleep discards the page in
    // place instead: its renderer ends, the browser and its back/forward
    // history stay, and loading it again brings back its scroll position and
    // form contents. An engine without it, or a discard it refuses, closes.
    // One sleep at a time: a wake and a sleep again during the park below
    // must not start a second discard (it would be refused and close the page).
    let sleepInFlight = false;
    const wakeWithoutLoad = () => {
        if (params.onWakeWithoutLoad) params.onWakeWithoutLoad();
        else void model.endSleep(undefined).catch(() => {});
    };
    const sleepNative = async () => {
        if (!paneCreated() || discarded || sleepInFlight) return;
        sleepInFlight = true;
        try {
            await sleepNativeOnce();
        } finally {
            sleepInFlight = false;
        }
    };
    const sleepNativeOnce = async () => {
        // This view's claim on the native page. The host finds a page by block id, so if this
        // view unmounts and the same block mounts again while we wait, a discard sent from here
        // would hit the new mount's page. Check the claim is still ours before each step.
        const token = ownerToken;
        const stillOurs = () => !disposed && ownerToken === token && paneCreated();
        // A hidden pane is laid out at 0x0, where its page reflows into a
        // 14 px column and scrolls far down to keep its place; a discard then
        // keeps that offset, and the page comes back far down. Park it
        // offscreen at its last real size first, so it settles back where it
        // was and reports that before it is discarded.
        const real = lastRealRect;
        if (real && visibility() !== "active") {
            parkedForDiscard = true;
            lastSentRect = { x: -100_000, y: 0, width: real.width, height: real.height };
            rects.set(model.blockId, lastSentRect);
            await new Promise((done) => setTimeout(done, DISCARD_SETTLE_MS));
            parkedForDiscard = false;
            lastSentRect = null;
            if (!stillOurs()) return;
            if (!asleep()) {
                // Woken during the park: the page is alive and was never discarded, so it
                // will not load again, and the sleep record would never end (the card
                // waits for a load that does not come). The wake is done: end the sleep.
                syncPosition();
                wakeWithoutLoad();
                return;
            }
        }
        const r = await getApi().browserPanes.discard?.(model.blockId, "discard").catch(() => null);
        if (!stillOurs()) return;
        syncPosition();
        switch (afterDiscard(r, asleep())) {
            case "kept":
                discarded = true;
                diag(`discard-in-place`);
                void model.markSleepKept().catch(() => {});
                return;
            case "close":
                closeNative(r?.supported ? "asleep (discard refused)" : "asleep");
                // A record still "kept" from an earlier discard would promise history.
                void model.clearSleepKept().catch(() => {});
                return;
            case "load":
                // Woken while the discard was out: load it straight back.
                void getApi().browserPanes.discard?.(model.blockId, "load").catch(() => {});
                return;
            case "nothing":
                // Woken while the discard was out, and the discard didn't happen: the page is
                // alive and won't load again, so nothing else would end the sleep.
                wakeWithoutLoad();
                return;
        }
    };
    resendAfterSplitterDrag(() => model.splitterDragging?.() ?? false, () => { lastSentRect = null; syncPosition(); });
    createEffect(
        on(
            asleep,
            (isAsleep) => {
                if (isAsleep) {
                    void sleepNative();
                    return;
                }
                if (discarded && paneCreated()) {
                    discarded = false;
                    diag(`load-discarded`);
                    void getApi().browserPanes.discard?.(model.blockId, "load").catch(() => {});
                    return;
                }
                if (paneCreated()) return;
                const url = model.urlAtom();
                if (url) void createPane(url);
            },
            { defer: true },
        ),
    );

    // Re-sync when the tab's visibility changes (see syncPosition): hiding
    // or showing doesn't change the placeholder's geometry, so the
    // ResizeObserver can't see it, and waiting for the 200ms interval would
    // show a stale frame.
    createEffect(() => {
        visibility();
        if (placeholderRef()) syncPosition();
    });

    // A splitter drag starts or ends: leave (or give back) the size badge's
    // strip at once, even before the pointer moves. During the drag the rect is
    // re-sent every frame (ResizeObserver); a refresh tick lets the page catch up.
    createEffect(() => {
        model.splitterDragging?.(); dragRefreshTick();
        if (placeholderRef()) syncPosition();
    });

    onCleanup(() => {
        disposed = true;
        diag(`view-unmount paneCreated=${paneCreated()}`);
        // Drop from the overlay-clip short-circuit registry FIRST so a late
        // sendClip() doesn't see a stale rect for the closed pane.
        unregisterPaneRect(model.blockId);
        // Fire close IPC BEFORE disconnecting observers — the IPC flips the
        // backend pane to Closing, so any in-flight resize/focus/nav calls
        // that haven't reached the backend yet get no-op'd there instead of
        // racing a mid-destruction HWND. See SPEC_BROWSER_PANE_LIFECYCLE.md §5.
        if (paneCreated() && releaseNativePane(model.blockId, ownerToken)) {
            // Only the owner drops the unsent rect: a newer mount of this
            // block shares the key and may have queued its own.
            closeOwnedPage(model, windowLabel, rects);
        } else if (paneCreated()) {
            diag(`view-unmount — a newer mount owns the page, leaving it open`);
        }
        stopObserving?.();
        stopObserving = null;
        if (positionInterval) {
            clearInterval(positionInterval);
            positionInterval = null;
        }
    });

    return { paneCreated, createPane, syncPosition, paneRect, pageRectCss };
}
