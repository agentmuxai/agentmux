// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Which panes (and which single tabs of a pane) are closing: from the click on X until the pane
 * is gone, or the close is kept. The pane header, the minimized row and a tab pill read it to
 * show "Closing…" from the first frame. SPEC_PANE_CLOSING_INDICATOR_AND_FASTER_CLOSE_2026_10_28.md §2.
 *
 * Kept beside the model rather than on it, so a layout model built by hand (a test's) needs
 * nothing extra; the state is created on first use. Signals, so a read in a memo follows it.
 */

import { createSignal, type Accessor } from "solid-js";
import type { CloseTrace } from "./closeTrace";
import type { LayoutModel } from "./layoutModel";
import type { BeforeDeleteHooks } from "./types";

interface ClosingState {
    /** Node id → how many tabs the pane being closed holds. */
    nodes: Accessor<ReadonlyMap<string, number>>;
    setNodes(next: ReadonlyMap<string, number>): void;
    /** Node id → when its exit began (`performance.now()`): a pane that is leaving the layout, not only asking to. */
    leaving: Accessor<ReadonlyMap<string, number>>;
    setLeaving(next: ReadonlyMap<string, number>): void;
    /** Block ids whose own tab is closing while the pane stays. */
    blocks: Accessor<ReadonlySet<string>>;
    setBlocks(next: ReadonlySet<string>): void;
}

const states = new WeakMap<LayoutModel, ClosingState>();

function stateOf(model: LayoutModel): ClosingState {
    let state = states.get(model);
    if (!state) {
        const [nodes, setNodes] = createSignal<ReadonlyMap<string, number>>(new Map());
        const [blocks, setBlocks] = createSignal<ReadonlySet<string>>(new Set());
        const [leaving, setLeaving] = createSignal<ReadonlyMap<string, number>>(new Map());
        state = {
            nodes,
            setNodes: (next) => setNodes(() => next),
            blocks,
            setBlocks: (next) => setBlocks(() => next),
            leaving,
            setLeaving: (next) => setLeaving(() => next),
        };
        states.set(model, state);
    }
    return state;
}

/** The pane is closing: set before the close's first await, so the next frame shows it. */
export function beginClosing(model: LayoutModel, nodeId: string, tabs: number): void {
    const state = stateOf(model);
    state.setNodes(new Map(state.nodes()).set(nodeId, Math.max(1, tabs)));
}

/** The pane is no longer closing: it is gone, or the close was kept. */
export function endClosing(model: LayoutModel, nodeId: string): void {
    const state = states.get(model);
    if (!state?.nodes().has(nodeId)) return;
    const next = new Map(state.nodes());
    next.delete(nodeId);
    state.setNodes(next);
}

/**
 * The pane is leaving: the close has passed its guards and nothing can keep the pane any more, so its own exit
 * (a fade, `.tile-leaving`) begins in this frame, and the layout change that takes it out of the tree follows
 * once that frame is drawn. Not set while a prompt or a shutdown holds the pane.
 */
export function beginLeaving(model: LayoutModel, nodeId: string): void {
    const state = stateOf(model);
    state.setLeaving(new Map(state.leaving()).set(nodeId, performance.now()));
}

/** The pane is no longer leaving: it is gone from the layout, or the change did not take it out. */
export function endLeaving(model: LayoutModel, nodeId: string): void {
    const state = states.get(model);
    if (!state?.leaving().has(nodeId)) return;
    const next = new Map(state.leaving());
    next.delete(nodeId);
    state.setLeaving(next);
}

/** Whether the pane's own exit is under way. Reactive. */
export function isLeaving(model: LayoutModel, nodeId: string): boolean {
    return stateOf(model).leaving().has(nodeId);
}

/** How long the pane's exit has been going, in ms, or 0 when it is not leaving. Not reactive. */
export function leavingForMs(model: LayoutModel, nodeId: string): number {
    const since = states.get(model)?.leaving().get(nodeId);
    return since == null ? 0 : Math.max(0, performance.now() - since);
}

/** How many tabs the closing pane holds, or 0 when it is not closing. Reactive. */
export function closingTabs(model: LayoutModel, nodeId: string): number {
    return stateOf(model).nodes().get(nodeId) ?? 0;
}

/** One tab of a pane that stays is closing. */
export function beginClosingBlock(model: LayoutModel, blockId: string): void {
    const state = stateOf(model);
    state.setBlocks(new Set(state.blocks()).add(blockId));
}

export function endClosingBlock(model: LayoutModel, blockId: string): void {
    const state = states.get(model);
    if (!state?.blocks().has(blockId)) return;
    const next = new Set(state.blocks());
    next.delete(blockId);
    state.setBlocks(next);
}

/** Whether this tab's own close is under way. Reactive. */
export function isBlockClosing(model: LayoutModel, blockId: string): boolean {
    return stateOf(model).blocks().has(blockId);
}

/**
 * Ask the close guards about `data` (a pane, or one tab of it) and say whether the close goes on. The one
 * confirmation of a close, for a pane and for a tab (SPEC_AGENT_PANE_CLOSE_GRACEFUL_SHUTDOWN_2026_09_18.md §4.6).
 *
 * A person's answer to a prompt: the prompt is the indicator, so `closing.pause` puts the normal look back
 * while it is open and `closing.resume` shows closing again on yes. The asks are done when the first prompt
 * opens, so the wait on a person is its own phase of the trace. The caller checks `model.beforeNodeDelete` is set.
 */
export async function askBeforeClose(
    model: LayoutModel,
    data: TabLayoutData,
    trace: CloseTrace,
    closing: { pause(): void; resume(): void }
): Promise<boolean> {
    let probed = false;
    const hooks: BeforeDeleteHooks = {
        async asking(answer) {
            if (!probed) trace.mark("probes");
            probed = true;
            closing.pause();
            const yes = await answer;
            if (yes) closing.resume();
            trace.mark("prompt");
            return yes;
        },
    };
    const proceed = await model.beforeNodeDelete(data, hooks);
    if (!proceed) trace.mark("kept");
    else if (!probed) trace.mark("probes");
    return proceed;
}

/**
 * Hold the fade of a closed pane's ghost to the clock its delay was read on (`madeAt`, `performance.now()`). A CSS
 * animation's own clock starts at the first frame drawn after it is made, while the pane's fade, on the compositor,
 * has gone on: after a late frame the ghost showed the pane brighter than it was last drawn, one flash on the way
 * out. Called in a frame callback, before that frame is drawn.
 */
export function pinFadeStart(el: Element, madeAt: number): void {
    for (const animation of el.getAnimations?.() ?? []) animation.startTime = madeAt;
}
