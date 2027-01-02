// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The recovery actions for `open_in_other_pane` (this agent runs in another pane of this AgentMux):
 * Go there focuses the pane that holds it, across windows and tabs; Move here asks srv to stop the
 * agent there (`agent.move-here`) and then sends the message this pane refused.
 *
 * Spec: docs/specs/SPEC_AGENT_SAME_PROCESS_DUPLICATE_PANE_RECOVERY_2026_10_01.md §4.3, §4.5.
 */

import type { AgentPaneModel } from "@/app/store/agent-pane-registration";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import { revealBlock } from "@/app/util/reveal-block";
import type { AttachmentRef } from "@/types/rpc/AttachmentRef";
import { readTranscriptToEnd } from "../stream-side-channels";
import { closeHolderAfterMove, closeHolderPane } from "./open-here";
import { refusedSendOf, sendRefused } from "./refused-send";

/** srv waits up to 25 s for the other pane's agent to let go. */
const MOVE_HERE_TIMEOUT_MS = 60_000;

/**
 * The agent has left the other pane, and its turn there is over. This pane follows the agent's conversation, so it shows that
 * turn as running, and a turn that was cut off writes no end there: a message sent from here would wait for it. A turn of this
 * pane's own, which srv's ledger for it says, goes on.
 */
function otherPanesTurnIsOver(model: Pick<AgentPaneModel, "state" | "dispatchPane">): void {
    if (!model.state.turnLedger?.active) model.dispatchPane({ type: "ReconcileTurnActive", at: Date.now(), active: false }, "system");
}

export function openInOtherPaneActions(opts: {
    blockId: string;
    model: Pick<AgentPaneModel, "state" | "dispatchPane">;
    log: (tag: string, message: string) => void;
    send: (message: string, attachments?: AttachmentRef[], system?: boolean, resend?: boolean, answerFor?: string) => Promise<void>;
}) {
    return {
        onGoThere: (holderBlockId: string) => {
            opts.log("agent", `Go there — focusing the pane that runs this agent (${holderBlockId})`);
            void revealBlock(holderBlockId, { source: "agent-duplicate" });
        },
        onMoveHere: async () => {
            opts.log("agent", "Move here — asking the other pane to let this agent go");
            const r = await RpcApi.AgentMoveHereCommand(TabRpcClient, { block_id: opts.blockId }, { timeout: MOVE_HERE_TIMEOUT_MS });
            opts.log("agent", r.from_block ? `Move here — released by ${r.from_block}` : "Move here — nobody else was running it");
            // The end of the turn there, read after the message is sent, would end this pane's own turn.
            if (r.from_block) await readTranscriptToEnd(opts.blockId);
            otherPanesTurnIsOver(opts.model);
            // Opened here from the picker: the pane that held the agent is not wanted any more.
            if (closeHolderAfterMove(opts.blockId) && r.from_block) {
                void closeHolderPane(r.from_block).then((closed) => {
                    opts.log("agent", closed ? `Open here — closed ${r.from_block}` : `Open here — ${r.from_block} is in another window and stays open`);
                });
            }
            // A resend that fails is kept again, in the row, so Move here can be tried again.
            const sent = sendRefused(opts.blockId, opts.send);
            if (!sent) return;
            await sent;
            // `send` resolves even when the pane refused the resend: the message is still kept then,
            // and the row stays with the reason instead of reading as moved.
            if (refusedSendOf(opts.blockId)) throw new Error("the message was not sent; try Move here again");
        },
    };
}
