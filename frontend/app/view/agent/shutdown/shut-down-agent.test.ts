// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { beforeEach, describe, expect, it, vi } from "vitest";

const shutdownAgent = vi.hoisted(() => vi.fn());
const shutdownPreview = vi.hoisted(() => vi.fn());
const openPaneModal = vi.hoisted(() => vi.fn());
const pushNotification = vi.hoisted(() => vi.fn());
const beginShutdownLog = vi.hoisted(() => vi.fn());
const endShutdownLog = vi.hoisted(() => vi.fn());
const draftWrite = vi.hoisted(() => vi.fn(async (_id: string, text?: string) => ({ text })));
const pane = vi.hoisted(() => ({
    // A pane that holds nothing, unless a test says otherwise.
    take: vi.fn(() => ({ agentId: null, messages: [] })),
    save: vi.fn(async () => ({ returned_typed: 0, unsaved_typed: 0, returned_files: false })),
    putBack: vi.fn(),
}));

vi.mock("@/app/store/rpc-api", () => ({
    RpcApi: {
        AgentShutdownCommand: (_client: unknown, d: { blockid: string; stop_background: boolean }) => shutdownAgent(d.blockid, d.stop_background),
        AgentShutdownPreviewCommand: (_client: unknown, d: { blockid: string }) => shutdownPreview(d.blockid),
        AgentInputDraftCommand: (_client: unknown, d: { agent_id: string; text?: string }) => draftWrite(d.agent_id, d.text),
    },
}));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
vi.mock("@/app/store/pane-requests", () => ({ openPaneModal }));
vi.mock("@/app/store/mps", () => ({ onMuxEvent: () => () => {} }));
vi.mock("@/app/store/flash-notifications", () => ({ pushNotification }));
vi.mock("./shutdown-log", () => ({ beginShutdownLog, endShutdownLog }));
vi.mock("./shutdown-confirm", () => ({ ShutdownConfirm: () => null }));
vi.mock("./return-unsent", () => ({ takeUnsentForShutdown: pane.take, saveUnsent: pane.save, putBackUnsent: pane.putBack }));

import { saveAgentDraft } from "../agent-input-history";
import { needsConfirm, requestShutdown, shutdownConfirmText, type ShutdownPreview } from "./shut-down-agent";

const idle: ShutdownPreview = { working: false, claims: 0, crons_targeting: [] };
const summary = (over = {}) => ({
    status: "quit",
    agent: "Korp",
    released_claims: 0,
    stopped_shells: 0,
    crons_targeting: [],
    ...over,
});

describe("needsConfirm", () => {
    it("is false for an idle agent with nothing claimed and no cron", () => {
        expect(needsConfirm(idle)).toBe(false);
    });

    it("is true mid-turn, with a claim, or with a cron targeting the agent", () => {
        expect(needsConfirm({ ...idle, working: true })).toBe(true);
        expect(needsConfirm({ ...idle, claims: 1 })).toBe(true);
        expect(needsConfirm({ ...idle, crons_targeting: ["nightly"] })).toBe(true);
    });
});

describe("shutdownConfirmText", () => {
    it("names what ends, and says the conversation is kept", () => {
        const t = shutdownConfirmText("Korp", { working: true, claims: 2, crons_targeting: ["nightly"] });
        expect(t.title).toBe("Shut down Korp?");
        expect(t.description).toContain("middle of a turn");
        expect(t.description).toContain("2 work items it has claimed go back to the pool");
        expect(t.description).toContain("1 cron job targets it (nightly); it is kept");
        expect(t.description).toContain("The conversation is kept.");
    });
});

