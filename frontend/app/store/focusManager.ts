// Copyright 2025, Command Line Inc.
// Copyright 2025-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// SolidJS migration: Jotai derived atom → plain function (reactive when called inside SolidJS tracking context)

import { createEffect, createRoot, on } from "solid-js";
import { atoms, getApi } from "@/app/store/global";
import { pinnedLayoutModelInFocus } from "@/app/store/pin-focus";
import { pinnedPane } from "@/app/store/pin-state";
import { blockComponentModelMap } from "@/app/store/block-component-models";
import { modalsModel } from "@/app/store/modalmodel";
import { modalCovers } from "@/app/element/modal-stack";
import { gatingNodeIds, tabSwitching } from "@/app/store/tab-reveal";
import { caretInEditableOutsidePanes, focusedBlockId, userCaretInBlock } from "@/util/focusutil";
import { inputOwnerReport, userInThisWindow } from "@/app/store/input-owner";
import { onPaneOverlayReleased, overlayCoversPane } from "@/app/platform/pane-overlay";
import { getLayoutModelForStaticTab, getLayoutModelForTabById } from "@/layout/index";
import { focusHeldPlace, onClaimEnded } from "@/util/link-focus";

/**
 * How many animation frames `giveBlockFocus` keeps trying a pane whose input
 * isn't there yet (a view mounting fresh, a window tab still being revealed):
 * about a second. SPEC_FOCUS_FOLLOWS_SELECTION_2026_10_08.md R1.
 */
export const FOCUS_RETRY_FRAMES = 60;
/** A pointer press this recently means the user moved focus on purpose. */
const DELIBERATE_PRESS_MS = 300;
/**
 * How long the window-focus net waits before returning the caret: a click
 * that brings the window back fires `focus` before its own pointerdown
 * reaches the page.
 */
export const WINDOW_FOCUS_SETTLE_MS = 100;
/**
 * A window `focus` event this soon after the net gave the selection the caret is
 * the echo of that request, not the person coming back. Asking a browser pane for
 * the keyboard can bounce focus off the pane at once (its overlay can't take key
 * status, or the page gives it back), and the window's `focus` that follows would
 * ask again: a ten-a-second loop that showed as a page's focus flickering (a skip
 * link showing and hiding) and as a second window's click taken back (#50176,
 * #50179). A real return arrives after the person did something else, well past this.
 */
export const WINDOW_FOCUS_ECHO_MS = 1500;

/**
 * The most times the orphan net returns the caret within `ORPHAN_WINDOW_MS`. A pane closing needs one; more in a row
 * means something takes the caret away as fast as it is given, and asking again would never end (#52121).
 */
export const ORPHAN_RETURNS_MAX = 5;
const ORPHAN_WINDOW_MS = 1000;
/** When the orphan net last returned the caret. */
let orphanReturns: number[] = [];

function orphanReturnAllowed(): boolean {
    const now = performance.now();
    orphanReturns = orphanReturns.filter((at) => now - at < ORPHAN_WINDOW_MS);
    if (orphanReturns.length >= ORPHAN_RETURNS_MAX) return false;
    orphanReturns.push(now);
    if (orphanReturns.length === ORPHAN_RETURNS_MAX) console.warn("[focus] orphan: the caret keeps being taken away");
    return true;
}

/**
 * Every element of the pane is in a window tab that is kept laid out and not shown. Focus there is taken straight back
 * (tab-focus-guard.ts), so asking for it only starts a fight (#52121). The shown tab can run ahead of the committed
 * one, so the committed tab's selected pane can be such a pane.
 */
function paneInHiddenTab(blockId: string): boolean {
    if (typeof document.querySelectorAll !== "function") return false;
    const els = document.querySelectorAll(`[data-blockid="${CSS.escape(blockId)}"]`);
    return els.length > 0 && Array.from(els).every((el) => el.closest("[data-window-tab-hidden]") != null);
}

/** Forgets the caret still owed to the window tab just switched to (`focusShownTabSoon`). */
let dropShownTabFocus: (() => void) | null = null;

/** When a focus request last went out (`giveBlockFocus` past its early returns), for the echo check. */
let lastFocusRequestAt = Number.NEGATIVE_INFINITY;

/** Forget the last request (tests). */
export function resetFocusEchoGuard(): void {
    lastFocusRequestAt = Number.NEGATIVE_INFINITY;
    orphanReturns = [];
}

