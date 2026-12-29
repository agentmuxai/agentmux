// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The model facts of a Swarm row's agent, from the window's one runtime store (the row it already reads for stopped
 * and parked agents), keyed by the agent id its pane's meta resolves to (`agentUidOfBlockMeta`). A row without the fields, an agent without a pane or a
 * store that is not there gives null: the row has no model tag, and nothing is guessed
 * (docs/specs/SPEC_SWARM_MODEL_AND_SEAT_TAGS_2026_11_20.md §4.3).
 */

import { readModelFacts, type ModelFacts } from "@/app/agent-model/model-tag";
import { sharedAgentRuntime } from "@/app/store/agent-runtime-live";
import type { AgentUnavailable } from "@/app/store/agent-unavailable";
import { agentUidOfBlockMeta } from "./swarm-open-parked";

export function modelFactsForRow(meta: Record<string, unknown> | undefined): ModelFacts | null {
    // The id the runtime store's rows carry and `agent.open` takes: the pane's agent instance, else its agent id.
    const agentId = agentUidOfBlockMeta(meta);
    if (!agentId) return null;
    try {
        const row = sharedAgentRuntime().rowOf(agentId);
        return row ? readModelFacts(row) : null;
    } catch {
        return null;
    }
}

/** What srv says of the agent of the pane `blockId` once it has no turn, where that is not idle: stopped, or crashed
 * (srv's `error`: its process was killed or crashed, or a per-turn agent's last turn failed. A Stop or an
 * interrupt is not one: srv calls that a normal end). */
export function restingState(blockId: string): "stopped" | "crashed" | null {
    try {
        const state = sharedAgentRuntime().rowOfBlock(blockId)?.state;
        if (state === "stopped") return "stopped";
        return state === "error" ? "crashed" : null;
    } catch {
        return null;
    }
}

const NO_SIGN_IN: AgentUnavailable = { reason: "signed_out", notSignedIn: true };

/** srv's "signed out" for the agent of the pane `blockId`, for a row whose block stores no failure to say it: a launch
 * that stopped at sign-in has run nothing. */
export function signedOutBySrv(blockId: string): AgentUnavailable | null {
    try {
        return sharedAgentRuntime().rowOfBlock(blockId)?.state === "signed_out" ? NO_SIGN_IN : null;
    } catch {
        return null;
    }
}
