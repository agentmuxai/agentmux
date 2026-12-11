// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The live model facts an agent's icon should follow: the window's agent-runtime store row for the agent a pane's meta
 * names, read through `readModelFacts` — the same facts Agents status and the Swarm's model tag show. The row is a
 * signal, so a model change (`Agents update`, the model menu, a fresh session) rebuilds the icon with no restart. A
 * pane with no runtime row, a store that is not there (tests) or an agent the store doesn't know reads null: the icon
 * falls back to the pane's own meta, and never to a guess.
 */

import { readModelFacts, type ModelFacts } from "@/app/agent-model/model-tag";
import { sharedAgentRuntime } from "@/app/store/agent-runtime-live";
import type { AgentRuntime } from "@/types/rpc/AgentRuntime";

/** The agent id a pane's meta resolves to, by the keys the runtime store indexes on. */
function agentUidOfMeta(meta: Record<string, unknown> | null | undefined): string {
    for (const key of ["agentInstanceId", "agentId"]) {
        const value = meta?.[key];
        if (typeof value === "string" && value !== "") return value;
    }
    return "";
}

/** The pane's agent's live model facts, or null when nothing (or no store) says. Read inside a reactive scope. */
export function effectiveModelFacts(meta: Record<string, unknown> | null | undefined): ModelFacts | null {
    const agentId = agentUidOfMeta(meta);
    if (!agentId) return null;
    try {
        const row = sharedAgentRuntime().rowOf(agentId);
        return row ? readModelFacts(row) : null;
    } catch {
        return null;
    }
}

/** The model facts of a runtime row My Agents already holds, or null. */
export function runtimeModelFacts(runtime: AgentRuntime | null | undefined): ModelFacts | null {
    return runtime ? readModelFacts(runtime) : null;
}
