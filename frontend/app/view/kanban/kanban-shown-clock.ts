// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The board's clocks. A Kanban pane stays mounted behind another tab of its pane, where nobody reads its ages and
// countdowns, so they are held there.

import { createMemo, type Accessor } from "solid-js";

/**
 * The time now, stepping with `tick` while the pane is shown. Held while it is not, so a hidden board redraws nothing
 * on a clock, and brought up to date at once when it is shown again.
 */
export function useShownNow(tick: Accessor<unknown>, visible: () => boolean): () => number {
    const beat = createMemo<number>((n) => (visible() ? (tick(), n + 1) : n), 0);
    return () => (beat(), Date.now());
}
