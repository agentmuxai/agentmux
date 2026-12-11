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

/** The pane agent's live runtime row, or null when nothing (or no store) knows it. Read inside a reactive scope. */
export function effectiveAgentRuntime(meta: Record<string, unknown> | null | undefined): AgentRuntime | null {
    const agentId = agentUidOfMeta(meta);
    if (!agentId) return null;
    try {
        return sharedAgentRuntime().rowOf(agentId) ?? null;
    } catch {
        return null;
    }
}

/** The pane's agent's live model facts, or null when nothing (or no store) says. Read inside a reactive scope. */
export function effectiveModelFacts(meta: Record<string, unknown> | null | undefined): ModelFacts | null {
    const row = effectiveAgentRuntime(meta);
    return row ? readModelFacts(row) : null;
}

/**
 * The harness the agent runs now, from the same live row: a move (for example to the Antigravity CLI) changes it
 * without a reload. Falls back to the pane's own provider or a quick launch's agent id, as the header does.
 */
export function effectiveProvider(meta: Record<string, unknown> | null | undefined): string | null {
    const row = effectiveAgentRuntime(meta);
    if (row?.provider) return row.provider;
    const provider = meta?.["agentProvider"];
    if (typeof provider === "string" && provider.length > 0) return provider;
    const agentId = meta?.["agentId"];
    return typeof agentId === "string" && agentId.length > 0 ? agentId : null;
}

/** The model facts of a runtime row My Agents already holds, or null. */
export function runtimeModelFacts(runtime: AgentRuntime | null | undefined): ModelFacts | null {
    return runtime ? readModelFacts(runtime) : null;
}
