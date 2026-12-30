// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { onCleanup, onMount } from "solid-js";
import type { AgentPaneModel } from "@/app/store/agent-pane-registration";
import { costRise, isNewerLedger, parseTurnLedger, type TurnLedger } from "@/app/store/agent-pane-state/turn-ledger";
import * as MOS from "@/app/store/mos";
import { onMuxEvent } from "@/app/store/mps";
import { WpsEvent } from "@/app/store/mps-events";
import { recordTurn } from "@/app/store/token-usage";

/**
 * The latest ledger seen per block, outliving the pane. A remount on the same
 * connection gets no replay of the persisted event (the broker replays once
 * per route), while the pane's own state slot starts empty again, so without
 * this the clock and counter would restart on every tab switch (#4492). One
 * small object per block ever opened this session.
 */
const latestLedger = new Map<string, TurnLedger>();

/** The latest ledger seen for `blockId` this session (tests). */
export function cachedTurnLedger(blockId: string): TurnLedger | undefined {
    return latestLedger.get(blockId);
}

/** The status bar's breakdown gets the cost from here too: a pass's own stats carry none for Claude. */
function recordSpend(blockId: string, costUsd: number): void {
    if (costUsd <= 0) return;
    const meta = MOS.getObjectValue<Block>(MOS.makeORef("block", blockId))?.meta;
    const agentName = meta?.agentName ?? blockId.slice(0, 7);
    recordTurn(meta?.agentProvider ?? "claude", null, { blockId, agentName, costUsd, numTurns: 0 });
}

/**
 * Feed srv's turn ledger (`agentturn`) into the pane reducer as `TurnObserved`
 * (the cached one at once on mount, then every change).
 * docs/specs/SPEC_AGENT_TURN_MODEL_AND_LIVE_STATUS_2026_10_08.md §4.4.
 */
export function useTurnLedger(blockId: string, paneModel: Pick<AgentPaneModel, "dispatchPane">): void {
    onMount(() => {
        const cached = latestLedger.get(blockId);
        if (cached) paneModel.dispatchPane({ type: "TurnObserved", ledger: cached }, "system");
        const unsub = onMuxEvent(WpsEvent.AgentTurn, (data) => {
                const ledger = parseTurnLedger(data);
                if (!ledger) return;
                const previous = latestLedger.get(blockId);
                if (isNewerLedger(ledger, previous)) {
                    latestLedger.set(blockId, ledger);
                    recordSpend(blockId, costRise(previous, ledger));
                }
                paneModel.dispatchPane({ type: "TurnObserved", ledger }, "system");
            }, MOS.makeORef("block", blockId));
        onCleanup(() => unsub?.());
    });
}
