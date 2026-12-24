// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The split row's four pictures: the pane, the half the new one takes filled with the accent colour, and an arrow in the
 * other half pointing to it. Left is right mirrored and up is down mirrored, so they read as one set.
 */

import type { JSX } from "solid-js";

type Side = "left" | "right" | "up" | "down";

// In a 24 by 20 box: the pane is x 1 to 23, y 1 to 19, with corners of radius 3.
const HALF: Record<Side, string> = {
    left: "M12 1H4a3 3 0 0 0-3 3v12a3 3 0 0 0 3 3h8z",
    right: "M12 1h8a3 3 0 0 1 3 3v12a3 3 0 0 1-3 3h-8z",
    up: "M1 10V4a3 3 0 0 1 3-3h16a3 3 0 0 1 3 3v6z",
    down: "M1 10v6a3 3 0 0 0 3 3h16a3 3 0 0 0 3-3v-6z",
};

const ARROW: Record<Side, string> = {
    left: "M20 10h-5M17.5 7.5 15 10l2.5 2.5",
    right: "M4 10h5M6.5 7.5 9 10l-2.5 2.5",
    up: "M12 17v-4.5M9.5 14.5 12 12l2.5 2.5",
    down: "M12 3v4.5M9.5 5.5 12 8l2.5-2.5",
};

export function splitGlyph(side: Side): () => JSX.Element {
    return () => (
        <svg class="split-glyph" data-side={side} width="24" height="20" viewBox="0 0 24 20" fill="none" aria-hidden="true">
            <path d={HALF[side]} fill="var(--accent-color)" />
            <rect x="1" y="1" width="22" height="18" rx="3" stroke="currentColor" stroke-width="1.5" />
            <path d={ARROW[side]} stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round" />
        </svg>
    );
}
