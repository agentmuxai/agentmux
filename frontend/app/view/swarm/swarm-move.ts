// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// What "Move N agents to…" of the Swarm works from (docs/specs/SPEC_MOVE_AN_AGENT_TO_ANOTHER_COMPUTER_2026_11_24.md §6, "one agent or
// several"): which of the selected agents can be moved, and the one-after-another run. Pure, so the panel only draws it.

import { t } from "@/app/i18n/i18n";
import type { FleetTargetInfo } from "./swarm-fleet-targets";

/** One selected agent that can be moved: the id `agent.move-to-computer` is asked for, and the name the person reads. */
export interface MoveTarget {
    key: string;
    agentId: string;
    name: string;
}

/** A selected agent that is left out, and why, in words. */
export interface MoveSkip {
    name: string;
    why: string;
}

/** The selected agents split into those that can be moved from here and those that cannot. An agent on another computer or
 *  channel is not this computer's to send; a pane that carries no agent id is not an agent of this AgentMux. */
export function moveTargets(
    keys: readonly string[],
    known: ReadonlyMap<string, FleetTargetInfo>,
    agentIdOf: (key: string) => string | null
): { targets: MoveTarget[]; skipped: MoveSkip[] } {
    const targets: MoveTarget[] = [];
    const skipped: MoveSkip[] = [];
    const seen = new Set<string>();
    for (const key of keys) {
        const info = known.get(key);
        const name = info?.name ?? key;
        if (!info || info.remote) {
            skipped.push({ name, why: t("swarm.move.skipRemote") });
            continue;
        }
        const agentId = agentIdOf(key);
        if (!agentId) {
            skipped.push({ name, why: t("swarm.move.skipNoAgent") });
            continue;
        }
        // Two panes of one agent are one agent: it moves once.
        if (seen.has(agentId)) continue;
        seen.add(agentId);
        targets.push({ key, agentId, name });
    }
    return { targets, skipped };
}

/** Where one agent of a run stands. */
export type MoveState = "waiting" | "asking" | "moved" | "failed" | "not-started";

export interface MoveProgress {
    target: MoveTarget;
    state: MoveState;
    /** What the move said (where it is now), or why it failed. */
    line: string;
}

export const waitingRows = (targets: readonly MoveTarget[]): MoveProgress[] =>
    targets.map((target) => ({ target, state: "waiting" as const, line: "" }));

const errorText = (e: unknown): string => (e instanceof Error ? e.message : String(e));

/** Moves the agents one after another, each its own ask and its own result. A move that fails stops the rest, and says which were
 *  not started, so the person can ask again for those. `report` is told after every change of one row. */
export async function runMoves(
    targets: readonly MoveTarget[],
    move: (target: MoveTarget) => Promise<string>,
    report: (rows: MoveProgress[]) => void
): Promise<MoveProgress[]> {
    const rows = waitingRows(targets);
    const set = (i: number, state: MoveState, line = "") => {
        rows[i] = { ...rows[i], state, line };
        report([...rows]);
    };
    for (let i = 0; i < rows.length; i++) {
        set(i, "asking");
        try {
            set(i, "moved", await move(rows[i].target));
        } catch (e) {
            set(i, "failed", errorText(e));
            for (let j = i + 1; j < rows.length; j++) set(j, "not-started", t("swarm.move.notStarted"));
            break;
        }
    }
    return rows;
}
