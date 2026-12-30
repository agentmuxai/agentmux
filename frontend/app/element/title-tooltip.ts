// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// One delegated listener that shows the shared tooltip for every element with a native `title=`
// (the browser's own waits 0.5 to 1 s and cannot be sped up). The first time the pointer rests on
// one, its `title` moves to `data-title-tip` and tooltip-timing.ts takes over. The label stays for
// assistive technology: `aria-label` on an element with no text, else `aria-description`.
// Opt out with `data-native-title`; option, optgroup and iframe keep their native title.
// An element with `data-hover-tip` (tip.ts) gets the same tooltip with no title to move: its label and
// its accessible name or description are already on it. (The status bar's own `data-tip` is a different
// tooltip, StatusBarTip.tsx, and is left alone.)

import { autoUpdate, computePosition, flip, offset, shift, type VirtualElement } from "@floating-ui/dom";
import { carryPaneScope } from "@/app/backdrop/overlay-scope";
import { hoverPanelMayOpen, onHoverPanelsBlocked } from "@/app/drag/drag-session";
import { tipHeldByMenu } from "@/app/util/menu-at-open";
import { isPrimaryButtonDown, isRestingAtPress } from "@/app/util/pointer-drag-state";
import { renderTipText } from "./tip-text";
import { claimOpen, HIDE_DELAY_MS, isWarm, releaseOpen, SHOW_DELAY_MS, type OpenTip } from "./tooltip-timing";
import "./anchored-popover.scss";
import { setOverlayAnchor } from "@/app/capture/overlay-anchors";

const CANDIDATE = "[title], [data-hover-tip]";
const KEEP_NATIVE = "option, optgroup, iframe, [data-native-title]";
/** Set by `tip(text, { instant: true })`: no rest before it shows, and it shows on keyboard focus too. */
const INSTANT = "data-hover-tip-instant";
/** On a panel of controls: the tips of what is inside it sit beside the panel (`tipTarget`), not above each control. */
const BESIDE = "[data-hover-tip-beside]";
/** Set on an element whose `aria-label` or `aria-description` is this tooltip's text, so it can be taken back. */
const LABELLED = "data-title-tip-aria";

const PANEL_CLASS = "tip-panel";

/** The element whose label the pointer is over: the nearest one with a title, unless it keeps its native one. */
function candidateFor(target: EventTarget | null): HTMLElement | null {
    if (!(target instanceof Element)) return null;
    const el = target.closest<HTMLElement>(CANDIDATE);
    return el && !el.matches(KEEP_NATIVE) ? el : null;
}

function hasOwnText(el: HTMLElement): boolean {
    return (el.textContent ?? "").trim() !== "" || (el instanceof HTMLImageElement && el.alt !== "");
}

/**
 * Take `el`'s `title` for the shared tooltip while the pointer is on it, keeping its accessible
 * label. The attribute is left as `title=""` (which also keeps the browser's own tooltip away) so
 * that an application removing or changing the title meanwhile shows up as a difference.
 * Returns the label ("" for none). `giveTitleBack` undoes it.
 */
export function takeTitle(el: HTMLElement): string {
    const title = el.getAttribute("title");
    const held = el.dataset.titleTip;
    if (title === "" && held !== undefined) return held;
    if (title === null && held === undefined && el.hasAttribute("data-hover-tip")) return el.dataset.hoverTip ?? "";
    if (title === null) {
        // Removed by the application while we held it, or never titled.
        if (held !== undefined) {
            delete el.dataset.titleTip;
            clearLabel(el);
        }
        return "";
    }
    clearLabel(el);
    if (title === "") {
        delete el.dataset.titleTip;
        return "";
    }
    el.setAttribute("title", "");
    el.dataset.titleTip = title;
    if (el.hasAttribute("aria-label") && !el.hasAttribute(LABELLED)) return title;
    if (el.hasAttribute("aria-labelledby") || hasOwnText(el)) {
        el.setAttribute("aria-description", title);
        el.setAttribute(LABELLED, "description");
    } else {
        el.setAttribute("aria-label", title);
        el.setAttribute(LABELLED, "label");
    }
    return title;
}

function clearLabel(el: HTMLElement): void {
    const kind = el.getAttribute(LABELLED);
    if (kind === "label") el.removeAttribute("aria-label");
    else if (kind === "description") el.removeAttribute("aria-description");
    el.removeAttribute(LABELLED);
}

