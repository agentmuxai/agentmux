// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/*
 * The agents in the command palette, live: the window's runtime rows (the Swarm's and My Agents' source)
 * with each agent's seat from the definitions, and what selecting one does: bring its pane forward (the
 * tab or window it is in), or open it as the Swarm's Open does. Agents of the person's other computers
 * follow them (palette-remote-agents.ts).
 */

import { getOpenDefinitionMap } from "@/app/store/agent-pane-state-store";
import { openAgentInActiveTab, sharedAgentRuntime } from "@/app/store/agent-runtime-live";
import type { CommandEntry } from "@/app/store/command-registry";
import { pushNotification } from "@/app/store/global";
import { onMuxEvent } from "@/app/store/mps";
import { WpsEvent } from "@/app/store/mps-events";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import { mergeOpenDefinitions } from "@/app/view/agent/open-agent-panes";
import { revealBlock } from "@/app/util/reveal-block";
import type { AgentRuntime } from "@/types/rpc/AgentRuntime";
import type { AgentSeat } from "@/types/rpc/AgentSeat";
import { afterPaint } from "@/perf/instant-path";
import { createMemo, createSignal, onMount } from "solid-js";
import { agentEntries, remoteAgentEntries } from "./palette-agent-entries";
import { goToRemoteAgent, useRemoteAgentRows } from "./palette-remote-agents";
import { t } from "@/app/i18n/i18n";

/**
 * Where the agent is open, anywhere in this AgentMux. The panes this window knows come first, from memory, so selecting
 * an agent that is open here shows its pane with no call to srv in between; only an agent not open here asks srv for
 * the other windows' panes.
 */
export async function openBlockOf(agentId: string): Promise<string | undefined> {
    const here = getOpenDefinitionMap().get(agentId);
    if (here) return here;
    let panes: Awaited<ReturnType<typeof RpcApi.AgentOpenPanesCommand>>["panes"] = [];
    try {
        panes = (await RpcApi.AgentOpenPanesCommand(TabRpcClient, {}))?.panes ?? [];
    } catch {
        // srv could not say: this window's panes are all there is to go on.
    }
    // Loaded here: the module reads the object store as it is evaluated, which a palette imported
    // everywhere (the command registry, the menus) must not do.
    const { windowId } = await import("@/app/store/window-identity");
    return mergeOpenDefinitions(getOpenDefinitionMap(), panes, windowId()).get(agentId);
}

/** Selecting an agent: show its pane, or open it when it has none. */
export async function goToAgent(agent: Pick<AgentRuntime, "agent_id" | "name">): Promise<void> {
    const blockId = await openBlockOf(agent.agent_id);
    if (blockId) {
        await revealBlock(blockId, { source: "palette" });
        return;
    }
    const why = await openAgentInActiveTab(agent);
    if (why) {
        pushNotification({
            icon: "fa-triangle-exclamation",
            title: t("openFailed.named", { name: agent.name }),
            message: why,
            timestamp: new Date().toISOString(),
            type: "error",
            expiration: Date.now() + 8000,
            debug: { agentId: agent.agent_id, agentName: agent.name, code: "agent-open", detail: { reason: why, source: "palette" } },
        });
    }
}

type SeatMap = ReadonlyMap<string, AgentSeat | undefined>;

// The seats are kept for the life of the window, not read again on every open: the palette shows the last ones at
// once, and a read after the open (and one whenever the agents change) replaces them only when something differs,
// so an answer that changes nothing rebuilds nothing under a person who is typing.
const [seats, setSeats] = createSignal<SeatMap>(new Map());
let seatsKey = "";
let watchingAgents = false;

async function loadSeats(): Promise<void> {
    try {
        const defs = (await RpcApi.ListAgentDefinitionsCommand(TabRpcClient)) ?? [];
        const key = JSON.stringify(defs.map((d) => [d.id, d.seat ?? null]));
        if (key === seatsKey) return;
        seatsKey = key;
        setSeats(new Map(defs.map((d) => [d.id, d.seat] as const)));
    } catch {
        // No seats until srv answers: the agents are listed without them.
    }
}

/** Each agent's seat by id: the last ones read, refreshed after the palette opens and when the agents change. */
function useAgentSeats(): () => SeatMap {
    onMount(() => {
        // Not before the first frame: the read answers after it, with nothing waiting on it.
        afterPaint(() => void loadSeats());
        if (!watchingAgents) {
            watchingAgents = true;
            onMuxEvent(WpsEvent.AgentsChanged, () => void loadSeats());
        }
    });
    return seats;
}

/** The palette's agent entries, following the runtime rows and the definitions. Call inside a component. */
export function usePaletteAgents(live: () => boolean = () => true): () => CommandEntry[] {
    const rows = sharedAgentRuntime().rows;
    const seats = useAgentSeats();
    const remote = useRemoteAgentRows(live);
    return createMemo(() => [...agentEntries(rows(), seats(), goToAgent), ...remoteAgentEntries(remote(), goToRemoteAgent)]);
}
