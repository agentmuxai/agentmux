// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** What becomes of a message whose send to srv failed (useAgentCommands.ts): where its words go, and what the pane says. */

import { isConnectionLost } from "@/app/store/connection-lost";
import { getPaneModel, type AgentPaneModel } from "@/app/store/agent-pane-registration";
import type { PaneFailure } from "@/app/store/agent-pane-state/types";
import type { AttachmentRef } from "@/types/rpc/AttachmentRef";
import { historyAgentId } from "../agent-input-history";
import type { RefusalRows } from "../failure/refusal-rows";
import { isOpenInOtherPaneError, rememberRefusedSend } from "../failure/refused-send";
import { giveBackUnconfirmed } from "../failure/unconfirmed-send";
import { wentWithAgent } from "../returned-words";
import { keepForLeftAgent } from "../shutdown/return-unsent";
import type { LogFn } from "./useAgentControllerStatus";
import { rollbackAgentActivitySummary } from "./useAgentActivitySummary";

interface Pane {
    blockId: string;
    model: AgentPaneModel;
    block: () => { meta?: Record<string, any> } | undefined;
    log: LogFn;
}

interface Rows {
    refusalRows: RefusalRows;
    rowBeforeSend: PaneFailure | null;
}

interface FailedSend {
    message: string;
    messageId: string;
    initiatesTurn: boolean;
    attachments: AttachmentRef[] | undefined;
    system: boolean;
    /** The note of an answer or a decline: the tool use id of its question. */
    answerFor: string | undefined;
    resend: boolean;
    /** The pane's agent when it was sent. */
    sentTo: unknown;
    sentAt: number;
}

/** The send ended without srv taking the message, or without a word on it: keep it, say so, and undo the optimistic state. */
export function sendFailed(opts: Pane, s: Rows, err: any, send: FailedSend): void {
    const { message, messageId, attachments, system, answerFor, resend } = send;
    opts.log("error", err?.message ?? String(err), "error");
    // srv had it although no answer came: it is in the message box of the pane the agent went to, and only there.
    if (wentWithAgent(messageId)) return;
    const why = String(err?.message ?? err);
    // Nobody knows whether srv took it.
    const unconfirmed = isConnectionLost(err);
    const elsewhere = isOpenInOtherPaneError(why);
    const stillShown = resend && !elsewhere;
    // The pending message is taken off the conversation below, so its words are kept.
    if (opts.block()?.meta?.["agentId"] !== send.sentTo) {
        // The pane has left that agent meanwhile: the next agent's Retry would send it. It is that agent's draft then.
        if (!resend && !system) void keepForLeftAgent(opts.blockId, historyAgentId({ agentId: send.sentTo }), { text: message, attachments });
    } else if (unconfirmed && !stillShown) {
        // The pane may have been built anew since: the row goes on the one that is there.
        giveBackUnconfirmed({ blockId: opts.blockId, model: getPaneModel(opts.blockId) ?? opts.model }, { id: messageId, text: message, attachments, system, answerFor });
    } else {
        // For the failure row's Move here when the agent is open in another pane, else for the next Retry, which sends it
        // and not an older one.
        if (!stillShown) rememberRefusedSend(opts.blockId, { text: message, attachments: attachments ?? [], ...(system ? { system: true } : {}), answerFor });
        // Open in another pane has its own row (Move here).
        if (!elsewhere) s.refusalRows.refused({ text: message, attachments, why, sentAt: send.sentAt, before: s.rowBeforeSend, stillShown });
    }
    // Remove the pending entry so the user doesn't see a ghost row for a message the backend never received, or that
    // the pane can say nothing more of.
    opts.model.dispatchPane(
        unconfirmed ? { type: "PendingMessageExpired", id: messageId, connectionLost: true } : { type: "PendingMessageRejected", id: messageId },
    );
    // Undo the optimistic TurnStart if this send started the turn: a
    // synchronous failure (no controller after a backend restart, the
    // identity spawn gate, a network rejection) otherwise leaves
    // "Working…" forever, since PendingMessageRejected skips turnPhase.
    // TurnStartFailed, NOT TurnReset: TurnReset also wipes
    // sessionStats/sessionTotals/context, which a transient
    // send failure must keep (#2318).
    if (send.initiatesTurn) {
        opts.model.dispatchPane({ type: "TurnStartFailed" }, "system");
        rollbackAgentActivitySummary(opts.blockId);
    }
}
