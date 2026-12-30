// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import type { AgentPaneModel } from "@/app/store/agent-pane-registration";
import { workingFromPhase } from "@/app/store/agent-pane-state/types";
import { createEffect, createMemo, on } from "solid-js";

/**
 * Tells the document which turn srv says is running, so a call that still runs is not shown as stopped after the window
 * reloads (`TurnReported`). It takes both of srv's reports: the ledger, which says when the turn began, and the pane's
 * phase, which follows srv's status; a ledger kept from before the pane was closed can say a turn runs that has ended.
 * A turn can take several passes of the CLI, and a call of an ended pass runs no more, so it counts from the last end.
 */
export function useRunningTurnReport(paneModel: Pick<AgentPaneModel, "state" | "dispatchDoc">): void {
    const since = createMemo(() => {
        const { turnLedger, turnPhase } = paneModel.state;
        return turnLedger?.active && workingFromPhase(turnPhase) ? (turnLedger.lastPassEndedAtMs ?? turnLedger.startedAtMs) : null;
    });
    createEffect(on(since, (since) => paneModel.dispatchDoc({ type: "TurnReported", since })));
}
