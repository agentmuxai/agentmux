// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const quitAgent = vi.fn();
const pushNotification = vi.fn();
const draft = vi.fn();
vi.mock("@/app/store/rpc-api", () => ({
    RpcApi: {
        AgentQuitCommand: (_client: unknown, data: { blockid: string }) => quitAgent(data.blockid),
        AgentInputDraftCommand: (_client: unknown, d: { agent_id: string; text?: string }) => draft(d.agent_id, d.text),
    },
}));
vi.mock("@/app/store/mos", () => ({
    makeORef: (_type: string, id: string) => id,
    getMuxObjectAtom: () => () => ({ meta: { agentId: "agent-1" } }),
}));
vi.mock("@/app/store/mps", () => ({ onMuxEvent: () => () => {} }));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
vi.mock("@/app/store/flash-notifications", () => ({ pushNotification: (n: unknown) => pushNotification(n) }));
const beginShutdownLog = vi.fn();
const endShutdownLog = vi.fn();
vi.mock("@/app/view/agent/shutdown/shutdown-log", () => ({
    beginShutdownLog: (id: string) => beginShutdownLog(id),
    endShutdownLog: (id: string) => endShutdownLog(id),
}));

import { onSrvInfo } from "@/app/store/srv-info";
import { resetAgentInputHistoryForTests, saveAgentDraft } from "../../agent-input-history";
import { forgetRefusedSend, refusedSendOf, rememberRefusedSend } from "../../failure/refused-send";
import { getComposerDraft, setComposerDraft } from "../../reload-persistence";
import { registerUnsentTaker } from "../../shutdown/return-unsent";
import type { SlashCommandContext } from "../types";
import { quitCommand, quitNoticeMessage, type QuitSummary } from "./quit";

const ctx = { blockId: "block-1" } as unknown as SlashCommandContext;
const summary = (over: Partial<QuitSummary> = {}): QuitSummary => ({
    status: "quit",
    agent: "Camper",
    released_claims: 0,
    stopped_shells: 0,
    crons_targeting: [],
    ...over,
});

describe("/shutdown", () => {
    beforeEach(() => {
        quitAgent.mockReset();
        pushNotification.mockReset();
        beginShutdownLog.mockReset();
        endShutdownLog.mockReset();
    });

    it("is /shutdown with the /quit and /exit aliases, never /q, and only on a launched agent", () => {
        // The registry resolves aliases generically (registry.ts `lookup`).
        expect(quitCommand.name).toBe("shutdown");
        expect(quitCommand.aliases).toEqual(["quit", "exit"]);
        expect(quitCommand.availability).toBe("any-agent");
    });

    it("asks the server to quit this block once and shows the notice", async () => {
        quitAgent.mockResolvedValue(summary());
        expect(await quitCommand.handler(ctx, "")).toEqual({ kind: "ok" });
        expect(quitAgent).toHaveBeenCalledTimes(1);
        expect(quitAgent).toHaveBeenCalledWith("block-1");
        expect(pushNotification).toHaveBeenCalledWith(expect.objectContaining({ title: "Camper shut down", type: "info" }));
        expect(beginShutdownLog).toHaveBeenCalledWith("block-1"); // the pane shows the shutdown log (§5.5)
    });

    it("a quit already under way is fine and shows no second notice", async () => {
        quitAgent.mockResolvedValue(summary({ status: "already_quitting" }));
        expect(await quitCommand.handler(ctx, "")).toEqual({ kind: "ok", message: "already quitting" });
        expect(pushNotification).not.toHaveBeenCalled();
    });

    it("a server failure is a command error, and nothing claims the agent quit", async () => {
        quitAgent.mockRejectedValue(new Error("QuitAgent: block not found: block-1"));
        const r = await quitCommand.handler(ctx, "");
        expect(r).toEqual({ kind: "error", message: "Couldn't shut down: QuitAgent: block not found: block-1" });
        expect(endShutdownLog).toHaveBeenCalledWith("block-1"); // nothing to show: the pane stays as it was
        expect(pushNotification).not.toHaveBeenCalled();
    });
});