/**
 * Put the title back when the pointer leaves, so the native title is there for assistive
 * technology. A title the application removed or changed meanwhile is left as it set it.
 */
export function giveTitleBack(el: HTMLElement): void {
    const text = el.dataset.titleTip;
    delete el.dataset.titleTip;
    clearLabel(el);
    if (text !== undefined && el.getAttribute("title") === "") el.setAttribute("title", text);
}

/** The shell AnchoredPopover is made of (placed in real pixels, never zoomed) around the body (chrome zoom, the fade). */
function createPanel(doc: Document): { shell: HTMLDivElement; panel: HTMLDivElement } {
    const panel = doc.createElement("div");
    panel.className = `${PANEL_CLASS} anchored-popover-body anchored-popover-body--chrome-zoom`;
    panel.setAttribute("role", "tooltip");
    panel.style.cssText =
        "opacity:0;pointer-events:none;transition:opacity var(--duration-instant) var(--ease-out)";
    const shell = doc.createElement("div");
    shell.className = "anchored-popover anchored-popover--tooltip";
    shell.setAttribute("data-pane-overlay", "");
    shell.style.cssText = "left:0;top:0;pointer-events:none";
    shell.append(panel);
    return { shell, panel };
}

/** What the tooltip is doing: its panel, the element it is for, its timers and the element whose title stays taken. */
interface TipState {
    doc: Document;
    // The same shell and body AnchoredPopover is made of (anchored-popover.tsx), built by hand because this tooltip is
    // not a component: the shell is placed in real pixels and never zoomed, the body inside it carries chrome zoom.
    shell: HTMLDivElement | null;
    panel: HTMLDivElement | null;
    current: HTMLElement | null;
    positioned: boolean;
    visible: boolean;
    showTimer: ReturnType<typeof setTimeout> | null;
    hideTimer: ReturnType<typeof setTimeout> | null;
    stopAutoUpdate: (() => void) | null;
    /** Watches the open tooltip's element for a label that changes under a still pointer. */
    watcher: MutationObserver | null;
    /** Takes the pane's colours off the shell again (a tooltip for an element in a pane with a backdrop). */
    stopScope: (() => void) | null;
    // After a click, a key or a wheel turn the tooltip goes but the pointer is still on the element:
    // its title stays taken (so the browser's slow tooltip does not follow) until the pointer leaves it.
    held: HTMLElement | null;
    self: OpenTip;
}

function createTipState(doc: Document): TipState {
    const t: TipState = {
        doc,
        shell: null,
        panel: null,
        current: null,
        positioned: false,
        visible: false,
        showTimer: null,
        hideTimer: null,
        stopAutoUpdate: null,
        watcher: null,
        stopScope: null,
        held: null,
        self: { close: () => closeNow(t), dismiss: () => closeNow(t, true) },
    };
    return t;
}

function clearTimers(t: TipState): void {
    if (t.showTimer !== null) clearTimeout(t.showTimer);
    if (t.hideTimer !== null) clearTimeout(t.hideTimer);
    t.showTimer = t.hideTimer = null;
}

function paint(t: TipState): void {
    if (t.panel) t.panel.style.opacity = t.visible && t.positioned ? "1" : "0";
}

/**
 * Where a tip goes for `el`: above it, unless it is in a panel marked `data-hover-tip-beside` (a popover of
 * controls stacked in rows, where a tip above a lower row covers the rows over it). Then it goes beside the panel,
 * level with `el`: the reference is the panel's width and `el`'s height. Flip takes it to the other side when the
 * first has no room.
 */
export function tipTarget(el: HTMLElement): { reference: Element | VirtualElement; placement: "top" | "left" } {
    const panel = el.closest<HTMLElement>(BESIDE);
    if (!panel) return { reference: el, placement: "top" };
    const reference: VirtualElement = {
        contextElement: el,
        getBoundingClientRect: () => {
            const p = panel.getBoundingClientRect();
            const r = el.getBoundingClientRect();
            return new DOMRect(p.left, r.top, p.width, r.height);
        },
    };
    return { reference, placement: "left" };
}

