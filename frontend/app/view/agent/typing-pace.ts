// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Work that follows the agents' events and is read for looking at (Atlas's map), kept out of the way of the keyboard.
 * A change does not recompute inside the write that made it: it is applied on a timer of its own, at once when things
 * are quiet, at most every `PACE_MS` while changes keep coming, and after a pause while the person types. It is never
 * later than `MAX_HOLD_MS`, typing or not.
 */

import { createMemo, type Accessor } from "solid-js";
import { createFrameMemo, type FrameScheduler } from "@/util/frame-memo";
import { msSinceInput } from "./stream-scheduler";

/** The least time between two recomputations. */
export const PACE_MS = 500;
/** The person has paused when they have given no input for this long. */
export const TYPING_PAUSE_MS = 500;
/** A change waits no longer than this for a pause. */
export const MAX_HOLD_MS = 2000;

/** A `FrameScheduler` for `createFrameMemo` that runs by the rules above instead of on the next frame. */
function pacedByTyping(): FrameScheduler {
    let lastRun = Number.NEGATIVE_INFINITY;
    return {
        request(run) {
            const latest = performance.now() + MAX_HOLD_MS;
            const handle: { timer?: ReturnType<typeof setTimeout> } = {};
            const attempt = () => {
                const now = performance.now();
                const wait = Math.min(Math.max(lastRun + PACE_MS - now, TYPING_PAUSE_MS - msSinceInput()), latest - now);
                if (wait > 0) {
                    handle.timer = setTimeout(attempt, wait);
                    return;
                }
                lastRun = now;
                run();
            };
            msSinceInput(); // listening starts with the first change, not with the first try
            handle.timer = setTimeout(attempt, 0);
            return handle;
        },
        cancel: (handle) => clearTimeout((handle as { timer?: ReturnType<typeof setTimeout> }).timer),
    };
}

/**
 * `compute`, recomputed by the rules above. `atOnce` reads what the person themselves just changed (a filter, the pane
 * coming into view): when it changes, the value is computed again straight away.
 */
export function createPacedMemo<T>(compute: () => T, atOnce: () => void = () => {}): Accessor<T> {
    const paced = createMemo(() => {
        atOnce();
        return createFrameMemo(compute, pacedByTyping());
    });
    return () => paced()();
}
