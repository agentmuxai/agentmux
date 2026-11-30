// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Highlighted tokens reach a preview's DOM a slice of lines at a time.
 *
 * When Shiki resolves, every line of a block swaps its plain text for one `<span class="sh-tok">` per token, each with
 * its own colour variables. A 300-line block is about 2,800 spans and the same number of style invalidations landing in
 * one task (measured: one such task held 340 ms of style recalculation, in a pane the person was not typing in). The
 * text is the same before and after, so nothing moves; only the colours arrive, and they can arrive over a few frames.
 */

import type { CodeToken } from "./highlight";

/** Tokens (spans) a slice may add. A block with this many or fewer in all is applied in one go, as before. */
export const SPANS_PER_SLICE = 400;

/**
 * Where each slice ends, as a count of lines from the top: `[40, 79, 120]` means the first slice applies lines 0 to 39,
 * the second 40 to 78, the third 79 to 119. Every slice but the last holds at least one line and as many as fit in
 * `budget` spans (a single line over the budget is a slice of its own). A line with no tokens counts as one.
 */
export function sliceEnds(lines: readonly (CodeToken[] | null)[], budget: number = SPANS_PER_SLICE): number[] {
    const ends: number[] = [];
    let spans = 0;
    for (let i = 0; i < lines.length; i++) {
        const n = Math.max(1, lines[i]?.length ?? 0);
        if (spans > 0 && spans + n > budget) {
            ends.push(i);
            spans = 0;
        }
        spans += n;
    }
    ends.push(lines.length);
    return ends;
}

/**
 * Applies `ends` one a frame through `apply(lineCount)`, the first at once. `later` runs a step on a later frame; a
 * step is not run once `cancelled()` is true. `waitFor()` true holds the next step another frame (the person is typing).
 */
export function applyInSlices(
    ends: readonly number[],
    apply: (lineCount: number) => void,
    later: (step: () => void) => void,
    cancelled: () => boolean,
    waitFor: () => boolean = () => false
): void {
    apply(ends[0]);
    let k = 1;
    const step = (): void => {
        if (cancelled()) return;
        if (waitFor()) return later(step);
        apply(ends[k++]);
        if (k < ends.length) later(step);
    };
    if (ends.length > 1) later(step);
}
