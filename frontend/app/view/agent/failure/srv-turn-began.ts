// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * A turn began and the pane's failure row is still up. The pane's own send takes the row down before srv reports the
 * turn, so srv started this one (a new agent's first turn, another agent's message): the failure is over.
 *
 * A message the row was holding, refused and so never in the conversation, can be reached only through the row. It goes
 * back to the composer before the row does.
 */

import type { AgentPaneModel } from "@/app/store/agent-pane-registration";
import { clearFailure } from "./failure-writer";
import { refusedSendOf } from "./refused-send";
import { restoreRefusedSend } from "./refused-send-restore";

export function takeDownForSrvTurn(blockId: string, paneModel: Pick<AgentPaneModel, "state" | "dispatchPane">): void {
    if (!paneModel.state.failure) return;
    // A send of the pane's own still on its way (one made before its stream was live takes no row down): what is kept
    // may be that very message. Its answer forgets it or raises a new row.
    if (refusedSendOf(blockId) && paneModel.state.pending.length > 0) return;
    void restoreRefusedSend(blockId);
    clearFailure(paneModel, { reason: "recovered", system: true });
}
