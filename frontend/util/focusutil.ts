// Copyright 2025, Command Line Inc.
// Copyright 2025-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0s

import * as util from "./util";
import { focusClaimedAway } from "./link-focus";

/** The nearest ancestor (or the element itself) carrying `data-blockid`, or null. */
export function findBlockId(element: HTMLElement): string | null {
    let current: HTMLElement = element;
    while (current) {
        if (current.hasAttribute("data-blockid")) {
            return current.getAttribute("data-blockid");
        }
        current = current.parentElement;
    }
    return null;
}

export function getElemAsStr(elem: EventTarget) {
    if (elem == null) {
        return "null";
    }
    if (!(elem instanceof HTMLElement)) {
        if (elem instanceof Text) {
            elem = elem.parentElement;
        }
        if (!(elem instanceof HTMLElement)) {
            return "unknown";
        }
    }
    const blockId = findBlockId(elem);
    let rtn = elem.tagName.toLowerCase();
    if (!util.isBlank(elem.id)) {
        rtn += "#" + elem.id;
    }
    if (!util.isBlank(elem.className)) {
        rtn += "." + elem.className;
    }
    if (blockId != null) {
        rtn += ` [${blockId.substring(0, 8)}]`;
    }
    return rtn;
}

/** `<input type=…>` values that don't take typed text — clicking one is not
 *  "the user chose where to type". */
const NON_TEXT_INPUT_TYPES = new Set([
    "button",
    "checkbox",
    "color",
    "file",
    "hidden",
    "image",
    "radio",
    "range",
    "reset",
    "submit",
]);

/**
 * True when the caret is already in a real text-entry control inside
 * `blockId` — the user (or the view) chose where to type, and pane selection
 * must not override that choice. The ONE guard every pane-selection focus
 * path consults (focusManager.refocusNode / claimFocusOnMount,
 * block-component-registry's refocusNode, block.tsx's click handler) — see
 * SPEC_PANE_CLICK_THROUGH_INPUT_FOCUS_2026_09_23.md §4.1.
 *
 * Deliberately reads `document.activeElement` only, never the text-selection
 * fallback `focusedBlockId()` uses: "text selected in B, caret in A" must not
 * read as "the user is typing in B".
 */
export function userCaretInBlock(blockId: string): boolean {
    const el = document.activeElement;
    if (!(el instanceof HTMLElement) || el.classList.contains("dummy-focus")) return false;
    if (findBlockId(el) !== blockId) return false;
    return isTextEntry(el);
}

/** A text-entry control: a text-like input, textarea, select or contenteditable. */
function isTextEntry(el: HTMLElement): boolean {
    if (el instanceof HTMLInputElement) return !NON_TEXT_INPUT_TYPES.has(el.type);
    return el instanceof HTMLTextAreaElement || el instanceof HTMLSelectElement || el.isContentEditable === true;
}

/**
 * True when the caret is in a text-entry control outside every pane (the tab
 * rename field, a settings field, a search box in the chrome): the user chose
 * where to type, and moving the selection must not take it from them.
 * SPEC_FOCUS_FOLLOWS_SELECTION_2026_10_08.md R1.
 */
export function caretInEditableOutsidePanes(): boolean {
    const el = document.activeElement;
    if (!(el instanceof HTMLElement) || findBlockId(el) != null) return false;
    return isTextEntry(el);
}

/**
 * True when the person's caret is in a text-entry control that is not inside `el`: they are typing somewhere else (a
 * pane's hidden focus anchor is not typing). For a view that would move focus into `el`.
 */
export function caretInTextEntryOutside(el: Element): boolean {
    const active = document.activeElement;
    if (!(active instanceof HTMLElement) || active.classList.contains("dummy-focus") || el.contains(active)) return false;
    return isTextEntry(active);
}

/**
 * For a document/window-level listener acting on behalf of pane `blockId`:
 * does event `e` belong to that pane? True when `e` originated inside it, or —
 * when its target is outside every pane (e.g. `body`, nothing focused) — when
 * it is the selected pane. Deliberately never consults the text selection
 * (unlike `focusedBlockId()`): text left selected in pane A must not pull a
 * Ctrl+F typed in pane B over to A.
 */
