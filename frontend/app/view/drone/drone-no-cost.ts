// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// What the trigger editor says when a step's agent runs on a provider that reports no cost: the spending caps can't stop
// its runs (docs/specs/SPEC_JOBS_AND_TEMPLATES_2026_10_24.md §5.3). An Agent step runs Claude Code, which reports one, so
// only a Message or a Spawn step can name such an agent.

import { getProvider, resolveProviderAlias } from "@/app/view/agent/providers";
import type { AgentDefinition } from "@/app/store/rpc-api";
import type { DroneGraph } from "@/types/rpc/DroneGraph";

/** The timeout srv gives a job on such a provider that names none (`job_caps::NO_COST_TIMEOUT_MINUTES`). */
export const NO_COST_TIMEOUT_MINUTES = 60;

export interface NoCostStep {
    /** The agent's name. */
    agent: string;
    /** The provider's name, as the app shows it. */
    provider: string;
    /**
     * The drone is the one step a Schedule entry is made of (a `response` after a step called `act`): srv weighs it as
     * that message or spawn, so its run is the agent's turn and the timeout stops it. Any other drone's run ends without
     * waiting for the agent, and no timeout bounds what the agent then spends.
     */
    timeoutLimitsIt: boolean;
}

/** The agent `who` names, as srv reads it (`job_caps::agent_named`): its id, else its slug or name. */
function agentNamed(agents: readonly AgentDefinition[], who: string): AgentDefinition | undefined {
    const wanted = who.trim();
    if (!wanted) return undefined;
    const lower = wanted.toLowerCase();
    return agents.find((a) => a.id === wanted) ?? agents.find((a) => (a.slug ?? "").toLowerCase() === lower || a.name.toLowerCase() === lower);
}

/** The first step of `graph` that starts or messages an agent whose runs report no cost, or null. */
export function noCostStep(graph: DroneGraph | undefined, agents: readonly AgentDefinition[]): NoCostStep | null {
    const nodes = graph?.nodes ?? [];
    for (const node of nodes) {
        const kind = node.data?.kind;
        const who = kind === "message" ? node.data.to : kind === "spawn" ? node.data.leader : undefined;
        if (typeof who !== "string") continue;
        const agent = agentNamed(agents, who);
        // srv takes a provider it doesn't know to report a cost, so no line for one. An agent whose provider comes only
        // from its memory bundle gets no line here either: srv still holds it to the rule.
        const id = resolveProviderAlias((agent?.provider ?? "").trim());
        const provider = id ? getProvider(id) : undefined;
        if (!agent || !provider || id === "claude") continue;
        return {
            agent: agent.name,
            provider: provider.displayName,
            timeoutLimitsIt: nodes.length === 2 && node.id === "act",
        };
    }
    return null;
}