describe("quit notice", () => {
    it("says the conversation is kept, and only mentions what happened", () => {
        expect(quitNoticeMessage(summary())).toBe("Conversation kept — reopen the agent to resume it.");
        const m = quitNoticeMessage(summary({ released_claims: 2, stopped_shells: 1, crons_targeting: ["nightly"] }));
        expect(m).toContain("Released 2 work claims.");
        expect(m).toContain("Stopped 1 shell.");
        expect(m).toContain("1 cron job still targets it (nightly)");
    });

    it("names any process that survived the quit", () => {
        const m = quitNoticeMessage(summary({ survivors: ["node.exe (pid 4242)"] }));
        expect(m).toContain("1 process is still running (node.exe (pid 4242))");
        expect(quitNoticeMessage(summary({ survivors: [] }))).not.toContain("still running");
    });

    it("says how to end a survivor in the words of the server's system, and none before it has said", () => {
        const advice = (platform?: string) => {
            onSrvInfo({ version: "1", platform });
            return quitNoticeMessage(summary({ survivors: ["node (pid 4242)"] }));
        };
        expect(advice()).toContain("); end it yourself.");
        expect(advice("win32")).toContain("end it from Task Manager.");
        expect(advice("darwin")).toContain("end it from Activity Monitor or `kill`.");
        expect(advice("linux")).toContain("end it with `kill`.");
    });

    it("names Docker containers from the agent's folder that were left running", () => {
        const m = quitNoticeMessage(summary({ containers_left: ["web-db-1"] }));
        expect(m).toContain("1 Docker container from its folder still runs (web-db-1)");
        expect(m).toContain("`docker compose down` there");
        expect(quitNoticeMessage(summary({ containers_left: [] }))).not.toContain("Docker");
    });
});

describe("/shutdown keeps what was typed", () => {
    /** What srv keeps as the agent's draft. */
    let kept = "";
    let unregister = () => {};
    const holds = (...texts: string[]) => {
        let left = texts.map((text) => ({ text }));
        unregister = registerUnsentTaker("block-1", () => left.splice(0));
    };
    /** As the composer sends it: the command starts, then the box is emptied. */
    const send = async () => {
        const result = quitCommand.handler(ctx, "");
        saveAgentDraft("agent-1", "");
        const answer = await result;
        await vi.advanceTimersByTimeAsync(600);
        return answer;
    };
    const notice = () => pushNotification.mock.calls.at(-1)![0].message as string;

    beforeEach(() => {
        vi.useFakeTimers();
        resetAgentInputHistoryForTests();
        kept = "/shutdown";
        draft.mockReset().mockImplementation(async (_id: string, text?: string) => ({ text: (kept = text ?? kept) }));
        // srv puts what it had queued behind the draft while it shuts the agent down.
        quitAgent.mockReset().mockImplementation(async () => {
            kept = kept ? `${kept}\n\nqueued` : "queued";
            return summary({ returned_typed: 1 });
        });
        pushNotification.mockReset();
    });
    afterEach(() => {
        unregister();
        forgetRefusedSend("block-1");
        setComposerDraft("block-1", "");
        vi.useRealTimers();
    });

    it("keeps what srv put in the box when the emptied box is still waiting to be written", async () => {
        await send();
        expect(kept).toBe("queued");
    });

    it("puts what the pane holds behind it, and says so", async () => {
        holds("held one");
        await send();
        expect(kept).toBe("queued\n\nheld one");
        expect(notice()).toContain("in this agent's message box");
    });

    it("does the same for a message refused while signed out", async () => {
        rememberRefusedSend("block-1", { text: "typed signed out", attachments: [] });
        await send();
        expect(kept).toBe("queued\n\ntyped signed out");
        expect(refusedSendOf("block-1")).toBeUndefined();
    });

    it("gives it back to the pane when the quit fails", async () => {
        holds("held one");
        quitAgent.mockReset().mockRejectedValue(new Error("no"));
        expect(await send()).toMatchObject({ kind: "error" });
        expect(getComposerDraft("block-1")).toBe("held one");
    });
});
