// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * A pane that has switched to another tab keeps drawing the one before it until the new one is ready, so the switch is
 * one step on screen: no empty pane, and nothing seen moving to its place. The layout's active tab is the new one from
 * the start; only what is drawn waits (`useShownBlockId`). For a switch whose end somebody reports, as when Up in a
 * conversation opens Agent History at a message.
 */

import { createSignal } from "solid-js";

/** The switch shows anyway after this long: a reader that says it is loading is better than a press that does nothing. */
export const KEPT_AT_MOST_MS = 2_500;

const [kept, setKept] = createSignal<ReadonlyMap<string, string>>(new Map());

const owners = new Map<string, object>();

/** The tab the pane `nodeId` keeps drawing, if any. */
export const tabKeptInFront = (nodeId: string): string | undefined => kept().get(nodeId);

/** Keep drawing `blockId` in the pane `nodeId`. Returns the way to stop. A later call for the same pane takes over. */
export function keepTabInFront(nodeId: string, blockId: string): () => void {
    // An earlier call's end leaves a later one alone.
    const token = {};
    owners.set(nodeId, token);
    setKept((was) => new Map(was).set(nodeId, blockId));
    const stop = (): void => {
        clearTimeout(timer);
        if (owners.get(nodeId) !== token) return;
        owners.delete(nodeId);
        setKept((was) => {
            const next = new Map(was);
            next.delete(nodeId);
            return next;
        });
    };
    const timer = setTimeout(stop, KEPT_AT_MOST_MS);
    return stop;
}
