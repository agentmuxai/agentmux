// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Whether the pane a block lives in is hidden because ANOTHER pane in its tab is maximized. `pane-leaf-state.ts`'s
 * `useOffscreenMembers` sets it for every member of the pane's stack; the one visibility signal
 * (`pane-tab-visibility.ts`) reads it, so a pane behind a maximized one counts as dormant rather than as on screen.
 *
 * Why it is a signal and not only the CSS: a maximized pane is drawn in its own overlay, and the tiles behind it keep
 * their layout and are hidden with `visibility: hidden` (`tilelayout.scss`, `.tile-node.tile-hidden`). That leaves a
 * browser pane's placeholder at its real rect, so CSS alone would let its native page draw over the maximized pane.
 * Dormant collapses the native page to 0×0, which the host's airspace logic hides — the same thing a minimized pane
 * already relies on.
 *
 * Kept apart from `pane-minimized.ts` and from `block-component-registry.ts`'s dormancy set on purpose: those say the
 * person minimized the pane (a chip) and that a kept-alive tab is hidden, and both answer other questions too (which
 * panes the "all panes" consumers see). This one says only "a sibling is maximized".
 */

import { createSignal, type Accessor } from "solid-js";

const signals = new Map<string, [Accessor<boolean>, (v: boolean) => void]>();

function signalFor(blockId: string): [Accessor<boolean>, (v: boolean) => void] {
    let sig = signals.get(blockId);
    if (!sig) {
        sig = createSignal<boolean>(false);
        signals.set(blockId, sig);
    }
    return sig;
}

/** Reactive: false for a block never marked, and for a pane in a tab where nothing is maximized. */
export function isBlockMagnifyHidden(blockId: string): Accessor<boolean> {
    return signalFor(blockId)[0];
}

/** Called as the tab's maximized pane changes, and with false when a member leaves the stack. */
export function setBlockMagnifyHidden(blockId: string, hidden: boolean): void {
    // Nothing to record for a block that was never hidden.
    if (!hidden && !signals.has(blockId)) return;
    signalFor(blockId)[1](hidden);
}
