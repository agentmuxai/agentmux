// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// The Swarm's move run, kept apart from the toolbar that starts it: the toolbar is there only while something is selected, so a run
// that lived in it would lose its progress and results when the person clears the selection while it goes on. One run at a time
// (docs/specs/SPEC_MOVE_AN_AGENT_TO_ANOTHER_COMPUTER_2026_11_24.md §6: one transfer at a time per destination); its rows stay until the
// person closes them. The calls are the window's own (`agent.move-to-computer`).

import { createSignal } from "solid-js";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import { MOVE_TIMEOUT_MS, movedLine, type ComputerChoice } from "@/app/view/agent/components/my-agents-move";
import { watchMove } from "@/app/view/agent/components/my-agents-move-watch";
import { runMoves, waitingRows, type MoveProgress, type MoveTarget } from "./swarm-move";

/** The run in view: where the agents go, where each stands, and whether a move is still out. */
interface MoveRun {
    computer: string;
    rows: MoveProgress[];
    busy: boolean;
    /** Where the move that is out stands. */
    stands: string;
}

const [run, setRun] = createSignal<MoveRun | null>(null);

export const moveRun = run;

/** Asks for each agent in turn; the person at `to` is asked for every one. Does nothing while a run is out. */
export async function startMoveRun(targets: readonly MoveTarget[], to: ComputerChoice): Promise<void> {
    if (run()?.busy || targets.length === 0) return;
    setRun({ computer: to.label, rows: waitingRows(targets), busy: true, stands: "" });
    const move = async (target: MoveTarget): Promise<string> => {
        const unwatch = watchMove(target.agentId, target.name, to.label, (stands) => setRun((r) => (r ? { ...r, stands } : r)));
        const r = await RpcApi.AgentMoveToComputerCommand(TabRpcClient, { agent: target.agentId, host: to.host }, { timeout: MOVE_TIMEOUT_MS }).finally(unwatch);
        return movedLine(r.answer, to.label);
    };
    try {
        await runMoves(targets, move, (rows) => setRun((r) => (r ? { ...r, rows } : r)));
    } finally {
        setRun((r) => (r ? { ...r, busy: false } : r));
    }
}

/** Closes the rows of a finished run; a run still going stays. */
export function dismissMoveRun(): void {
    if (!run()?.busy) setRun(null);
}
