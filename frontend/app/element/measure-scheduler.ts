// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * One frame callback for the looks that keep a strip's chrome current: the tab strip's step, the edge fades and
 * the reveal of the selected tab. Each reads the layout, and each used to ask for a frame of its own, run in
 * whatever order they happened to wake. Here they share the window's one frame and run in a fixed order: the
 * step first (it writes the widths the tabs get), then the fades, then the reveal, which read those widths.
 *
 * A look asked for while a frame runs waits for the next frame, as a frame asked for inside a frame always did.
 */

import { untrack } from "solid-js";
import { invalidateDragRects } from "@/app/drag/drag-rects";
import { gestureOn, onGesture } from "@/app/drag/gesture";

/** The order looks run in within a frame. */
export const MEASURE_STEP = 0;
export const MEASURE_FADE = 1;
export const MEASURE_REVEAL = 2;
export type MeasurePhase = typeof MEASURE_STEP | typeof MEASURE_FADE | typeof MEASURE_REVEAL;

export interface MeasureTask {
    /** Run the look in the next frame, once however often it is asked for before then. */
    request(): void;
    /** Take back a look that was asked for and has not run. */
    cancel(): void;
}

interface Task {
    phase: MeasurePhase;
    run: () => void;
    afterSplitterDrag: boolean;
}

const pending = new Set<Task>();
/** The looks of the frame that is running, still to run. */
let due: Task[] = [];
let frame: number | undefined;
/** Looks that wait for the pane border drag in progress to end. */
const parked = new Set<Task>();
let watchingDrag = false;

function runFrame(): void {
    frame = undefined;
    // Every change to a strip (a resize, a tab that comes or goes, a scroll) asks for a look: the rects a drag keeps are from before it.
    invalidateDragRects();
    // A sort is stable: looks of one phase run in the order they were asked for.
    due = [...pending].sort((a, b) => a.phase - b.phase);
    pending.clear();
    while (due.length > 0) {
        const task = due.shift()!;
        try {
            task.run();
        } catch (e) {
            // One look that fails does not take the frame's other looks with it; the error is still reported.
            queueMicrotask(() => {
                throw e;
            });
        }
    }
}

function ask(task: Task): void {
    pending.add(task);
    if (frame === undefined) frame = requestAnimationFrame(runFrame);
}

function releaseParked(on: boolean): void {
    if (on) return;
    const waiting = [...parked];
    parked.clear();
    for (const task of waiting) ask(task);
}

/**
 * A look of `phase`. With `afterSplitterDrag`, one asked for while a pane border is dragged waits for the drag
 * to end and runs once then: the strip's room changes on every frame of the drag, and each look reads the layout.
 */
export function measureTask(phase: MeasurePhase, run: () => void, opts: { afterSplitterDrag?: boolean } = {}): MeasureTask {
    const task: Task = { phase, run, afterSplitterDrag: opts.afterSplitterDrag === true };
    return {
        request() {
            if (task.afterSplitterDrag && untrack(() => gestureOn("splitter"))) {
                if (!watchingDrag) {
                    watchingDrag = true;
                    onGesture("splitter", releaseParked);
                }
                parked.add(task);
                return;
            }
            ask(task);
        },
        cancel() {
            parked.delete(task);
            pending.delete(task);
            const at = due.indexOf(task);
            if (at !== -1) due.splice(at, 1);
            if (pending.size === 0 && frame !== undefined) {
                cancelAnimationFrame(frame);
                frame = undefined;
            }
        },
    };
}
