// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Work that follows the agents' events and is read for looking at (Atlas's map, the Fleet lists' reloads), kept out of
 * the way of the keyboard.
 *
 * A change does not recompute inside the write that made it: it is applied on a timer of its own, at once when things
 * are quiet, at most every `PACE_MS` while changes keep coming, and after a pause while the person types. It is never
 * later than `MAX_HOLD_MS`, typing or not.
 */

import { createEffect, createMemo, createSignal, on, onCleanup, type Accessor } from "solid-js";
import { createFrameMemo, type FrameScheduler } from "@/util/frame-memo";
import { MAX_HOLD_MS, msSinceInput, TYPING_PAUSE_MS } from "./stream-scheduler";

export { MAX_HOLD_MS, TYPING_PAUSE_MS };

/** The least time between two recomputations. */
export const PACE_MS = 500;

/** A `FrameScheduler` that runs by the rules above, no sooner than `gatherMs` after it is asked. */
export function pacedByTyping(gatherMs = 0): FrameScheduler {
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
            handle.timer = setTimeout(attempt, gatherMs);
            return handle;
        },
        cancel: (handle) => clearTimeout((handle as { timer?: ReturnType<typeof setTimeout> }).timer),
    };
}

/**
 * `run` at once when things are quiet, else at the person's next pause, and after `MAX_HOLD_MS` at the latest: for
 * work on a clock that can wait a moment. Returns a cancel while `run` is waiting, null when it has run.
 */
export function afterTypingPause(run: () => void): (() => void) | null {
    const latest = performance.now() + MAX_HOLD_MS;
    const wait = () => Math.min(TYPING_PAUSE_MS - msSinceInput(), latest - performance.now());
    if (wait() <= 0) {
        run();
        return null;
    }
    let timer: ReturnType<typeof setTimeout>;
    const attempt = () => {
        const ms = wait();
        if (ms > 0) timer = setTimeout(attempt, ms);
        else run();
    };
    timer = setTimeout(attempt, wait());
    return () => clearTimeout(timer);
}

/** `source`'s changes, passed on by `afterTypingPause`: a tick that falls while the person types waits for them. */
export function createAfterTypingPause(source: Accessor<unknown>): Accessor<number> {
    const [steps, setSteps] = createSignal(0);
    msSinceInput(); // listening starts now, not with the first change
    createEffect(
        on(
            source,
            () => {
                const cancel = afterTypingPause(() => setSteps((n) => n + 1));
                if (cancel) onCleanup(cancel);
            },
            { defer: true }
        )
    );
    return steps;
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
