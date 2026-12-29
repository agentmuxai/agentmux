// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** A message the pane's agent refused is not lost when the agent is taken out of the pane: it is the agent's draft. */

import { beforeEach, describe, expect, it, vi } from "vitest";

const hub = vi.hoisted(() => ({ drafts: new Map<string, string>(), meta: {} as Record<string, unknown>, down: false }));
vi.mock("@/app/store/rpc-api", () => ({
    RpcApi: {
        AgentInputDraftCommand: async (_c: unknown, d: { agent_id: string; text?: string }) => {
            if (hub.down) throw new Error("srv is away");
            if (d.text !== undefined) hub.drafts.set(d.agent_id, d.text);
            return { text: hub.drafts.get(d.agent_id) ?? "" };
        },
    },
}));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
vi.mock("@/app/store/mos", async (original) => ({
    ...(await original<typeof import("@/app/store/mos")>()),
    getMuxObjectAtom: () => () => ({ meta: hub.meta }),
}));

import { saveAgentDraft } from "./agent-input-history";
import { refusedSendOf, rememberRefusedSend } from "./failure/refused-send";
import { leavePaneAgent } from "./leave-pane-agent";
import { getComposerDraft, setComposerDraft } from "./reload-persistence";

const PANE = "leaves-refused";
const TEXT = "a long prompt typed while signed out";
/** Back to My Agents, and the end of Start a new session: srv clears the pane's agent. */
const leave = () => leavePaneAgent(PANE, { stop: async () => {}, setMeta: async () => void (hub.meta = {}) });

beforeEach(() => {
    hub.drafts.clear();
    hub.meta = { agentId: "agent-1" };
    hub.down = false;
    setComposerDraft(PANE, "");
});

describe("a refused message, when its agent is taken out of the pane", () => {
    it("goes into the agent's draft, as Shut down does, and not into the pane's box", async () => {
        rememberRefusedSend(PANE, { text: TEXT, attachments: [] });
        await leave();
        expect(hub.drafts.get("agent-1")).toBe(TEXT);
        expect(getComposerDraft(PANE) ?? "").toBe("");
        expect(refusedSendOf(PANE)).toBeUndefined();
    });

    it("goes behind what is still typed in the box, whose write was not made yet", async () => {
        saveAgentDraft("agent-1", "half a thought");
        setComposerDraft(PANE, "half a thought");
        rememberRefusedSend(PANE, { text: TEXT, attachments: [] });
        await leave();
        expect(hub.drafts.get("agent-1")).toBe(`half a thought\n\n${TEXT}`);
        // The same agent opened here again reads the pane's own draft first.
        expect(getComposerDraft(PANE)).toBe(`half a thought\n\n${TEXT}`);
    });

    it.each([
        ["srv can't take it", () => void (hub.down = true)],
        ["the pane has no agent of the person's", () => void (hub.meta = { agentId: "claude" })],
    ])("stays in the pane's box when %s", async (_why, arrange) => {
        arrange();
        rememberRefusedSend(PANE, { text: TEXT, attachments: [] });
        await leave();
        expect(hub.drafts.size).toBe(0);
        expect(getComposerDraft(PANE)).toBe(TEXT);
    });

    it("stays refused when the agent could not be taken out", async () => {
        rememberRefusedSend(PANE, { text: TEXT, attachments: [] });
        const failed = leavePaneAgent(PANE, { stop: async () => {}, setMeta: async () => Promise.reject(new Error("no answer")) });
        await expect(failed).rejects.toThrow("no answer");
        expect(refusedSendOf(PANE)?.text).toBe(TEXT);
        expect(hub.drafts.size).toBe(0);
        await leave();
    });

    it("leaves AgentMux's own document out: it is not the person's to send", async () => {
        rememberRefusedSend(PANE, { text: "# Session Context", attachments: [], system: true });
        await leave();
        expect(hub.drafts.size).toBe(0);
        expect(getComposerDraft(PANE) ?? "").toBe("");
    });
});
