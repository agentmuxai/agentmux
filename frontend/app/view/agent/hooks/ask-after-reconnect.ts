// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * srv says once that it queued a message, or that the agent has it, and keeps neither event. One published while the
 * connection was down never reaches the pane, whose row would then promise a delivery for good. So after each reconnect
 * the pane asks srv where the messages are that it lists as srv's (`agentmessagestates`).
 */

import { onCleanup } from "solid-js";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import { addWSReconnectHandler } from "@/app/store/ws";
import type { MessageState } from "@/types/rpc/MessageState";
import type { PendingMessage } from "../../../agent-model/state";

/** The window subscribes to srv's events again first: what happens after the answer must reach it. */
const ASK_AFTER_MS = 1_000;
/** Between two questions, while a message is on its way to the agent (its CLI can take minutes to start) or srv gave no
 *  answer. */
const ASK_AGAIN_MS = 15_000;
const MAX_ASKS = 20;

interface Pane {
    blockId: string;
    pending: () => PendingMessage[];
    /** The agent has it. */
    accepted: (id: string) => void;
    waiting: (id: string, ahead: number) => void;
    /** srv took it from its queue and put it back in a message box itself. */
    returned: (message: PendingMessage) => void;
    /** It went after the agent to another pane: this one has nothing to take back. */
    moved: (id: string) => void;
    /** srv knows nothing of it: it may have reached the agent before srv restarted, or not. */
    unconfirmed: (message: PendingMessage) => void;
}

// `addWSReconnectHandler` has no way to take a handler off again, so one serves every pane.
const panes = new Set<() => void>();
addWSReconnectHandler(() => panes.forEach((reconnected) => reconnected()));

export function askSrvAfterReconnect(pane: Pane): void {
    let timer: ReturnType<typeof setTimeout> | undefined;
    let asks = 0;
    /** The latest reconnect: an answer to a question from before it says nothing any more. */
    let round = 0;

    const later = (ms: number) => {
        clearTimeout(timer);
        timer = setTimeout(() => void ask(), ms);
    };
    const ask = async () => {
        const asked = pane.pending().filter((m) => m.waiting || m.delivered !== undefined);
        if (asked.length === 0) return;
        const mine = round;
        const last = ++asks >= MAX_ASKS;
        let states: MessageState[] | undefined;
        try {
            const request = { blockid: pane.blockId, message_ids: asked.map((m) => m.id) };
            states = (await RpcApi.AgentMessageStatesCommand(TabRpcClient, request, { timeout: 10_000 })).states;
        } catch (e) {
            console.warn(`[pending] pane=${pane.blockId.slice(0, 7)} could not ask srv for its waiting messages`, e);
        }
        if (mine !== round) return;
        if ((!states || settle(pane, asked, states, last)) && !last) later(ASK_AGAIN_MS);
    };
    const reconnected = () => {
        round++;
        asks = 0;
        later(ASK_AFTER_MS);
    };
    panes.add(reconnected);
    onCleanup(() => {
        panes.delete(reconnected);
        round++;
        clearTimeout(timer);
    });
}

/** Whether one of them is still on its way. `last`: nobody asks again, so such a one is not confirmed either. */
function settle(pane: Pane, asked: PendingMessage[], states: MessageState[], last: boolean): boolean {
    let onItsWay = false;
    for (const [at, { id }] of asked.entries()) {
        // Its event may have come before the answer.
        const message = pane.pending().find((m) => m.id === id);
        if (!message) continue;
        const state = states[at];
        if (state?.kind === "accepted") pane.accepted(id);
        else if (state?.kind === "waiting") pane.waiting(id, state.ahead);
        else if (state?.kind === "returned") pane.returned(message);
        else if (state?.kind === "moved") pane.moved(id);
        // One that does not wait in a queue is settled by its own timer (`settleDeliveredWithoutEvent`).
        else if (!message.waiting) continue;
        else if (state?.kind === "starting" && !last) onItsWay = true;
        else pane.unconfirmed(message);
    }
    return onItsWay;
}
