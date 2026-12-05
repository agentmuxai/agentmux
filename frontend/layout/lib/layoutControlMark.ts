// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The mark a pane control puts on a pane in the click's own frame: Minimize and Maximize dim the pane's tile, on opacity
 * alone, so the page answers before the layout change that the click asks for. That change (the tree, every pane's new
 * size) is what makes the frame after the click slow, and it waits for the frame that draws the mark
 * (controls/paneControls.ts), as a close's exit does (layoutClosing.ts `beginLeaving`).
 *
 * Kept beside the model like the closing state, created on first use. A signal, so the tile's style follows it.
 */

import { scaledMs } from "@/app/motion/motion";
import { DURATION_BASE_MS, DURATION_FAST_MS, DURATION_QUICK_MS, EASE_OUT } from "@/app/motion/tokens";
import { createSignal, type Accessor } from "solid-js";
import type { LayoutModel } from "./layoutModel";

/** How the mark looks, in one place: the tile's opacity while it is marked (clearly answered, still readable)... */
export const CONTROL_MARK_OPACITY = 0.6;
/** ...and how long it takes to get there (a motion token; the shorter one under reduced motion). */
const CONTROL_MARK_DURATION = "--duration-quick";
const CONTROL_MARK_DURATION_REDUCED = "--duration-fast";

/** The tile's transition while it is marked. */
export function controlMarkTransition(reduce: boolean): string {
    return `opacity var(${reduce ? CONTROL_MARK_DURATION_REDUCED : CONTROL_MARK_DURATION}) ${EASE_OUT}`;
}

interface MarkState {
    /** Node id → when its mark began (`performance.now()`). */
    marks: Accessor<ReadonlyMap<string, number>>;
    setMarks(next: ReadonlyMap<string, number>): void;
}

const states = new WeakMap<LayoutModel, MarkState>();

function stateOf(model: LayoutModel): MarkState {
    let state = states.get(model);
    if (!state) {
        const [marks, setMarks] = createSignal<ReadonlyMap<string, number>>(new Map());
        state = { marks, setMarks: (next) => setMarks(() => next) };
        states.set(model, state);
    }
    return state;
}

/** The pane's tile dims from this frame on. A second call before the mark ends keeps the first one's time. */
export function beginControlMark(model: LayoutModel, nodeId: string): void {
    const state = stateOf(model);
    if (state.marks().has(nodeId)) return;
    state.setMarks(new Map(state.marks()).set(nodeId, performance.now()));
}

/** The pane's tile is no longer marked: its layout change has been made, or there is none to make. */
export function endControlMark(model: LayoutModel, nodeId: string): void {
    const state = states.get(model);
    if (!state?.marks().has(nodeId)) return;
    const next = new Map(state.marks());
    next.delete(nodeId);
    state.setMarks(next);
}

/** Whether the pane's tile is marked. Reactive. */
export function isControlMarked(model: LayoutModel, nodeId: string): boolean {
    return stateOf(model).marks().has(nodeId);
}

/**
 * How far into a ghost's fade (ms) the pane's dim has got, or 0 when it is not marked. Not reactive. A ghost that takes the
 * place of a pane that merged away carries on from there (tilelayout-shared.tsx), as for a pane leaving by a close. The dim
 * only goes to `CONTROL_MARK_OPACITY` and takes its own time, the ghost's fade goes to 0 over another, so the elapsed time is
 * mapped to the opacity already lost, not copied (a change that waits 160 ms must not start a ghost that is already gone).
 */
export function markedGhostCarryMs(model: LayoutModel, nodeId: string, reduce: boolean): number {
    const since = states.get(model)?.marks().get(nodeId);
    if (since == null) return 0;
    const markMs = scaledMs(reduce ? DURATION_FAST_MS : DURATION_QUICK_MS);
    const ghostMs = scaledMs(reduce ? DURATION_FAST_MS : DURATION_BASE_MS);
    const dimmed = markMs > 0 ? Math.min(1, Math.max(0, performance.now() - since) / markMs) : 1;
    return (1 - CONTROL_MARK_OPACITY) * dimmed * ghostMs;
}
