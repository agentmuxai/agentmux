// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * In a small pane the rows over the Atlas's map give way before the map does: the bar is one short row, its search and
 * the key to the hosts behind a button each. This holds whether the pane is that small and which of the two are open.
 *
 * It goes by the whole pane's size and never by the map's, which grows as the rows fold.
 */

import { createSignal, onCleanup, onMount, type Accessor } from "solid-js";

/** Under this width the bar does not fit in one row, nor do a few hosts. */
export const FOLD_UNDER_W = 420;
/** Under this height the two rows take too much of a pane of any width. */
export const FOLD_UNDER_H = 360;

export interface AtlasFold {
    folded: Accessor<boolean>;
    /** The search field is shown: always in a pane that is not folded. */
    search: Accessor<boolean>;
    setSearch: (open: boolean) => void;
    /** The key to the hosts and lines is shown: always in a pane that is not folded. */
    keys: Accessor<boolean>;
    setKeys: (open: boolean) => void;
}

/** `pane` is the whole pane's element, and `searching` whether its search has text: a search under way is never hidden. */
export function useAtlasFold(pane: () => HTMLElement | undefined, searching: Accessor<boolean>): AtlasFold {
    const [folded, setFolded] = createSignal(false);
    const [search, setSearch] = createSignal(false);
    const [keys, setKeys] = createSignal(false);
    onMount(() => {
        const el = pane();
        if (!el) return;
        const measure = () => {
            if (el.clientWidth > 0) setFolded(el.clientWidth < FOLD_UNDER_W || el.clientHeight < FOLD_UNDER_H);
        };
        measure();
        const ro = typeof ResizeObserver === "function" ? new ResizeObserver(measure) : null;
        ro?.observe(el);
        onCleanup(() => ro?.disconnect());
    });
    return { folded, search: () => !folded() || search() || searching(), setSearch, keys: () => !folded() || keys(), setKeys };
}