/** The layout whose selected pane the caret follows. The pinned pane is a pane of its own tab's layout and is drawn over
 *  the other tabs, so the showing tab's layout is not always the answer:
 *  - a selection change reported by the pinned pane's tab (`changed`) that selects the pinned pane is a click in it,
 *    whichever tab shows: the caret goes there, though it is still in the pane the person came from;
 *  - with no layout named, the caret stays with the pinned pane while the person works in it;
 *  - anything else follows the showing tab, as it always did. */
function caretLayoutModel(changed?: unknown) {
    const pane = pinnedPane();
    const home = pane ? getLayoutModelForTabById(pane.tabId) : undefined;
    if (pane && home && changed === home && home.focusedNode?.()?.id === pane.nodeId) return home;
    return (changed == null && pinnedLayoutModelInFocus()) || getLayoutModelForStaticTab();
}

class FocusManager {
    /** Reactive accessor — returns the currently focused blockId (or null). */
    get blockFocusAtom(): () => string | null {
        return () => {
            const layoutModel = getLayoutModelForStaticTab();
            if (!layoutModel) return null;
            const lnode = layoutModel.focusedNode?.();
            return lnode?.data?.blockId ?? null;
        };
    }

    setBlockFocus(_force = false) {
        this.refocusNode();
    }

    nodeFocusWithin(): boolean {
        return focusedBlockId() != null;
    }

    // Was a no-op (see SPEC_PANE_OPEN_FOCUS_ROUTING_2026_09_16.md §2d /
    // SPEC_PANE_SELECT_AUTOFOCUS_2026_09_22.md §2b) — every within-tab
    // pane-selection path (click, arrow-key nav, Cmd+1..9, pane creation)
    // already dispatches through here via the layout tree's FocusNode/
    // InsertNode/MagnifyNodeToggle reducer cases; it just never DID
    // anything. Delegating to refocusNode() is what actually moves the
    // caret for all of them in one place.
    requestNodeFocus(changed?: unknown): void {
        this.refocusNode(changed);
    }

    getFocusType(): "node" {
        return "node";
    }

    refocusNode(changed?: unknown) {
        // Never steal the caret from an open modal (command palette,
        // settings, etc.) — see SPEC_PANE_SELECT_AUTOFOCUS_2026_09_22.md §5.
        if (modalsModel.hasOpenModals()) return;
        const layoutModel = caretLayoutModel(changed);
        const lnode = layoutModel?.focusedNode?.();
        if (lnode == null || lnode.data?.blockId == null) return;
        layoutModel.focusNode(lnode.id);
        giveBlockFocus(lnode.data.blockId);
    }

    /**
     * The caret follows the selection: put it in the active tab's selected
     * pane (its active pane tab), unless the user has it somewhere on purpose.
     * Called whenever the selection changes for a reason other than the user
     * placing the caret: a pane or pane tab closing, a view swapping inside a
     * pane, a window tab becoming active, a modal closing over a pane that is
     * gone, and by the safety net when focus falls onto `<body>`.
     * `model`: the layout model whose selection changed; a background tab's
     * model is ignored. SPEC_FOCUS_FOLLOWS_SELECTION_2026_10_08.md R1.
     */
    ensureSelectionFocused(_reason: string, model?: unknown): void {
        // In the background, never: a browser pane's giveFocus() moves native
        // focus and can raise the window. The window's own focus event runs
        // this again when the user comes back.
        if (!windowHasFocus()) return;
        // The pinned pane the person is working in keeps the caret, whichever tab shows.
        const pinned = pinnedLayoutModelInFocus();
        if (pinned && (model == null || model === pinned)) return this.focusSelectionOf(pinned);
        const active = getLayoutModelForStaticTab();
        if (model != null && model !== active) return;
        this.focusSelectionOf(active);
    }

    /**
     * The caret goes to the selected pane of window tab `tabId`, which is being
     * shown ahead of the backend's commit (a warm tab swapped in from the switch
     * intent): the keys typed right after the click then land in the tab on
     * screen, not in the one just left. The same guards as
     * `ensureSelectionFocused`; the "tab-activated" net runs again once the
     * commit lands and finds the caret already there.
     * ANALYSIS_WINDOW_TAB_SWITCH_PAINT_2026_09_30.md §5.3.
     */
    focusShownTab(tabId: string): void {
        if (!windowHasFocus()) return;
        // A tab switch does not take the caret out of the pinned pane: the pane is on screen in the new tab too.
        this.focusSelectionOf(pinnedLayoutModelInFocus() ?? getLayoutModelForTabById(tabId));
    }

