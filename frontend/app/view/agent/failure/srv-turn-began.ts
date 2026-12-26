// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * A turn began and the pane's failure row is still up. The pane's own send takes the row down before srv reports the
 * turn, so srv started this one (a new agent's first turn, another agent's message): the failure is over.
 *
 * A message the row was holding, refused and so never in the conversation, can be reached only through the row. It goes
 * back to the composer before the row does.
 *
 * The row of a message that was not sent stays: another's turn does not send it, so the next send or Dismiss ends it.
 */

import type { AgentPaneModel } from "@/app/store/agent-pane-registration";
import { clearFailure } from "./failure-writer";
import { isRefusedMessage } from "./refused-message";
import { refusedSendOf } from "./refused-send";
import { restoreRefusedSend } from "./refused-send-restore";

export function takeDownForSrvTurn(blockId: string, paneModel: Pick<AgentPaneModel, "state" | "dispatchPane">): void {
    const up = paneModel.state.failure;
    if (!up || isRefusedMessage(up.data)) return;
    // A send of the pane's own still on its way (one made before its stream was live takes no row down): what is kept
    // may be that very message. Its answer forgets it or raises a new row.
    if (refusedSendOf(blockId) && paneModel.state.pending.length > 0) return;
    void restoreRefusedSend(blockId);
    clearFailure(paneModel, { reason: "recovered", system: true });
}
