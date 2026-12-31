// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Where the first start stands, kept on the Client object: srv writes `pending` at a first launch only, so an
 * upgrade never sees the screen (SPEC_FIRST_START_PROVIDER_THEN_FOREMAN_2026_12_28.md §5).
 */

import { atoms } from "@/app/store/global";
import * as MOS from "@/app/store/mos";
import { ObjectService } from "@/app/store/services";

const STATE_KEY = "first_start:state";
const FOREMAN_KEY = "first_start:foreman";

/** `pending`: a new install. `open`: the person asked for it again. */
export type FirstStartState = "pending" | "open" | "skipped" | "done";

const clientMeta = (key: string): string => {
    const value = (atoms.client?.()?.meta as Record<string, unknown> | undefined)?.[key];
    return typeof value === "string" ? value : "";
};

export const firstStartState = (): string => clientMeta(STATE_KEY);
/** The id of the agent the first start made, or "". */
export const firstStartForeman = (): string => clientMeta(FOREMAN_KEY);

export async function writeFirstStart(patch: { state?: FirstStartState; foreman?: string }): Promise<void> {
    const client = atoms.client?.();
    if (!client) return;
    const meta: Record<string, string> = {};
    if (patch.state) meta[STATE_KEY] = patch.state;
    if (patch.foreman) meta[FOREMAN_KEY] = patch.foreman;
    await ObjectService.UpdateObjectMeta(MOS.makeORef("client", client.oid), meta as MetaType);
}