    /**
     * `focusShownTab` once the frame that shows the tab is drawn (focus() on a tab just shown reads layout), or at once
     * when a key comes first. The old tab's pane gives the caret up in the swap's own task, so a key typed before the
     * new one took it went nowhere; focused in the key's capture phase, the pane still gets its text (#52126).
     */
    focusShownTabSoon(tabId: string): void {
        dropShownTabFocus?.();
        const take = (): void => {
            // A later switch has its own: this one's frame and timer then do nothing.
            if (dropShownTabFocus !== drop) return;
            drop();
            this.focusShownTab(tabId);
        };
        const drop = (): void => {
            window.removeEventListener("keydown", take, true);
            dropShownTabFocus = null;
        };
        dropShownTabFocus = drop;
        window.addEventListener("keydown", take, true);
        requestAnimationFrame(() => setTimeout(take, 0));
    }

    private focusSelectionOf(active: LayoutModelLike): void {
        // A caret the user put in the tab-rename field, a search box outside
        // the panes, … stays there.
        if (caretInEditableOutsidePanes()) return;
        const blockId = active?.focusedNode?.()?.data?.blockId;
        if (blockId == null || modalInTheWay(blockId)) return;
        // A menu or popover open over a browser pane has the keyboard (the
        // host handed it back to the app when the hole opened). Giving the
        // page the keys again, as the window-focus net does ~100 ms after, left
        // Escape and the arrows going to the page and the menu open. The
        // caret comes back when the menu is released (installFocusFollowsSelection).
        if (overlayCoversPane(blockId)) return;
        // The model is passed on so a retry (and a press deferred to its end)
        // keeps checking the selection of the tab it was asked for, which is not
        // the committed tab while a warm tab is shown ahead of the backend.
        giveBlockFocus(blockId, active);
    }

    /**
     * Called from a pane's own onMount, once its focusable element (textarea,
     * CodeMirror view, xterm instance, …) is actually ready. Covers the case
     * `refocusNode()` cannot: a pane whose `giveFocus()` was attempted before
     * its view existed (creation, or switching into a tab whose pane hasn't
     * mounted yet) — see SPEC_PANE_SELECT_AUTOFOCUS_2026_09_22.md §3.
     *
     * Scoped to "is `blockId` the ACTIVE tab's currently-focused node" (not
     * just "focused within its own tab's tree") so a pane created or updated
     * in a background tab never steals focus from whatever the user is
     * actually looking at — see that spec's §5 constraint 1 and its analysis
     * of why `nodeModel.isFocused()` alone is not sufficient for this check.
     */
    claimFocusOnMount(blockId: string, giveFocus: () => boolean): void {
        if (modalsModel.hasOpenModals()) return;
        const layoutModel = getLayoutModelForStaticTab();
        const lnode = layoutModel?.focusedNode?.();
        if (lnode?.data?.blockId !== blockId) return;
        // A menu open over the pane holds the keyboard (see ensureSelectionFocused).
        if (overlayCoversPane(blockId) || paneInHiddenTab(blockId)) return;
        // A pane that finishes mounting after the user already clicked into
        // one of its inputs must not take the caret back.
        if (userCaretInBlock(blockId)) return;
        // A place a link just opened in the pane outranks the pane's own first field (util/link-focus.ts).
        if (focusHeldPlace(blockId)) {
            bringKeysToCaret(blockId);
            cancelFocusRetry();
            return;
        }
        // The pane took it: the frames still trying its target on its behalf would only ask again.
        if (viewTookFocus(blockId, giveFocus)) cancelFocusRetry();
    }
}

/** Bumped by every focus action, so a focus deferred past a frame can tell that a later one already ran. */
let focusActionEpoch = 0;

/**
 * Focus `blockId` once the shown frame has painted. The frame callback itself
 * still runs before paint, so the focus is the timer after it. The same guards
 * as `focusShownTab`: a blur, a caret outside the panes, a modal, or a menu
 * drops it, and so does `cancel` or any focus action in the gap.
 * `stillThere` is the caller's own check (the pane still active and focused).
 */
export function focusBlockAfterShown(blockId: string, stillThere: () => boolean): () => void {
    const epoch = focusActionEpoch;
    let cancelled = false;
    requestAnimationFrame(() => setTimeout(() => {
        if (cancelled || focusActionEpoch !== epoch || !stillThere()) return;
        if (!windowHasFocus() || caretInEditableOutsidePanes()) return;
        if (modalInTheWay(blockId) || overlayCoversPane(blockId)) return;
        if (!stillThere()) return;
        giveBlockFocus(blockId);
    }, 0));
    return () => {
        cancelled = true;
    };
}

