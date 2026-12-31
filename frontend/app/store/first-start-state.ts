// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Where the first start stands (SPEC_FIRST_START_PROVIDER_THEN_FOREMAN_2026_12_28.md §5). What lasts is on the Client
 * object: srv writes `pending` at a first launch only, so an upgrade never sees the screen. Who asked for it again,
 * and whether there is a foreman, are this window's own.
 */

import { createSignal } from "solid-js";

import { atoms } from "@/app/store/global";
import * as MOS from "@/app/store/mos";
import { ObjectService } from "@/app/store/services";
import { hostLacks } from "@/util/host-caps";

const STATE_KEY = "first_start:state";
const FOREMAN_KEY = "first_start:foreman";
const UNSPOKEN_KEY = "first_start:unspoken";

/** `pending`: a new install that has neither finished nor skipped it. */
export type FirstStartState = "pending" | "skipped" | "done";

const clientMeta = (key: string): string => {
    const value = (atoms.client?.()?.meta as Record<string, unknown> | undefined)?.[key];
    return typeof value === "string" ? value : "";
};

export const firstStartState = (): string => clientMeta(STATE_KEY);
/** The id of the agent the first start made, or "". */
export const firstStartForeman = (): string => clientMeta(FOREMAN_KEY);
/** That id until the person has said something to it: it is sent no opening turn until then. */
export const firstStartUnspoken = (): string => clientMeta(UNSPOKEN_KEY);

/** AgentMux Web installs nothing and its sign-in is a later slice (spec §9): no first start there. */
export const firstStartOffered = (): boolean => !hostLacks("localCliInstall");

export async function writeFirstStart(patch: { state?: FirstStartState; foreman?: string; unspoken?: string }): Promise<void> {
    const client = atoms.client?.();
    if (!client) return;
    const meta: Record<string, string | null> = {};
    if (patch.state) meta[STATE_KEY] = patch.state;
    if (patch.foreman !== undefined) meta[FOREMAN_KEY] = patch.foreman || null;
    if (patch.unspoken !== undefined) meta[UNSPOKEN_KEY] = patch.unspoken || null;
    await ObjectService.UpdateObjectMeta(MOS.makeORef("client", client.oid), meta as MetaType);
}

// The panes the person asked for the first start in. Not kept: a restart or a closed pane forgets it.
const [asked, setAsked] = createSignal<ReadonlySet<string>>(new Set());

export const askedForFirstStart = (blockId: string): boolean => asked().has(blockId);
export const askForFirstStart = (blockId: string): void => void setAsked((prev) => new Set(prev).add(blockId));
export function dropFirstStartAsk(blockId: string): void {
    setAsked((prev) => {
        const next = new Set(prev);
        next.delete(blockId);
        return next;
    });
}

// Set from the agent list whenever a pane has loaded it, for the places that have no list (the palette).
const [foremanSeen, setForemanSeen] = createSignal(false);
export const noteForeman = (present: boolean): void => void setForemanSeen(present);
export const foremanKnown = (): boolean => foremanSeen();
