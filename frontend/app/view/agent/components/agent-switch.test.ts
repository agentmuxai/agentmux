// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const h = vi.hoisted(() => ({
    loadObject: vi.fn(),
    revealBlock: vi.fn(),
    openAgentInActiveTab: vi.fn(),
}));

vi.mock("@/app/util/reveal-block", () => ({
    loadObject: h.loadObject,
    revealBlock: h.revealBlock,
}));
vi.mock("@/app/store/agent-runtime-live", () => ({ openAgentInActiveTab: h.openAgentInActiveTab }));
vi.mock("@/app/i18n/i18n", () => ({
    t: (_key: string, params?: { reason?: string }) => `Couldn't switch to its pane: ${params?.reason ?? ""}.`,
}));

import { switchToExistingAgent } from "./agent-switch";

beforeEach(() => {
    vi.clearAllMocks();
    h.loadObject.mockResolvedValue({ meta: { view: "agent" } });
    h.revealBlock.mockResolvedValue({ ok: true });
    h.openAgentInActiveTab.mockResolvedValue(undefined);
});
afterEach(() => vi.restoreAllMocks());

describe("switch to existing agent", () => {
    it("reveals a pane open in another tab or window, and focuses it quietly", async () => {
        await expect(switchToExistingAgent("blk-1")).resolves.toEqual({ ok: true });
        expect(h.loadObject).toHaveBeenCalledWith("block", "blk-1");
        expect(h.revealBlock).toHaveBeenCalledWith("blk-1", { source: "picker", quiet: true, requireRaised: true });
        expect(h.openAgentInActiveTab).not.toHaveBeenCalled();
    });

    it("reopens a parked agent where it was instead of trying to reveal a pane it has not got", async () => {
        h.loadObject.mockResolvedValue({
            meta: { "agent:parked": true, agentInstanceId: "inst-1", agentId: "def-1", agentName: "Maks" },
        });
        await expect(switchToExistingAgent("blk-parked")).resolves.toEqual({ ok: true });
        expect(h.openAgentInActiveTab).toHaveBeenCalledWith({ agent_id: "inst-1", name: "Maks" });
        expect(h.revealBlock).not.toHaveBeenCalled();
    });

    it("falls back to the agent id for a parked pane with no instance or name", async () => {
        h.loadObject.mockResolvedValue({ meta: { "agent:parked": true, agentId: "def-1" } });
        await switchToExistingAgent("blk-parked");
        expect(h.openAgentInActiveTab).toHaveBeenCalledWith({ agent_id: "def-1", name: "def-1" });
    });

    it("returns the refusal for a parked agent that could not be reopened", async () => {
        h.loadObject.mockResolvedValue({ meta: { "agent:parked": true, agentId: "def-1", agentName: "Maks" } });
        h.openAgentInActiveTab.mockResolvedValue("its workspace is gone");
        await expect(switchToExistingAgent("blk-parked")).resolves.toEqual({
            ok: false,
            message: "Couldn't switch to its pane: its workspace is gone.",
        });
    });

    it("reports a parked agent reopened in another window that could not be brought to the front", async () => {
        h.loadObject.mockResolvedValue({ meta: { "agent:parked": true, agentId: "def-1", agentName: "Maks" } });
        h.openAgentInActiveTab.mockResolvedValue("its window could not be brought to the front");
        await expect(switchToExistingAgent("blk-parked")).resolves.toEqual({
            ok: false,
            message: "Couldn't switch to its pane: its window could not be brought to the front.",
        });
    });

    it("says why when the pane is no longer there, instead of doing nothing", async () => {
        h.loadObject.mockResolvedValue(null);
        h.revealBlock.mockResolvedValue({ ok: false, reason: "not-found" });
        await expect(switchToExistingAgent("blk-gone")).resolves.toEqual({
            ok: false,
            message: "Couldn't switch to its pane: it is no longer open.",
        });
    });

    it("says when the other window could not be brought to the front", async () => {
        h.revealBlock.mockResolvedValue({ ok: false, reason: "remote-failed", detail: "window-not-raised" });
        await expect(switchToExistingAgent("blk-other")).resolves.toEqual({
            ok: false,
            message: "Couldn't switch to its pane: its window could not be brought to the front.",
        });
    });

    it("treats a superseded reveal as done, since the newer request shows the pane", async () => {
        h.revealBlock.mockResolvedValue({ ok: false, reason: "superseded" });
        await expect(switchToExistingAgent("blk-1")).resolves.toEqual({ ok: true });
    });
});
