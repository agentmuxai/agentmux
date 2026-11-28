// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { createEffect, createMemo, createSignal, onCleanup, untrack, type Accessor } from "solid-js";

/**
 * How long the mark stays after a load that leaves a blank page has ended. The load-end event comes before the
 * page's first paint: on Windows the page area showed white for about 120 ms between them, so the mark holds a
 * little longer than that. The page's own state has no first-paint signal for a pane to wait on. (`loadingAtom`
 * itself already trails the backend's load end by the model's 200 ms hide debounce.)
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
 * pane's first address, before any load) was blank. When no load is running and the address is a real page, the
 * hold starts and `settledBlank` clears when it ends; that holds whichever of the address and `loading` the model
 * reports first, since a load that starts during the hold keeps `settledBlank` and restarts the hold when it ends.
 */
export function useBlankLogo(model: { urlAtom: Accessor<string>; loadingAtom: Accessor<boolean> }): Accessor<boolean> {
    const [settledBlank, setSettledBlank] = createSignal(isBlankPage(model.urlAtom()));
    const [holding, setHolding] = createSignal(false);
    let holdTimer: ReturnType<typeof setTimeout> | undefined;
    const stopTimer = () => {
        if (holdTimer) clearTimeout(holdTimer);
        holdTimer = undefined;
    };
    const endHold = () => {
        holdTimer = undefined;
        setHolding(false);
        // A load that began during the hold owns the mark now, and restarts the hold when it ends.
        if (!model.loadingAtom()) setSettledBlank(false);
    };
    createEffect(() => {
        if (model.loadingAtom()) return;
        if (isBlankPage(model.urlAtom())) {
            stopTimer();
            setHolding(false);
            setSettledBlank(true);
        } else if (untrack(settledBlank)) {
            stopTimer();
            setHolding(true);
            holdTimer = setTimeout(endHold, BLANK_LOGO_HOLD_MS);
        }
    });
    onCleanup(stopTimer);
    return createMemo(() =>
        showBlankLogo({ url: model.urlAtom(), loading: model.loadingAtom(), settledBlank: settledBlank(), holding: holding() }),
    );
}
