// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * A pane that has switched to another tab keeps drawing the one before it until the new one is ready, so the switch is
 * one step on screen: no empty pane, and nothing seen moving to its place. The layout's active tab is the new one from
 * the start; only what is drawn waits (`useShownBlockId`). For a switch whose end somebody reports, as when Up in a
 * conversation opens Agent History at a message.
 */

import { createSignal, untrack } from "solid-js";

/** The switch shows anyway after this long: a reader that says it is loading is better than a press that does nothing. */
export const KEPT_AT_MOST_MS = 2_500;

interface Kept {
    blockId: string;
    isNext: (blockId: string) => boolean;
}
const [kept, setKept] = createSignal<ReadonlyMap<string, Kept>>(new Map());

/** The tab the pane `nodeId` draws instead of its `active` one, if any. */
export function tabKeptInFront(nodeId: string, active: string): string | undefined {
    const now = kept().get(nodeId);
    return now?.isNext(active) ? now.blockId : undefined;
}

/**
 * Keep drawing `blockId` in the pane `nodeId` while its active tab is the one that gets ready (`isNext`): any other tab
 * the person chooses meanwhile is shown at once. Returns the way to stop. A later call for the same pane takes over.
 */
export function keepTabInFront(nodeId: string, blockId: string, isNext: (blockId: string) => boolean): () => void {
    const mine: Kept = { blockId, isNext };
    setKept((was) => new Map(was).set(nodeId, mine));
    const stop = (): void => {
        clearTimeout(timer);
        // An earlier call's end leaves a later one alone.
        if (untrack(kept).get(nodeId) !== mine) return;
        setKept((was) => {
            const next = new Map(was);
            next.delete(nodeId);
            return next;
        });
    };
    const timer = setTimeout(stop, KEPT_AT_MOST_MS);
    return stop;
}
