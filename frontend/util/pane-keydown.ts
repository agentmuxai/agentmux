// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * One `keydown` listener for the whole document, so a key is looked up once and
 * reaches only the pane it belongs to.
 *
 * Before this, every agent pane added its own window/document keydown listener
 * and each one walked the DOM to work out which pane the event came from
 * (`eventBelongsToBlock`'s `findBlockId`). With 24 panes open the typing census
 * counted 21 to 28 listener calls per key, nearly all of them a walk that
 * returned "not mine" (task #49721). Here the walk runs once per event, and a
 * handler registered for a pane runs only for that pane's keys.
 *
 * Two handlers are offered:
 * - `onPaneKeyDown(blockId, handler)`: the key belongs to that pane — its
 *   target is inside it, or (with the target inside no pane) it is the selected
 *   pane, `.block-focused`, the same fallback `eventBelongsToBlock` uses.
 * - `onKeyDownOutsidePanes(handler)`: the key's target is inside no pane at
 *   all. A caller that also wants these (follow-scroll follows the pane under
 *   the last press when nothing is focused) registers both.
 *
 * `lastKeyDownAt()` is the same idea for a reader that only needs "was there a
 * key just now" (the scroll recorder's user-input exemption): one passive
 * capture listener and a timestamp, instead of a listener per pane that every
 * key has to reach.
 */

import { findBlockId } from "./focusutil";

/** What the one lookup found for an event. */
export interface KeyContext {
    /** The event's target, when it is an element. */
    target: HTMLElement | null;
    /** The pane the target is in, or null when it is in no pane. */
    targetPane: string | null;
    /** The selected pane (`.block-focused`), read only when the target is in no pane. */
    focusedPane: string | null;
}

type PaneKeyHandler = (e: KeyboardEvent, ctx: KeyContext) => void;
type OutsideKeyHandler = (e: KeyboardEvent, ctx: KeyContext) => void;

const paneHandlers = new Map<string, Set<PaneKeyHandler>>();
const outsideHandlers = new Set<OutsideKeyHandler>();
let installed = false;

/** The pane `.block-focused` names: the selected pane. Read once per event, not once per pane. */
function selectedPaneId(): string | null {
    const el = document.querySelector(".block-focused[data-blockid]");
    return el ? el.getAttribute("data-blockid") : null;
}

function dispatch(e: KeyboardEvent): void {
    const target = e.target instanceof HTMLElement ? e.target : null;
    const targetPane = target ? findBlockId(target) : null;
    const focusedPane = targetPane == null ? selectedPaneId() : null;
    const pane = targetPane ?? focusedPane;
    const ctx: KeyContext = { target, targetPane, focusedPane };
    if (pane) {
        const handlers = paneHandlers.get(pane);
        if (handlers) for (const h of handlers) h(e, ctx);
    }
    if (targetPane == null) {
        for (const h of outsideHandlers) h(e, ctx);
    }
}

function install(): void {
    if (installed || typeof document === "undefined") return;
    installed = true;
    // Bubble phase, like the per-pane listeners it replaces: a pane or the editor
    // that handled the key has already called preventDefault, and a handler here
    // may still do so for its own pane.
    document.addEventListener("keydown", dispatch);
}

/** Call `handler` for each key whose pane is `blockId`. Returns the removal. */
export function onPaneKeyDown(blockId: string, handler: PaneKeyHandler): () => void {
    let handlers = paneHandlers.get(blockId);
    if (!handlers) {
        handlers = new Set();
        paneHandlers.set(blockId, handlers);
    }
    handlers.add(handler);
    install();
    return () => {
        handlers.delete(handler);
        if (handlers.size === 0 && paneHandlers.get(blockId) === handlers) paneHandlers.delete(blockId);
    };
}

/** Call `handler` for each key whose target is inside no pane. Returns the removal. */
export function onKeyDownOutsidePanes(handler: OutsideKeyHandler): () => void {
    outsideHandlers.add(handler);
    install();
    return () => outsideHandlers.delete(handler);
}

let lastKeyAt = Number.NEGATIVE_INFINITY;
let clockInstalled = false;

/**
 * When the last key was pressed (`performance.now()`), or `-Infinity` before
 * any key. The first call installs one passive capture listener; it stays for
 * the window's life (one assignment per key), so repeated calls are cheap.
 * Call it once when a reader starts, so the first key after that is seen.
 */
export function lastKeyDownAt(): number {
    if (!clockInstalled && typeof document !== "undefined") {
        clockInstalled = true;
        document.addEventListener(
            "keydown",
            () => {
                lastKeyAt = performance.now();
            },
            { passive: true, capture: true }
        );
    }
    return lastKeyAt;
}
