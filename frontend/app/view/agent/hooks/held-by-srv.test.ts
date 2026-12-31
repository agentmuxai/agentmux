// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * A message srv accepted and then held, because its turn could not start, runs by itself once the agent restarted by
 * the pane's sign-in takes srv's queue. The pane's retry must not send it a second time, and must send it when srv
 * may no longer have it.
 */

import { createRoot } from "solid-js";
import { beforeEach, describe, expect, it, vi } from "vitest";

const hub = vi.hoisted(() => ({
    handlers: new Map<string, (data: unknown) => void>(),
    reconnect: [] as (() => void)[],
    status: undefined as any,
}));

vi.mock("@/app/store/mps", () => ({
    onMuxEvent: (eventType: string, handler: (data: unknown) => void) => {
        hub.handlers.set(eventType, handler);
        return () => hub.handlers.delete(eventType);
    },
}));
vi.mock("@/app/store/ws", () => ({ addWSReconnectHandler: (h: () => void) => void hub.reconnect.push(h) }));
vi.mock("@/app/store/rpc-api", () => ({ RpcApi: {} }));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
vi.mock("@/app/store/mos", () => ({ makeORef: (a: string, b: string) => `${a}:${b}` }));
vi.mock("@/app/store/agent-pane-state-store", () => ({ snapshot: () => ({ turnPhase: { kind: "Submitting" } }) }));
vi.mock("@/log/render-trail", () => ({ trail: vi.fn() }));
vi.mock("./useAgentControllerStatus", () => ({
    useAgentControllerStatus: (opts: unknown) => {
        hub.status = opts;
        return { loginWaiting: () => false };
    },
}));
vi.mock("../startup/startupOnReady", () => ({ startupOnReady: () => async () => {} }));
vi.mock("../sign-in-notice", () => ({ createSignInNotice: () => ({}), loggedInLine: () => "" }));
vi.mock("../system-notification", () => ({ createSystemNotifier: () => () => {} }));
vi.mock("./usePtyWidth", () => ({ computeTermSizeFromEl: () => undefined }));
vi.mock("../failure/failure-writer", () => ({ clearFailure: vi.fn() }));

import { srvHoldBeforeRestart } from "../offline/own-send";

import { useAgentLaunchStatus } from "./useAgentLaunchStatus";
import { usePendingMessageAcceptance } from "./usePendingMessageAcceptance";

/** A pane whose message `id` srv accepted and then held, and what its retry does after its own sign-in. */
function paneWithHeldMessage(id: string) {
    const retryLastTurn = vi.fn();
    let pending = [{ id, text: "deploy X" }] as any[];
    const dispose = createRoot((d) => {
        usePendingMessageAcceptance({
            blockId: "b",
            model: { dispatchPane: () => {} } as any,
            pendingMessages: () => pending,
            queue: { pushNewNode: vi.fn(), scheduleFlush: vi.fn() } as any,
            hasNodeId: () => false,
            addNodeId: () => {},
        });
        useAgentLaunchStatus({ blockId: "b", paneModel: { document: {}, dispatchDoc: () => {} } as any, retryLastTurn } as any);
        return d;
    });
    const event = (name: string, data: object) => hub.handlers.get(name)!(data);
    event("agent-message-accepted", { message_id: id });
    pending = [];
    return {
        held: () => event("agent-message-queued", { message_id: id, ahead: 0 }),
        ran: () => event("agent-message-accepted", { message_id: id }),
        /** The pane's sign-in, in its order: ask, restart the agent (`during` it), then recover. */
        signedIn: (during?: () => void) => {
            const srvRunsIt = srvHoldBeforeRestart("b");
            during?.();
            hub.status.onRecovered(srvRunsIt());
        },
        retryLastTurn,
        dispose,
    };
}

beforeEach(() => hub.handlers.clear());

describe("a message srv holds, after the pane's own sign-in", () => {
    it("is not sent again", () => {
        const pane = paneWithHeldMessage("m1");
        pane.held();
        pane.signedIn(pane.ran); // The restarted agent says it accepted it before the restart is answered.
        expect(pane.retryLastTurn).not.toHaveBeenCalled();
        pane.dispose();
    });

    it("is sent when srv may no longer have it, or was never said to hold it", () => {
        const restarted = paneWithHeldMessage("m2");
        restarted.held();
        hub.reconnect.forEach((h) => h()); // The connection came back: srv may have restarted and lost its queue.
        restarted.signedIn();
        expect(restarted.retryLastTurn).toHaveBeenCalledOnce();
        restarted.dispose();

        const unheard = paneWithHeldMessage("m3");
        unheard.signedIn(); // The "held" event never arrived.
        expect(unheard.retryLastTurn).toHaveBeenCalledOnce();
        unheard.dispose();

        const already = paneWithHeldMessage("m4");
        already.held();
        already.ran();
        already.signedIn();
        expect(already.retryLastTurn).toHaveBeenCalledOnce();
        already.dispose();

        const during = paneWithHeldMessage("m5");
        during.held();
        during.signedIn(() => hub.reconnect.forEach((h) => h())); // srv restarted under the agent's restart.
        expect(during.retryLastTurn).toHaveBeenCalledOnce();
        during.dispose();
    });
});
