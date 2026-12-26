// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The composer strip's lines on screen (which item goes where is composer-lines.ts).
 *
 * Each item is drawn once, into an element of its own that is moved between lines and sides. So it keeps its state
 * (an open model menu, focus) however the lines change. The bottom line, Shell's, is one element for every line
 * count.
 */

import { isJsContextMenuOpen, onJsContextMenuClosed } from "@/app/host/js-context-menu";
import { createEffect, createMemo, createRenderEffect, createSignal, mapArray, onCleanup, onMount, type Accessor, type JSX } from "solid-js";
import { insert } from "solid-js/web";

import { bestLines, nextLines, withHidden, type LinesState, type StripLine } from "./composer-lines";

const CLASS = "agent-composer-strip-slot-measure";

/** One element per key, made once; `made` hands each over, and `unseen` hides one that holds its place. */
export function createSlotNodes(
    keys: Accessor<string[]>,
    render: (key: string) => JSX.Element,
    made: (key: string, el: HTMLElement) => void,
    unseen: (key: string) => boolean,
): Accessor<Map<string, HTMLElement>> {
    const nodes = mapArray(keys, (key) => {
        const el = document.createElement("span");
        el.className = CLASS;
        createRenderEffect(() => el.classList.toggle(`${CLASS}--unseen`, unseen(key)));
        insert(el, render(key));
        onCleanup(() => el.remove());
        made(key, el);
        return [key, el] as const;
    });
    return createMemo(() => new Map(nodes()));
}

/** Puts `keys`' elements in `parent`, in order, moving only those that are not already there. */
function place(parent: Element | undefined, keys: string[], nodes: ReadonlyMap<string, HTMLElement>): void {
    if (!parent) return;
    let at = 0;
    for (const key of keys) {
        const el = nodes.get(key);
        if (!el) continue;
        if (parent.children[at] !== el) parent.insertBefore(el, parent.children[at] ?? null);
        at++;
    }
}

function lineElement(): HTMLElement {
    const line = document.createElement("div");
    line.className = "agent-composer-strip-row";
    for (const side of ["left", "right"]) line.appendChild(document.createElement("span")).className = `agent-composer-strip-row-${side}`;
    return line;
}

/**
 * Moves each item to its line and side. `rows` holds one element a line; lines are added and dropped at the top, so
 * the bottom one stays. The lines and their items are placed in one pass: placed apart, an item could be moved into
 * a line about to be dropped.
 */
function placeSlots(rows: HTMLElement, lines: StripLine[], nodes: ReadonlyMap<string, HTMLElement>): void {
    const focused = document.activeElement as HTMLElement | null;
    while (rows.children.length < lines.length) rows.prepend(lineElement());
    while (rows.children.length > Math.max(1, lines.length)) rows.firstElementChild!.remove();
    lines.forEach((line, i) => {
        const halves = rows.children[i].children;
        place(halves[0], line.left, nodes);
        place(halves[1], line.right, nodes);
    });
    // Moving an element takes its focus away.
    if (focused && focused !== document.activeElement && rows.contains(focused)) focused.focus({ preventScroll: true });
}

/** An element that is in no line yet waits on the bottom one, so it can be measured. */
export function parkSlot(rows: HTMLElement | undefined, el: HTMLElement): void {
    if (!el.isConnected) rows?.lastElementChild?.firstElementChild?.appendChild(el);
}

export function StripLines(props: {
    lines: Accessor<StripLine[]>;
    nodes: Accessor<ReadonlyMap<string, HTMLElement>>;
    ref: (el: HTMLDivElement) => void;
}): JSX.Element {
    let rows!: HTMLDivElement;
    createEffect(() => placeSlots(rows, props.lines(), props.nodes()));
    return (
        <div
            class="agent-composer-strip-rows"
            ref={(el) => {
                rows = el;
                el.appendChild(lineElement());
                props.ref(el);
            }}
        />
    );
}

