// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { createEffect, createMemo, createSignal, type Accessor } from "solid-js";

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
 * page until the new one paints. The mark goes when that load ends.
 */
export function showBlankLogo(f: { url: string; loading: boolean; settledBlank: boolean }): boolean {
    return isBlankPage(f.url) || (f.loading && f.settledBlank);
}

/**
 * The mark's show/hide state for a pane. `settledBlank` is whether the last page that finished loading (or the
 * pane's first address, before any load) was blank; it is only updated when no load is running.
 */
export function useBlankLogo(model: { urlAtom: Accessor<string>; loadingAtom: Accessor<boolean> }): Accessor<boolean> {
    const [settledBlank, setSettledBlank] = createSignal(isBlankPage(model.urlAtom()));
    createEffect(() => {
        if (!model.loadingAtom()) setSettledBlank(isBlankPage(model.urlAtom()));
    });
    return createMemo(() =>
        showBlankLogo({ url: model.urlAtom(), loading: model.loadingAtom(), settledBlank: settledBlank() }),
    );
}
