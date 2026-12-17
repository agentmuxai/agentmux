// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * A tile's `inert` attribute, set and cleared one tile to a frame, after the paint of the maximize or the restore.
 *
 * A tile behind a maximized pane is `inert` so its hidden controls leave the tab order and the pointer (TileLayout.core.tsx).
 * Toggling it on thirteen tiles in the task of the layout change was most of the restore's long frame: in a test with the
 * restore's other costs switched off one at a time, that toggle alone was about 185 of 282 ms, the style and accessibility
 * work of a whole subtree per tile. The hidden tile is already transparent and takes no pointer (`.tile-hidden > .tile-leaf`,
 * tilelayout.scss), so for the few frames before its own turn a restored tile only takes no click yet and a hidden one can
 * still be reached by Tab. The tile the person is on (the maximized one or the focused one) goes first.
 */

import { afterPaint } from "@/perf/instant-path";
import { createEffect, createSignal, onCleanup, untrack, type Accessor } from "solid-js";

/** How long to wait for a frame before taking the next tile anyway (a hidden window draws none). */
export const INERT_FRAME_FALLBACK_MS = 100;

interface Turn {
    apply: () => void;
}

const turns = new Map<string, Turn>();
let cancelStep: (() => void) | null = null;

function step(): void {
    cancelStep = null;
    const next = turns.entries().next();
    if (next.done) return;
    const [nodeId, turn] = next.value;
    turns.delete(nodeId);
    turn.apply();
    schedule();
}

function schedule(): void {
    if (cancelStep || turns.size === 0) return;
    let done = false;
    const once = () => {
        if (done) return;
        done = true;
        clearTimeout(timer);
        step();
    };
    const stopFrame = afterPaint(once);
    const timer = setTimeout(once, INERT_FRAME_FALLBACK_MS);
    cancelStep = () => {
        done = true;
        clearTimeout(timer);
        stopFrame();
        cancelStep = null;
    };
}

/** Asks for `apply` in the tile's turn: `first` puts it ahead of the others, asking again keeps the tile's place. */
function takeTurn(nodeId: string, first: boolean, apply: () => void): void {
    const waiting = turns.get(nodeId);
    if (waiting) {
        waiting.apply = apply;
        return;
    }
    if (first) {
        const rest = [...turns];
        turns.clear();
        turns.set(nodeId, { apply });
        for (const [id, t] of rest) turns.set(id, t);
    } else {
        turns.set(nodeId, { apply });
    }
    schedule();
}

function leaveTurn(nodeId: string): void {
    if (!turns.delete(nodeId)) return;
    if (turns.size === 0 && cancelStep) cancelStep();
}

/**
 * The tile's `inert` value: `want()` at once when the tile first draws, and after that in the tile's turn, so a change of
 * `want` that comes with a layout change does not add its style work to that change's frame.
 */
export function useDeferredInert(nodeId: string, want: Accessor<boolean>, first: Accessor<boolean>): Accessor<boolean> {
    const [inert, setInert] = createSignal(untrack(want));
    createEffect(() => {
        const value = want();
        if (untrack(inert) === value) {
            leaveTurn(nodeId);
            return;
        }
        takeTurn(nodeId, untrack(first), () => setInert(value));
    });
    onCleanup(() => leaveTurn(nodeId));
    return inert;
}