export function eventBelongsToBlock(e: Event, blockId: string): boolean {
    const targetPane = e.target instanceof HTMLElement ? findBlockId(e.target) : null;
    if (targetPane != null) return targetPane === blockId;
    if (blockId.includes('"')) return false;
    return document.querySelector(`.block-focused[data-blockid="${blockId}"]`) != null;
}

/**
 * `eventBelongsToBlock` for a listener owned by an element inside a pane (a
 * popup, an overlay, a prompt): the pane containing `el`. Without this, the
 * same popup open in two side-by-side panes both react to one keystroke, or a
 * popup in pane A reacts to typing in pane B. An `el` that isn't inside any
 * pane is app-global: always true.
 */
export function eventBelongsToPaneOf(e: Event, el: Element | null | undefined): boolean {
    if (!(el instanceof HTMLElement)) return true;
    const paneId = findBlockId(el);
    if (paneId == null) return true;
    return eventBelongsToBlock(e, paneId);
}

/**
 * Whether a key event's target is somewhere the user types: any `<input>`,
 * `<textarea>` or contentEditable. The decision and question panels use it so
 * Enter/Escape aren't stolen from the composer or the Ctrl+F search bar
 * (#2060: a narrower check let Enter in the search input submit
 * a pending question). `composer-focus.ts` and `userCaretInBlock` differ on
 * purpose (SELECT; non-text inputs) and keep their own.
 */
export function isEditableTarget(target: EventTarget | null): boolean {
    const el = target as HTMLElement | null;
    if (!el) return false;
    if (el.tagName === "INPUT" || el.tagName === "TEXTAREA") return true;
    return el.isContentEditable === true;
}

/**
 * For an input the user's own click or key just opened (a composer that
 * replaces the button, an inline form, a find bar): give it the caret as soon
 * as it is in the document. Use as `ref={(el) => focusOnOpen(el)}`.
 *
 * The `autofocus` attribute does not do this: Solid only sets the property, and
 * Chromium honours it on an inserted element only until something on the page
 * has been focused, so in practice never after startup. A microtask runs after
 * the render that inserts the element and before the layout's next-frame focus
 * work, which then sees the caret in this pane and leaves it.
 * `select`: select the existing text (rename fields).
 * Not for UI an agent or the backend opens: that must not take the caret.
 * REPORT_FOCUS_ON_OPEN_AUDIT_2026_10_08.md.
 */
export function focusOnOpen(el: HTMLElement, opts: { select?: boolean } = {}): void {
    queueMicrotask(() => {
        if (!el.isConnected) return;
        // The user is typing in another pane (this one remounted behind them):
        // leave the caret there. A find bar portaled outside the panes is
        // exempt; it opens over the pane whose caret it takes.
        const pane = findBlockId(el);
        const active = document.activeElement;
        if (pane != null && active instanceof HTMLElement && active !== el && isTextEntry(active) && findBlockId(active) !== pane) return;
        // A link's place claims this pane's focus (SPEC_DEEP_LINK_FOCUS_2026_11_30.md F4): a field that is not the place waits.
        if (focusClaimedAway(el)) return;
        el.focus({ preventScroll: true });
        if (opts.select && (el instanceof HTMLInputElement || el instanceof HTMLTextAreaElement)) el.select();
    });
}

/**
 * `focusOnOpen` for an element the user's action is about to render but that
 * has no mount of its own to hook (a row appended by "+ Add", a field that
 * stays mounted when "New" resets it): find it once the render has run.
 */
export function focusWhenRendered(find: () => HTMLElement | null | undefined, opts: { select?: boolean } = {}): void {
    queueMicrotask(() => {
        const el = find();
        if (el != null) focusOnOpen(el, opts);
    });
}

export function focusedBlockId(): string {
    const focused = document.activeElement;
    if (focused instanceof HTMLElement) {
        const blockId = findBlockId(focused);
        if (blockId) {
            return blockId;
        }
    }
    const sel = document.getSelection();
    if (sel && sel.anchorNode && sel.rangeCount > 0 && !sel.isCollapsed) {
        let anchor = sel.anchorNode;
        if (anchor instanceof Text) {
            anchor = anchor.parentElement;
        }
        if (anchor instanceof HTMLElement) {
            const blockId = findBlockId(anchor);
            if (blockId) {
                return blockId;
            }
        }
    }
    return null;
}