/**
 * Put the caret in `blockId`'s default focus target — the view's
 * `giveFocus()`, else the block's hidden dummy input — UNLESS the user
 * already put it in a text-entry control inside that block. The single
 * implementation behind every "focus this pane" path (`refocusNode()` above,
 * block-component-registry's `refocusNode(blockId)`, block.tsx's click
 * handler) so they can't drift apart again: the reducer-driven path added by
 * #3519 was missing the "already focused within" check the click handler
 * had, and ate the first click on any input in an unselected pane
 * (SPEC_PANE_CLICK_THROUGH_INPUT_FOCUS_2026_09_23.md).
 */
export function giveBlockFocus(blockId: string, model?: LayoutModelLike): void {
    // Not even counted as a focus action: a pending retry for the pane on screen keeps going.
    if (paneInHiddenTab(blockId)) return;
    focusActionEpoch++;
    cancelFocusRetry();
    if (userCaretInBlock(blockId)) return;
    if (pressOnDraggable) {
        // A press on a tab of an unselected pane selects it: focusing its
        // input now, mid-press, stops Chromium from starting the drag, so the
        // first press would only select and a second one drag. The caret
        // comes when the press ends, if the pane is still the selection.
        afterPress = () => {
            if (selectedBlockId(model) === blockId) giveBlockFocus(blockId, model);
        };
        return;
    }
    lastFocusRequestAt = performance.now();
    if (focusBlockTarget(blockId)) return;
    // Nothing to type into yet: the block's dummy input keeps the keys in the
    // pane (its shortcuts work) instead of on <body>, and the target is tried
    // again on the next frames in case the view is still mounting.
    document.getElementById(`${blockId}-dummy-focus`)?.focus({ preventScroll: true });
    bringKeysToCaret(blockId);
    scheduleFocusRetry(blockId, model);
}

// A link's claim that ended without a place gives the pane its own default focus back (util/link-focus.ts F2, F5).
onClaimEnded((blockId) => giveBlockFocus(blockId));

/** A tab's layout model, as far as the selection is concerned. */
type LayoutModelLike = ReturnType<typeof getLayoutModelForStaticTab> | undefined;

/** The pane selected in `model`'s tab; the active tab's when no model is given. */
function selectedBlockId(model?: LayoutModelLike): string | undefined {
    return (model ?? getLayoutModelForStaticTab())?.focusedNode?.()?.data?.blockId;
}

/**
 * The block's focus target, in order: a place a link just opened in it (util/link-focus.ts); the view's
 * `giveFocus()`; else the first
 * visible element in the block marked `data-pane-focus` (a pane's main text
 * input, for views without a `giveFocus` of their own). True when one took it.
 */
function focusBlockTarget(blockId: string): boolean {
    if (focusHeldPlace(blockId)) {
        bringKeysToCaret(blockId);
        return true;
    }
    const viewModel = blockComponentModelMap.get(blockId)?.viewModel;
    if (viewTookFocus(blockId, () => viewModel?.giveFocus?.() === true)) return true;
    const el = paneFocusElement(blockId);
    if (el == null) return false;
    el.focus({ preventScroll: true });
    // Coming back to a pane selects what its filter or search still holds, so
    // typing replaces it (a click into the box itself places the caret instead:
    // giveBlockFocus leaves a caret the user put in the pane alone).
    if (el instanceof HTMLInputElement) el.select();
    bringKeysToCaret(blockId);
    return document.activeElement === el;
}

/** Run a view's own `giveFocus`. A browser pane's asks the host to give its page the keyboard; any other view's puts
 *  the caret in this document. */
function viewTookFocus(blockId: string, giveFocus: () => boolean): boolean {
    if (!giveFocus()) return false;
    if (blockComponentModelMap.get(blockId)?.viewModel?.viewType !== "browser") bringKeysToCaret(blockId);
    return true;
}

/**
 * The caret was put in pane `blockId`: ask the host for the app's keyboard if a browser pane's page has it. A document
 * without focus fires no focus event for the element that takes the caret, so block.tsx's `handleChildFocus`, which
 * asks on every other path, doesn't run, and what the person types for this pane goes to the web page (a terminal
 * opened from a menu over the page). Not while the person is in another window.
 */
