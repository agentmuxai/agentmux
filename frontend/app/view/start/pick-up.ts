// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** What "Pick up again" lists: agents waiting for the person, then the ones used last
 *  (SPEC_FRIENDLY_START_2026_12_31.md §2). */

import type { AgentDefinition } from "@/app/store/rpc-api";
import type { AgentRuntime } from "@/types/rpc/AgentRuntime";
import type { HistoryAgent } from "@/types/rpc/HistoryAgent";

export const PICK_UP_ROWS = 3;

export interface PickUpRow {
    agent_id: string;
    name: string;
    state: "waiting" | "working" | "idle";
    /** Waiting: since when. Else: when it was last active. */
    at: number;
    /** Waiting: what it wants, when that says more than "waiting". */
    what?: string;
    block_id?: string;
    /** Why it can't answer now, when that is known. */
    cant?: "signed_out" | "limited";
}

function cantAnswer(row: AgentRuntime | undefined): PickUpRow["cant"] {
    if (row?.detail === "needs_login" || row?.state === "signed_out") return "signed_out";
    return row?.detail === "usage_limit" || row?.state === "limited" ? "limited" : undefined;
}

/** One entry of the attention list; those of a pane that is no agent's are left out. */
export interface Wait {
    blockId: string;
    agentId?: string;
    since: number;
    what: string;
}

const SAYS_NOTHING = new Set(["needs you", "is waiting for you", "asks you a question"]);

export function pickUp(
    waits: Wait[],
    runtime: AgentRuntime[],
    agents: AgentDefinition[],
    history: HistoryAgent[]
): { rows: PickUpRow[]; moreWaiting: number } {
    const byId = new Map(runtime.map((r) => [r.agent_id, r]));
    const waiting = new Map<string, PickUpRow>();
    for (const w of waits) {
        // A Browser wait names the Browser pane, not the agent.
        const row = w.agentId ? byId.get(w.agentId) : runtime.find((r) => r.state === "waiting_on_user" && r.waiting_in === w.blockId);
        if (!row || waiting.has(row.agent_id)) continue;
        waiting.set(row.agent_id, {
            agent_id: row.agent_id,
            name: row.name,
            state: "waiting",
            at: w.since,
            what: SAYS_NOTHING.has(w.what) ? undefined : w.what,
            block_id: row.block_id,
        });
    }

    const lastActive = new Map(history.filter((h) => !h.deleted).map((h) => [h.definition_id, h.last_active_ms]));
    const recent: PickUpRow[] = [];
    for (const a of agents) {
        const row = byId.get(a.id);
        // A spawned worker is its leader's to pick up, and a moved agent is not here.
        if (waiting.has(a.id) || a.seat?.qualifier === "spawned" || row?.handover) continue;
        const at = lastActive.get(a.id) ?? 0;
        const working = row?.state === "working";
        if (!working && !at) continue;
        const state = working ? "working" : "idle";
        recent.push({ agent_id: a.id, name: a.name, state, at, block_id: row?.block_id, cant: cantAnswer(row) });
    }
    recent.sort((a, b) => Number(b.state === "working") - Number(a.state === "working") || b.at - a.at);

    const shown = [...waiting.values()].slice(0, PICK_UP_ROWS);
    return {
        rows: [...shown, ...recent.slice(0, PICK_UP_ROWS - shown.length)],
        moreWaiting: waiting.size - shown.length,
    };
}
