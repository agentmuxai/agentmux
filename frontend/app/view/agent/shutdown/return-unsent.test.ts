// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const hub = vi.hoisted(() => ({
    draft: vi.fn(),
    meta: {} as Record<string, unknown>,
}));

vi.mock("@/app/store/rpc-api", () => ({
    RpcApi: { AgentInputDraftCommand: (_client: unknown, d: { agent_id: string; text?: string }) => hub.draft(d.agent_id, d.text) },
}));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
vi.mock("@/app/store/mos", () => ({
    makeORef: (_type: string, id: string) => id,
    getMuxObjectAtom: () => () => ({ meta: hub.meta }),
}));
vi.mock("@/app/store/mps", () => ({ onMuxEvent: () => () => {} }));

import { forgetRefusedSend, refusedSendOf, rememberRefusedSend } from "../failure/refused-send";
import { registerUnsentTaker, returnUnsentBeforeShutdown } from "./return-unsent";

const BLOCK = "block-shutdown";

describe("returnUnsentBeforeShutdown", () => {
    let unregister = () => {};
    beforeEach(() => {
        hub.meta = { agentId: "agent-1" };
        // srv answers a read with what it keeps, and keeps what it is given.
        let kept = "half typed";
        hub.draft.mockReset().mockImplementation(async (_id: string, text?: string) => ({ text: (kept = text ?? kept) }));
    });
    afterEach(() => {
        unregister();
        forgetRefusedSend(BLOCK);
    });

    it("puts what the pane holds and what was refused into the agent's message box, after what it has", async () => {
        rememberRefusedSend(BLOCK, { text: "typed signed out", attachments: [] });
        unregister = registerUnsentTaker(BLOCK, () => ["held one", "held two"]);

        expect(await returnUnsentBeforeShutdown(BLOCK)).toBe(3);

        expect(hub.draft).toHaveBeenLastCalledWith("agent-1", "half typed\n\ntyped signed out\n\nheld one\n\nheld two");
        expect(refusedSendOf(BLOCK)).toBeUndefined();
    });

    it("writes nothing when the pane holds nothing, and never AgentMux's own document", async () => {
        rememberRefusedSend(BLOCK, { text: "start-up document", attachments: [], system: true });
        expect(await returnUnsentBeforeShutdown(BLOCK)).toBe(0);
        expect(hub.draft).not.toHaveBeenCalled();
    });

    it("keeps the messages, and lets the shutdown fail, when the box cannot be written", async () => {
        hub.draft.mockReset().mockRejectedValue(new Error("srv is gone"));
        unregister = registerUnsentTaker(BLOCK, () => ["held one"]);
        const { getComposerDraft } = await import("../reload-persistence");

        await expect(returnUnsentBeforeShutdown(BLOCK)).rejects.toThrow("srv is gone");

        expect(getComposerDraft(BLOCK)).toBe("held one");
    });
});
