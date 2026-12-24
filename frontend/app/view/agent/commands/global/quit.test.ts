// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { beforeEach, describe, expect, it, vi } from "vitest";

const quitAgent = vi.fn();
const pushNotification = vi.fn();
vi.mock("@/app/store/rpc-api", () => ({ RpcApi: { AgentQuitCommand: (_client: unknown, data: { blockid: string }) => quitAgent(data.blockid) } }));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
vi.mock("@/app/store/flash-notifications", () => ({ pushNotification: (n: unknown) => pushNotification(n) }));
const beginShutdownLog = vi.fn();
const endShutdownLog = vi.fn();
vi.mock("@/app/view/agent/shutdown/shutdown-log", () => ({
    beginShutdownLog: (id: string) => beginShutdownLog(id),
    endShutdownLog: (id: string) => endShutdownLog(id),
}));

import { onSrvInfo } from "@/app/store/srv-info";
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
