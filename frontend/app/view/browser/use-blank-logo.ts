// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { createEffect, createMemo, createSignal, onCleanup, untrack, type Accessor } from "solid-js";

/**
 * How long the mark stays after a load that leaves a blank page has ended. The load-end event comes before the
 * page's first paint: on Windows the page area showed white for about 120 ms between them, so the mark holds a
 * little longer than that. The page's own state has no first-paint signal for a pane to wait on.
 */
export const BLANK_LOGO_HOLD_MS = 250;

/** A page with nothing on it: `about:blank`, with or without a query or fragment. */
export function isBlankPage(url: string | undefined): boolean {
    return /^about:blank(?:[?#].*)?$/i.test((url ?? "").trim());
}

/**
 * Whether the pane draws the faded AgentMux mark over its page area.
 *
 * It shows while the page is `about:blank`. It also holds through the first load that leaves a settled blank
 * page (`settledBlank`), because a navigation writes the new address and flips `loading` at the same time while
 * the native surface still shows its blank page: dropping the mark on the address alone would flash that blank
 * page until the new one paints. `holding` keeps it a moment past the load's end, for the page's first paint.
 */
export function showBlankLogo(f: { url: string; loading: boolean; settledBlank: boolean; holding: boolean }): boolean {
    return isBlankPage(f.url) || (f.loading && f.settledBlank) || f.holding;
}

/**
 * The mark's show/hide state for a pane. `settledBlank` is whether the last page that finished loading (or the
 * pane's first address, before any load) was blank; it is only updated when no load is running. When a load out
 * of a blank page ends, `holding` keeps the mark for BLANK_LOGO_HOLD_MS.
 */
export function useBlankLogo(model: { urlAtom: Accessor<string>; loadingAtom: Accessor<boolean> }): Accessor<boolean> {
    const [settledBlank, setSettledBlank] = createSignal(isBlankPage(model.urlAtom()));
    const [holding, setHolding] = createSignal(false);
    let holdTimer: ReturnType<typeof setTimeout> | undefined;
    const clearHold = () => {
        if (holdTimer) clearTimeout(holdTimer);
        holdTimer = undefined;
        setHolding(false);
    };
    createEffect(() => {
        if (model.loadingAtom()) return;
        const blankNow = isBlankPage(model.urlAtom());
        if (untrack(settledBlank) && !blankNow) {
            clearHold();
            setHolding(true);
            holdTimer = setTimeout(clearHold, BLANK_LOGO_HOLD_MS);
        } else if (blankNow) {
            clearHold();
        }
        setSettledBlank(blankNow);
    });
    onCleanup(clearHold);
    return createMemo(() =>
        showBlankLogo({ url: model.urlAtom(), loading: model.loadingAtom(), settledBlank: settledBlank(), holding: holding() }),
    );
}