/** How far the strip's width must move to count as a resize; less is rounding in the measurement. */
const RESIZE_PX = 1;
/** After a change of width the items measure again (a short form takes over) a pass or two later: still the resize. */
export const SETTLE_MS = 300;

export interface ShownLinesInput {
    keys: Accessor<string[]>;
    widths: Accessor<Record<string, number>>;
    stripWidth: Accessor<number>;
    /** The column gap, and what else changes every width at once (zoom, font size). */
    metrics: () => { gap: number; key: string };
    /** A turn is running. */
    busy: () => boolean;
    /** The pointer is on the strip. */
    pointed: Accessor<boolean>;
    strip: () => HTMLElement | undefined;
}

/** A menu of the strip's is open: one that marks its button, or a context menu (the account's). */
const menuOpen = (strip: HTMLElement | undefined): boolean => isJsContextMenuOpen() || !!strip?.querySelector('[aria-expanded="true"]');

/** A popover opening or closing changes no width and tells nobody: `changed` hears of it from its button. */
function watchPopovers(strip: () => HTMLElement | undefined, changed: () => void): void {
    onMount(() => {
        const el = strip();
        if (!el || typeof MutationObserver === "undefined") return;
        const watcher = new MutationObserver(changed);
        watcher.observe(el, { subtree: true, attributes: true, attributeFilter: ["aria-expanded"] });
        onCleanup(() => watcher.disconnect());
    });
}

/** The lines the strip shows: `nextLines` over the measurements, asked again when it asks to be. */
export function createShownLines(input: ShownLinesInput): Accessor<StripLine[]> {
    let state: LinesState | undefined;
    let width = 0;
    let settleUntil = 0;
    let wasBusy = false;
    let turnEnded = false; // a turn ended, and the lines were held since
    let timer: ReturnType<typeof setTimeout> | undefined;
    const [asked, ask] = createSignal(undefined, { equals: false });
    onCleanup(() => clearTimeout(timer));
    onCleanup(onJsContextMenuClosed(() => ask(undefined)));
    watchPopovers(input.strip, () => ask(undefined));
    return createMemo(() => {
        asked();
        const keys = input.keys();
        const widths = input.widths();
        const measuredWidth = input.stripWidth();
        const busy = input.busy();
        // Kept while the row is held, so letting go still finds it; a new turn drops it.
        turnEnded = !busy && (turnEnded || wasBusy);
        wasBusy = busy;
        const pointed = input.pointed();
        clearTimeout(timer);
        // Before a measurement (first paint, a hidden pane, no layout engine) everything is on one line. What was
        // shown is kept, so the same width coming back comes back the same.
        if (measuredWidth === 0 || keys.some((k) => widths[k] === undefined) || !keys.some((k) => widths[k] > 0)) {
            return bestLines(keys.map((key) => ({ key, width: 0 })), Infinity, 0);
        }
        const { gap, key } = input.metrics();
        if (Math.abs(measuredWidth - width) >= RESIZE_PX) width = measuredWidth;
        // A slot the stylesheet hides measures 0: it takes no room, but stays on the bottom line.
        const hidden = keys.filter((k) => k !== "hostShell" && widths[k] === 0);
        const items = keys.filter((k) => !hidden.includes(k)).map((k) => ({ key: k, width: widths[k] }));
        const conditions = `${width}|${key}|${items.map((i) => i.key).join(",")}`;
        const now = Date.now();
        const settling = now < settleUntil;
        // Not stretched by the passes inside it, or numbers that tick faster than this would never settle.
        if (state?.conditions !== conditions) settleUntil = now + SETTLE_MS;
        const held = pointed || menuOpen(input.strip());
        const out = nextLines(state, { items, available: width, gap, conditions, now, settling, turnEnded, held });
        state = out.state;
        if (!held) turnEnded = false;
        if (out.recheckIn !== undefined) timer = setTimeout(() => ask(undefined), out.recheckIn);
        return withHidden(state.lines, hidden);
    });
}