function bringKeysToCaret(blockId: string): void {
    if (document.hasFocus() || !inputOwnerReport()?.active) return;
    if (document.activeElement?.closest<HTMLElement>("[data-blockid]")?.dataset.blockid !== blockId) return;
    const windowLabel = new URLSearchParams(window.location.search).get("windowLabel") ?? "main";
    getApi().reclaimWindowFocus(windowLabel).catch(() => {});
}

function paneFocusElement(blockId: string): HTMLElement | null {
    if (typeof document.querySelectorAll !== "function") return null;
    for (const el of document.querySelectorAll<HTMLElement>(`[data-blockid="${CSS.escape(blockId)}"] [data-pane-focus]`)) {
        const visible = typeof el.checkVisibility === "function" ? el.checkVisibility() : el.offsetParent != null;
        if (visible && !(el as HTMLInputElement).disabled) return el;
    }
    return null;
}

// The user is in this window, including while one of its browser panes has the
// keyboard (`document.hasFocus()` alone reads that as "elsewhere").
function windowHasFocus(): boolean {
    return userInThisWindow();
}

/**
 * A modal over the pane: one opened through `modalsModel`, or any `<Modal>`
 * whose lock region covers it (the pane-close confirmation is declarative and
 * only on the modal stack). A browser pane focused under it would take native
 * keyboard focus from the modal.
 */
function modalInTheWay(blockId: string): boolean {
    if (modalsModel.hasOpenModals()) return true;
    if (typeof document.querySelector !== "function") return false;
    const blockEl = document.querySelector(`[data-blockid="${CSS.escape(blockId)}"]`);
    return blockEl != null && modalCovers(blockEl);
}

function caretInOtherPane(active: Element, blockId: string): boolean {
    if (active.closest("[data-blockid]") == null) return false;
    const pane = document.querySelector(`[data-blockid="${CSS.escape(blockId)}"]`);
    return pane != null && !pane.contains(active);
}

/** A pointer press on a draggable element (a pane or document tab) is held. */
let pressOnDraggable = false;
/** The pane focus asked for during that press. */
let afterPress: (() => void) | null = null;

/**
 * Track presses on draggable elements, for `giveBlockFocus`. A press ends at
 * pointerup, at dragend, or (when the dragged element went away with the
 * drop, so its dragend reaches no listener) at the next move with no button
 * held. Installed at load: it must see the press before the pane's focus does.
 */
function trackDraggablePresses(): void {
    if (typeof document === "undefined") return;
    let dragging = false;
    const end = (): void => {
        if (!pressOnDraggable) return;
        pressOnDraggable = false;
        dragging = false;
        const run = afterPress;
        afterPress = null;
        run?.();
    };
    document.addEventListener(
        "pointerdown",
        (e) => {
            afterPress = null;
            dragging = false;
            pressOnDraggable = e.button === 0 && !!(e.target as Element | null)?.closest?.('[draggable="true"]');
        },
        true
    );
    document.addEventListener("dragstart", () => (dragging = true), true);
    // A drag starting cancels the pointer; only a cancel without one ends the press.
    document.addEventListener("pointercancel", () => !dragging && end(), true);
    document.addEventListener("pointerup", end, true);
    document.addEventListener("dragend", end, true);
    document.addEventListener("pointermove", (e) => e.buttons === 0 && end(), true);
}
trackDraggablePresses();

let focusRetry: number | null = null;

function cancelFocusRetry(): void {
    if (focusRetry != null && typeof cancelAnimationFrame === "function") cancelAnimationFrame(focusRetry);
    focusRetry = null;
}

/** Keep trying `blockId`'s target while it is still the selection and the caret is still parked. */
function scheduleFocusRetry(blockId: string, model?: LayoutModelLike): void {
    if (typeof requestAnimationFrame !== "function") return;
    let frames = FOCUS_RETRY_FRAMES;
    const tick = (): void => {
        focusRetry = null;
        if (--frames < 0) return;
        if (selectedBlockId(model) !== blockId) return;
        const active = document.activeElement;
        // Parked: on <body>, on this block's dummy, still in the pane the
        // selection just left (Cmd+, from a terminal opens Settings while the
        // caret is in the terminal), or on a window-chrome control that opened
        // it (the AgentMux logo menu's button). Not a text field outside the panes.
        const parked =
            active == null ||
            active === document.body ||
            active.id === `${blockId}-dummy-focus` ||
            caretInOtherPane(active, blockId) ||
            (active.closest("[data-blockid]") == null && !caretInEditableOutsidePanes());
        if (!parked || !windowHasFocus() || modalInTheWay(blockId) || overlayCoversPane(blockId)) return;
        if (paneInHiddenTab(blockId)) return;
        if (focusBlockTarget(blockId)) return;
        focusRetry = requestAnimationFrame(tick);
    };
    focusRetry = requestAnimationFrame(tick);
}