describe("requestShutdown", () => {
    beforeEach(() => {
        for (const m of [shutdownAgent, shutdownPreview, openPaneModal, pushNotification, beginShutdownLog, endShutdownLog]) m.mockReset();
    });

    it("shuts an idle agent down on the spot, with its background tasks kept, and says so", async () => {
        shutdownPreview.mockResolvedValue(idle);
        shutdownAgent.mockResolvedValue(summary());
        await requestShutdown("blk-1", "Korp");
        expect(openPaneModal).not.toHaveBeenCalled();
        expect(shutdownAgent).toHaveBeenCalledWith("blk-1", false);
        expect(beginShutdownLog).toHaveBeenCalledWith("blk-1");
        expect(pushNotification).toHaveBeenCalledWith(expect.objectContaining({ title: "Korp shut down", type: "info" }));
    });

    it("asks first when the agent is mid-turn, and shuts down only on confirm, with the box's answer", async () => {
        shutdownPreview.mockResolvedValue({ ...idle, working: true });
        await requestShutdown("blk-1", "Korp");
        expect(shutdownAgent).not.toHaveBeenCalled();
        expect(openPaneModal).toHaveBeenCalledTimes(1);
        // In the agent's own pane, and nothing waits on it.
        expect(openPaneModal.mock.calls[0][0]).toBe("blk-1");
        expect(openPaneModal.mock.calls[0][3]).toEqual({ source: "shutdown", waits: false, operatorOnly: false });
        const props = openPaneModal.mock.calls[0][2];
        expect(props.title).toBe("Shut down Korp?");
        shutdownAgent.mockResolvedValue(summary());
        props.onConfirm(true);
        await vi.waitFor(() => expect(shutdownAgent).toHaveBeenCalledWith("blk-1", true));
    });

    it("asks in the pane the person acted in when that is not the agent's own (My agents)", async () => {
        shutdownPreview.mockResolvedValue({ ...idle, working: true });
        await requestShutdown("agent-blk", "Korp", "picker-blk");
        expect(openPaneModal.mock.calls[0][0]).toBe("picker-blk");
        shutdownAgent.mockResolvedValue(summary());
        openPaneModal.mock.calls[0][2].onConfirm(false);
        await vi.waitFor(() => expect(shutdownAgent).toHaveBeenCalledWith("agent-blk", false));
    });

    it("asks when it cannot tell what would end", async () => {
        shutdownPreview.mockRejectedValue(new Error("down"));
        await requestShutdown("blk-1", "Korp");
        expect(openPaneModal).toHaveBeenCalledTimes(1);
        expect(shutdownAgent).not.toHaveBeenCalled();
    });

    it("reports a failure and clears the shutdown log", async () => {
        shutdownPreview.mockResolvedValue(idle);
        shutdownAgent.mockRejectedValue(new Error("QuitAgent: block not found: blk-1"));
        await requestShutdown("blk-1", "Korp");
        expect(endShutdownLog).toHaveBeenCalledWith("blk-1");
        expect(pushNotification).toHaveBeenCalledWith(
            expect.objectContaining({ title: "Couldn't shut down Korp", type: "error" })
        );
    });

    it("shows no second notice for a shutdown already under way", async () => {
        shutdownPreview.mockResolvedValue(idle);
        shutdownAgent.mockResolvedValue(summary({ status: "already_quitting" }));
        await requestShutdown("blk-1", "Korp");
        expect(pushNotification).not.toHaveBeenCalled();
    });
});

describe("what was typed and not sent", () => {
    const none = { returned_typed: 0, unsaved_typed: 0, returned_files: false };
    const unsent = { agentId: "agent-1", messages: [{ text: "held" }] };
    beforeEach(() => {
        shutdownAgent.mockReset().mockResolvedValue(summary());
        shutdownPreview.mockReset().mockResolvedValue(idle);
        pushNotification.mockReset();
        pane.take.mockReset().mockReturnValue(unsent);
        pane.save.mockReset().mockResolvedValue(none);
        pane.putBack.mockReset();
    });
    const notice = () => pushNotification.mock.calls.at(-1)![0].message as string;

    it("is taken before srv shuts the agent down and saved after, so srv's older messages come first", async () => {
        await requestShutdown("block-1", "Korp");
        expect(pane.take.mock.invocationCallOrder[0]).toBeLessThan(shutdownAgent.mock.invocationCallOrder[0]);
        expect(shutdownAgent.mock.invocationCallOrder[0]).toBeLessThan(pane.save.mock.invocationCallOrder[0]);
        expect(pane.save).toHaveBeenCalledWith(unsent);
    });

    it("is named in the notice whether the pane or srv had it, and not when there was none", async () => {
        pane.save.mockResolvedValue({ ...none, returned_typed: 2 });
        await requestShutdown("block-1", "Korp");
        expect(notice()).toContain("in this agent's message box");

        pane.save.mockResolvedValue(none);
        shutdownAgent.mockResolvedValue(summary({ returned_typed: 1 }));
        await requestShutdown("block-1", "Korp");
        expect(notice()).toContain("in this agent's message box");

        shutdownAgent.mockResolvedValue(summary());
        await requestShutdown("block-1", "Korp");
        expect(notice()).not.toContain("message box");
        expect(notice()).not.toContain("attach");
    });

    it("says when something could not be saved, and when files have to be attached again", async () => {
        shutdownAgent.mockResolvedValue(summary({ unsaved_typed: 1 }));
        await requestShutdown("block-1", "Korp");
        expect(notice()).toContain("couldn't be saved");

        shutdownAgent.mockResolvedValue(summary({ returned_typed: 1, returned_files: true }));
        await requestShutdown("block-1", "Korp");
        expect(notice()).toContain("attach them again");

        shutdownAgent.mockResolvedValue(summary());
        pane.save.mockResolvedValue({ returned_typed: 1, unsaved_typed: 1, returned_files: true });
        await requestShutdown("block-1", "Korp");
        expect(notice()).toContain("couldn't be saved");
        expect(notice()).toContain("attach them again");
    });

    it("writes a draft still waiting before srv shuts the agent down, so it can't replace what srv adds", async () => {
        draftWrite.mockClear();
        saveAgentDraft("agent-1", "");
        await requestShutdown("block-1", "Korp");
        expect(draftWrite).toHaveBeenCalledWith("agent-1", "");
        expect(draftWrite.mock.invocationCallOrder[0]).toBeLessThan(shutdownAgent.mock.invocationCallOrder[0]);
    });

    it("goes back to the pane when the shutdown fails", async () => {
        shutdownAgent.mockRejectedValue(new Error("no"));
        await requestShutdown("block-1", "Korp");
        expect(pane.putBack).toHaveBeenCalledWith("block-1", unsent);
        expect(pane.save).not.toHaveBeenCalled();
    });
});
