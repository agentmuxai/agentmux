// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The frontend's view of the window's input owner
 * (docs/specs/SPEC_BROWSER_PANE_INPUT_OWNER_2026_10_15.md §3.6).
 *
 * `document.hasFocus()` is false whenever one of the window's browser panes has
 * the keyboard: the page's own document isn't focused, though the user is in
 * this window. The host's input owner knows better, and says so with
 * `input-owner-changed` whenever whether the window is active, or who has its
 * keyboard, changes. `userInThisWindow()` combines the two; where the host
 * doesn't track it (macOS and Linux until Phase 4) it is `document.hasFocus()`.
 */

import { cancelRelease, onKeyOverlayPlaced, overlayCoversPane, releaseKeys } from "@/app/platform/pane-overlay";
import { getApi } from "@/app/store/global";
import { onMenuAtOpening } from "@/app/util/menu-at-open";
import { createSignal } from "solid-js";

const [report, setReport] = createSignal<InputOwnerReport | null>(null);
const listeners = new Set<() => void>();

/** What the host last said about this window's input, or null. Reactive. */
export const inputOwnerReport = report;

/** True while one of this window's browser panes has the keyboard and the
 *  window is active, per the host. Reactive. */
export function paneHasTheKeys(): boolean {
    const r = report();
    return r != null && r.active && r.keys === "pane";
}

/**
 * Whether the user is in this window: its page has focus, or one of its
 * browser panes has the keyboard. Use it where `document.hasFocus()` would
 * read "a pane has the keys" as "the user is elsewhere".
 */
export function userInThisWindow(): boolean {
    if (typeof document === "undefined") return true;
    if (typeof document.hasFocus !== "function" || document.hasFocus()) return true;
    return paneHasTheKeys();
}

/** Call `listener` whenever the host's report changes. Returns the unsubscribe. */
export function onInputOwnerChange(listener: () => void): () => void {
    listeners.add(listener);
    return () => listeners.delete(listener);
}

// Reports are made on more than one host thread and can arrive out of order:
// keep the highest-numbered one.
function apply(next: InputOwnerReport | null): void {
    if (next == null) return;
    const last = report();
    if (last != null && next.n <= last.n) return;
    setReport(next);
    for (const listener of listeners) listener();
}

/** A menu that gets its place this soon after a press is the one the press opened. */
const MENU_PRESS_MS = 1000;

/**
 * A menu or popover opened over the page that has the keyboard takes it: Escape closes it and the arrows move in it,
 * and it hears them only while the app has the keyboard. Opening one does not always move it there: a right click in
 * the page doesn't, nor, on Windows, does a click on the title bar. The page gets it back when the menu closes
 * (`onPaneOverlayReleased`, focusManager.ts).
 *
 * Only for a press: some menus also open when the pointer rests on their button, and what the person is typing in the
 * page then stays there.
 */
function giveKeysToMenusOverPages(windowLabel: string): void {
    let pressedAt = Number.NEGATIVE_INFINITY;
    const take = (): void => {
        const page = report()?.block_id;
        if (page == null || !paneHasTheKeys() || !overlayCoversPane(page)) return;
        getApi().reclaimWindowFocus(windowLabel).catch(() => {});
    };
    // The menu may be open already (by the pointer), or be opened by this press, now or a few frames later.
    const pressed = (): void => {
        pressedAt = performance.now();
        setTimeout(take, 0);
    };
    // Not the press that repeats a click in a page in this document (browser-pane-outside-click-bridge.ts).
    document.addEventListener("pointerdown", (e) => e.isTrusted && pressed(), true);
    // A right click in a page reaches the app as this event, never as a press.
    void getApi().listen("browser-pane-context-menu", pressed);
    onKeyOverlayPlaced(() => {
        if (performance.now() - pressedAt < MENU_PRESS_MS) take();
    });
}

/** How long a picked row has to put the caret somewhere itself (a new pane, a find box). */
const PICK_SETTLE_MS = 500;

/**
 * A pane's right-click menu (`openMenuAt`) takes the keyboard from a page wherever it is drawn: opened from another
 * pane's title bar it covers no page, and the arrows and Escape would stay with the page. Closed without a pick, the
 * selection gets the keyboard at once (`onPaneOverlayReleased`, focusManager.ts). A picked row decides where it goes:
 * the selection gets it only if nothing has the caret `PICK_SETTLE_MS` later, as after a Copy.
 */
function giveKeysToPaneMenus(windowLabel: string): void {
    // Open menus that took the keyboard.
    let holding = 0;
    // Until then a menu that opens takes over from the last one, though the host may say the app has the keyboard: a
    // press closes a menu before the next one opens, and the give-back may be on its way still.
    let takeOverUntil = Number.NEGATIVE_INFINITY;
    let settling: ReturnType<typeof setTimeout> | undefined;
    // A give-back not sent yet: what a picked row left waiting, or what a closing menu's hole over the page asked for.
    const keep = (): void => {
        clearTimeout(settling);
        cancelRelease();
    };
    onMenuAtOpening(() => {
        if (!paneHasTheKeys() && holding === 0 && performance.now() >= takeOverUntil) return null;
        holding++;
        keep();
        getApi().reclaimWindowFocus(windowLabel).catch(() => {});
        return (picked) => {
            holding--;
            // A picked row puts what it opens first, and a menu opened in this one's place has the keyboard now.
            keep();
            if (holding > 0) return;
            takeOverUntil = performance.now() + (picked ? PICK_SETTLE_MS : 0) + MENU_PRESS_MS;
            if (picked) settling = setTimeout(releaseKeys, PICK_SETTLE_MS);
            else releaseKeys();
        };
    });
}

/** Follow the host's reports for this window, starting from its current state. */
export function registerInputOwnerTracking(): void {
    const label = new URLSearchParams(window.location.search).get("windowLabel") ?? "main";
    giveKeysToMenusOverPages(label);
    giveKeysToPaneMenus(label);
    void getApi().listen<InputOwnerReport>("input-owner-changed", (payload) => apply(payload ?? null));
    getApi()
        .inputOwnerState(label)
        .then((current) => apply(current))
        .catch(() => {});
}