let followInstalled = false;

/**
 * Install once at startup. Two things no single close path can own:
 * - a window tab becoming active, however it happened (a click, a close that
 *   promoted a neighbour): its selected pane gets the caret, retried until the
 *   tab is revealed;
 * - the window regaining focus with the caret on <body> (the selection changed
 *   while AgentMux was in the background);
 * - a reveal gate lifting (a window tab or a pane held hidden while it
 *   mounts): a view inside a hidden container reports that it took focus,
 *   but Chromium can't focus it, so the caret stayed on <body>;
 * - the safety net: when focus leaves an element inside a pane and lands on
 *   <body> (the focused element was removed or hidden: a pane, a pane tab or a
 *   drawer closing), and the user didn't just press the pointer anywhere (a
 *   press on pane text blurs the composer too, and the caret must not jump
 *   back mid-selection), the caret goes back to the selection. Logged, so a
 *   path that relies on the net can be found and wired properly.
 * SPEC_FOCUS_FOLLOWS_SELECTION_2026_10_08.md R1, R2.
 */
export function installFocusFollowsSelection(): void {
    if (followInstalled || typeof document === "undefined") return;
    followInstalled = true;
    let lastPressAt = Number.NEGATIVE_INFINITY;
    let presses = 0;
    document.addEventListener(
        "pointerdown",
        () => {
            lastPressAt = performance.now();
            presses++;
        },
        true
    );
    window.addEventListener("focus", () => {
        // The click that brought the window back decides where the caret
        // goes. On macOS a browser pane holds the keyboard in a window of its
        // own: a click in the app hands it back, and this event lands before
        // that click does. Returning the caret to the selection right away
        // gave the browser pane (still selected at that instant) the keyboard
        // again, and typing into the pane just clicked went nowhere.
        const pressesAtFocus = presses;
        setTimeout(() => {
            const active = document.activeElement;
            if (active != null && active !== document.body) return;
            if (presses !== pressesAtFocus) return;
            // The echo of a request that just went out: not a return to the window. Only a request
            // that was really made counts (the checks in `ensureSelectionFocused` can return
            // without asking), so a genuine return is never dropped for a request that didn't go.
            if (performance.now() - lastFocusRequestAt < WINDOW_FOCUS_ECHO_MS) return;
            focusManager.ensureSelectionFocused("window-focus");
        }, WINDOW_FOCUS_SETTLE_MS);
    });
    document.addEventListener(
        "focusout",
        (e) => {
            const from = e.target as Element | null;
            if (e.relatedTarget != null || !from?.closest?.("[data-blockid]")) return;
            requestAnimationFrame(() => {
                const active = document.activeElement;
                if (active != null && active !== document.body) return;
                if (!windowHasFocus()) return; // the window lost focus: not an orphan
                if (performance.now() - lastPressAt < DELIBERATE_PRESS_MS) return;
                if (!orphanReturnAllowed()) return;
                console.info("[focus] orphan: caret fell to <body>; returning it to the selection");
                focusManager.ensureSelectionFocused("orphan");
            });
        },
        true
    );
    // The menu or popover over a browser pane went away: the keyboard it held
    // goes back to the selection, which the check above deferred.
    // Only when nothing owns the caret: a closing modal puts it back on its
    // opener first (modal.tsx), and that stays.
    onPaneOverlayReleased(() => {
        const active = document.activeElement;
        if (active == null || active === document.body) focusManager.ensureSelectionFocused("overlay-closed");
    });
    const afterReveal = (): void => {
        requestAnimationFrame(() => {
            const active = document.activeElement;
            if (active == null || active === document.body) focusManager.ensureSelectionFocused("revealed");
        });
    };
    createRoot(() => {
        createEffect(
            on(
                () => atoms.activeTabId(),
                () => requestAnimationFrame(() => focusManager.ensureSelectionFocused("tab-activated")),
                { defer: true }
            )
        );
        createEffect(
            on(tabSwitching, (switching, was) => {
                if (was && !switching) afterReveal();
            })
        );
        createEffect(
            on(gatingNodeIds, (now, before) => {
                if (before != null && now.size < before.size) afterReveal();
            })
        );
    });
}

export const focusManager = new FocusManager();
