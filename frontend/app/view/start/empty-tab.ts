// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * What an empty tab knows and does: which agent is the foreman, how it is, and handing it the person's words
 * (SPEC_FRIENDLY_START_2026_12_31.md §2, §2.1).
 */

import { createSignal } from "solid-js";

import { goToAgent, openBlockOf } from "@/app/modals/palette-agents";
import { sharedAgentRuntime } from "@/app/store/agent-runtime-live";
import { createBlock } from "@/app/store/block-layout-actions";
import { askForFirstStart, firstStartForeman } from "@/app/store/first-start-state";
import { atoms } from "@/app/store/global";
import type { AgentDefinition } from "@/app/store/rpc-api";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import { giveWords } from "@/app/store/words-for-pane";
import type { AgentRuntime } from "@/types/rpc/AgentRuntime";

import { requestSignIn } from "../agent/flows/sign-in-request";

export const EMPTY_TAB_SETTING = "window:emptytabstart";

export const emptyTabStartOn = (): boolean => (atoms.settingsAtom() as Record<string, unknown> | null)?.[EMPTY_TAB_SETTING] !== false;

// Kept for the life of the window, so a later tab draws at once with what the last one read.
const [agents, setAgents] = createSignal<AgentDefinition[]>();

/** The agents as last read; empty until then. */
export const knownAgents = (): AgentDefinition[] => agents() ?? [];

export async function loadForeman(): Promise<void> {
    try {
        setAgents((await RpcApi.ListAgentDefinitionsCommand(TabRpcClient)) ?? []);
    } catch (e) {
        // What is already known stays.
        console.warn("[empty-tab] couldn't read the agents", e);
    }
}

export interface Foreman {
    agent_id: string;
    name: string;
}

/** The first start's agent, else whoever holds the foreman's seat. `undefined` while nothing is known, `null` for none. */
export function foreman(): Foreman | null | undefined {
    const first = firstStartForeman();
    const list = agents();
    if (!list) return first ? { agent_id: first, name: "" } : undefined;
    const found = list.find((a) => a.id === first) ?? list.find((a) => a.seat?.role === "foreman");
    return found ? { agent_id: found.id, name: found.name } : null;
}

export const runtimeOf = (agentId: string): AgentRuntime | undefined =>
    sharedAgentRuntime()
        .rows()
        .find((r) => r.agent_id === agentId);

/** Show the foreman where it is open, else open it in this tab. Returns its pane. */
export async function goToForeman(who: Foreman): Promise<string | undefined> {
    await goToAgent(who);
    return openBlockOf(who.agent_id);
}

/** Hand the foreman the person's words. False when no pane took them, so they stay in the box. */
export async function askForeman(who: Foreman, words: string, signIn: boolean): Promise<boolean> {
    const blockId = await goToForeman(who);
    if (!blockId) return false;
    if (signIn) requestSignIn(blockId);
    return giveWords(blockId, words);
}

export async function signInForeman(who: Foreman): Promise<void> {
    const blockId = await goToForeman(who);
    if (blockId) requestSignIn(blockId);
}

export async function chooseAi(): Promise<void> {
    askForFirstStart(await createBlock({ meta: { view: "agent" } }));
}

/** A pane as the "+" menu's item of that name opens it. */
export async function openWidget(key: "agent" | "terminal" | "browser"): Promise<void> {
    const widget = atoms.fullConfigAtom()?.widgets?.[`defwidget@${key}`];
    if (widget) await createBlock(widget.blockdef);
}