async function place(t: TipState): Promise<void> {
    const reference = t.current;
    if (!reference || !t.shell) return;
    // An element taken off the page gets no pointer event to end its tip, and it measures as the window's corner.
    if (!reference.isConnected) return closeNow(t);
    const target = tipTarget(reference);
    const placement = target.placement;
    const pos = await computePosition(target.reference, t.shell, {
        strategy: "fixed",
        placement,
        middleware: [offset(10), flip(), shift({ padding: 12 })],
    });
    if (t.current !== reference || !t.shell) return;
    t.shell.style.left = `${pos.x}px`;
    t.shell.style.top = `${pos.y}px`;
    t.positioned = true;
    paint(t);
}

/**
 * Show the label as it is now: the text moves on to the open panel, and a label that has gone closes the tooltip.
 * Read on a pointer move onto the element, and by the watcher when the label changes with the pointer still.
 */
function refreshLabel(t: TipState): void {
    const el = t.current;
    if (!el) return;
    const text = takeTitle(el);
    if (!text) return closeNow(t);
    if (t.panel) renderTipText(t.panel, text);
}

function closeNow(t: TipState, keepTitle = false): void {
    clearTimers(t);
    t.stopAutoUpdate?.();
    t.stopAutoUpdate = null;
    t.watcher?.disconnect();
    t.watcher = null;
    if (t.current) {
        releaseOpen(t.self);
        if (keepTitle) t.held = t.current;
        else giveTitleBack(t.current);
    }
    t.current = null;
    t.visible = false;
    t.positioned = false;
    t.stopScope?.();
    t.stopScope = null;
    t.shell?.remove();
}

/**
 * Starts keeping the tip placed against `el`, and places it. autoUpdate measures the element and the panel at once, so
 * done in the task that inserted the panel it forces a layout of whatever that task (a key, a focus move) just wrote.
 * With `afterPaint` the first measure waits for the next frame; closing before then cancels it.
 */
function startPlacing(t: TipState, el: HTMLElement, afterPaint: boolean): void {
    const start = (): void => {
        if (t.current !== el || !t.shell) return;
        t.stopAutoUpdate = autoUpdate(el, t.shell, () => void place(t));
        void place(t);
    };
    if (!afterPaint || typeof requestAnimationFrame !== "function") return start();
    const frame = requestAnimationFrame(start);
    t.stopAutoUpdate = () => cancelAnimationFrame(frame);
}

function openFor(t: TipState, el: HTMLElement, text: string, afterPaint = false): void {
    // Moving straight from one titled element to the next is a hand-over, whatever the shared state says.
    const handOver = t.current !== null;
    if (t.current && t.current !== el) giveTitleBack(t.current);
    clearTimers(t);
    t.stopAutoUpdate?.();
    t.watcher?.disconnect();
    claimOpen(t.self);
    t.current = el;
    t.visible = false;
    t.positioned = false;
    if (!t.panel || !t.shell) ({ shell: t.shell, panel: t.panel } = createPanel(t.doc));
    renderTipText(t.panel, text);
    t.panel.style.opacity = "0";
    t.stopScope?.();
    t.stopScope = carryPaneScope(t.shell, el) ?? null;
    setOverlayAnchor(t.shell, el);
    t.doc.body.append(t.shell);
    // A label that changes with the pointer resting (a live update) shows without a pointer move.
    if (typeof MutationObserver !== "undefined") {
        t.watcher = new MutationObserver(() => refreshLabel(t));
        t.watcher.observe(el, { attributes: true, attributeFilter: ["title", "data-hover-tip"] });
    }
    startPlacing(t, el, afterPaint);
    const delay = handOver || el.hasAttribute(INSTANT) || isWarm(t.self) ? 0 : SHOW_DELAY_MS;
    const show = () => {
        t.visible = true;
        paint(t);
    };
    if (delay === 0) show();
    else t.showTimer = setTimeout(show, delay);
}

function scheduleClose(t: TipState): void {
    if (!t.current || t.hideTimer !== null) return;
    t.hideTimer = setTimeout(() => closeNow(t), HIDE_DELAY_MS);
}

function letGo(t: TipState): void {
    if (t.held) giveTitleBack(t.held);
    t.held = null;
}

