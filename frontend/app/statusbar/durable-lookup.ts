// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * What the window knows about the targets of a row's durable action (notification/durable-action.ts). An agent is there while it
 * is on the roster (a signal, so a row's button follows it). A pane is there until srv says its block is gone: the pane may be in
 * another window or in a workspace that is closed, which the reveal reaches, so this window's own tabs cannot answer. Until srv has
 * answered, and when it cannot be asked, the pane is there: a button that is missing for a pane that exists is worse than one
 * that reports (`tellRevealFailure`) a pane that does not.
 */
import { sharedAgentRuntime } from "@/app/store/agent-runtime-live";
import * as MOS from "@/store/mos";
import { createSignal } from "solid-js";
import type { TargetLookup } from "@/app/notification/durable-action";

/** The panes srv has said are gone. */
const [gone, setGone] = createSignal<ReadonlySet<string>>(new Set());

/** Whether a failed read of an object says it is not there (and not that srv could not be reached). */
export function isNotFound(err: unknown): boolean {
    return /not found/i.test(err instanceof Error ? err.message : String(err));
}

/** Whether srv still has the block: true when it does, and when it cannot tell. */
async function blockStillThere(blockId: string): Promise<boolean> {
    try {
        await MOS.callBackendService("object", "GetObject", [MOS.makeORef("block", blockId)], true);
        return true;
    } catch (err) {
        return !isNotFound(err);
    }
}

/** Ask srv about these panes (each once) and remember the ones that are gone; `probe` is srv's answer, for tests. */
export async function checkPaneTargets(blockIds: string[], probe: (blockId: string) => Promise<boolean> = blockStillThere): Promise<void> {
    const ids = [...new Set(blockIds)];
    const answers = await Promise.all(ids.map(async (id) => [id, await probe(id)] as const));
    const next = new Set(gone());
    for (const [id, there] of answers) {
        if (there) next.delete(id);
        else next.add(id);
    }
    setGone(next);
}

export const liveTargets: TargetLookup = {
    paneExists: (blockId) => !gone().has(blockId),
    agentExists: (agentId) => sharedAgentRuntime().rows().some((r) => r.agent_id === agentId),
};