function onPointerOver(t: TipState, e: Event): void {
    if (t.held) {
        // Still on the element that was clicked: it stays quiet until the pointer leaves it.
        if (e.target instanceof Node && t.held.contains(e.target)) return;
        letGo(t);
    }
    // The title is off the element while the pointer is on it, so inside it the element itself is the candidate.
    const el = candidateFor(e.target) ?? (t.current && e.target instanceof Node && t.current.contains(e.target) ? t.current : null);
    if (!el) return scheduleClose(t);
    if (el === t.current) {
        if (t.hideTimer !== null) {
            clearTimeout(t.hideTimer);
            t.hideTimer = null;
        }
        // A reactive label may have changed while it is open.
        return refreshLabel(t);
    }
    if (isPrimaryButtonDown() || !hoverPanelMayOpen()) return;
    if (tipHeldByMenu(el)) {
        // Its title is taken all the same, so the browser's own tooltip does not come instead.
        if (t.current) closeNow(t);
        takeTitle(el);
        t.held = el;
        return;
    }
    const text = takeTitle(el);
    if (!text) return scheduleClose(t);
    if (isRestingAtPress(e as PointerEvent)) {
        // It came to be under a pointer still resting where it pressed (the click redrew the control):
        // quiet, like the element that was clicked, until the pointer leaves it.
        if (t.current) closeNow(t);
        t.held = el;
        return;
    }
    openFor(t, el, text);
}

/** Whether `el` shows its focus ring, i.e. was reached by the keyboard rather than a click. True where `:focus-visible` is unknown. */
function focusIsFromKeyboard(el: HTMLElement): boolean {
    try {
        return el.matches(":focus-visible");
    } catch {
        return true;
    }
}

/** Keyboard focus reaches an element with an instant tip: it shows at once, as it would for the pointer. */
function onFocusIn(t: TipState, e: Event): void {
    const el = e.target instanceof Element ? e.target.closest<HTMLElement>(`[${INSTANT}]`) : null;
    if (!el || el.matches(KEEP_NATIVE) || !focusIsFromKeyboard(el) || !hoverPanelMayOpen()) return;
    if (t.held) letGo(t);
    const text = takeTitle(el);
    // Not measured in this task: a focus move is often a key's, and the panel is only needed painted.
    if (text) openFor(t, el, text, true);
}

/** Focus leaves the element whose tip it showed. */
function onFocusOut(t: TipState, e: Event): void {
    if (t.current && e.target instanceof Node && t.current.contains(e.target)) closeNow(t);
}

/**
 * Start showing the shared tooltip for titled elements in `doc`. Safe to call twice (the
 * first call wins); returns a function that stops it and removes the panel.
 */
let started: (() => void) | null = null;
export function initTitleTooltips(doc: Document = document): () => void {
    if (started) return started;
    const win = doc.defaultView ?? window;
    const t = createTipState(doc);

    const onOver = (e: Event) => onPointerOver(t, e);
    const onLeave = () => scheduleClose(t);
    // A click, a key or a wheel turn means the pointer is not resting any more.
    const hideNow = () => closeNow(t, true);
    const hideAll = () => {
        closeNow(t);
        letGo(t);
    };

    const onFocus = (e: Event) => onFocusIn(t, e);
    const onBlur = (e: Event) => onFocusOut(t, e);

    doc.addEventListener("pointerover", onOver, true);
    doc.addEventListener("focusin", onFocus, true);
    doc.addEventListener("focusout", onBlur, true);
    doc.addEventListener("pointerdown", hideNow, true);
    doc.addEventListener("keydown", hideNow, true);
    doc.addEventListener("wheel", hideNow, { capture: true, passive: true });
    doc.documentElement.addEventListener("pointerleave", onLeave);
    win.addEventListener("blur", hideAll);
    // A pane or a tab is dragged (drag-session.ts): the open tip goes now, with its title given back. What was pressed
    // to start the drag stays quiet (`held`): after the drop the browser reports it entered again from where the
    // pointer was, and with the pointer outside the window nothing would end that tip.
    const stopDragGuard = onHoverPanelsBlocked(() => closeNow(t));

    const stop = () => {
        stopDragGuard();
        hideAll();
        doc.removeEventListener("pointerover", onOver, true);
        doc.removeEventListener("focusin", onFocus, true);
        doc.removeEventListener("focusout", onBlur, true);
        doc.removeEventListener("pointerdown", hideNow, true);
        doc.removeEventListener("keydown", hideNow, true);
        doc.removeEventListener("wheel", hideNow, true);
        doc.documentElement.removeEventListener("pointerleave", onLeave);
        win.removeEventListener("blur", hideAll);
        started = null;
    };
    started = stop;
    return stop;
}
