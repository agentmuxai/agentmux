// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** Starting an agent from the summary clears its held pane, just as the held card's own Start does. */

import { createRoot } from "solid-js";
import { afterEach, describe, expect, it, vi } from "vitest";

const h = vi.hoisted(() => ({
    post: vi.fn(),
    start: vi.fn(),
    setMeta: vi.fn(),
    setActive: vi.fn(),
}));
vi.mock("./move-in-http", () => ({ post: (...a: unknown[]) => h.post(...a) }));
vi.mock("@/app/store/agent-runtime-live", () => ({ startAgent: (...a: unknown[]) => h.start(...a) }));
vi.mock("@/app/store/block-meta", () => ({ setBlockMeta: (...a: unknown[]) => h.setMeta(...a) }));
vi.mock("@/app/store/services", () => ({ WorkspaceService: { SetActiveTab: (...a: unknown[]) => h.setActive(...a) } }));
vi.mock("@/app/deeplinks/open-view", () => ({ openKanbanBoard: vi.fn() }));

import { useSummaryState } from "./move-in-summary-state";

afterEach(() => {
    h.post.mockReset();
    h.start.mockReset();
    h.setMeta.mockReset();
    h.setActive.mockReset();
});

describe("useSummaryState.startCreatedAgent", () => {
    it("starts the agent, clears the held meta on its tab's pane and shows the tab", async () => {
        h.start.mockResolvedValue(undefined);
        h.setMeta.mockResolvedValue(undefined);
        h.setActive.mockResolvedValue(undefined);
        h.post.mockResolvedValue({ ok: true });
        const state = createRoot(() => useSummaryState(() => "p1", () => {}));
        state.setEnvironment({
            version: 1,
            planId: "p1",
            createdMs: 1,
            board: null,
            tabs: [
                {
                    proposedId: "a-1",
                    definitionId: "def-1",
                    agentName: "Webby",
                    workspaceId: "w-1",
                    tabId: "tab-1",
                    blockId: "blk-1",
                    createdMs: 1,
                },
            ],
        });
        await state.startCreatedAgent({
            proposedId: "a-1",
            definitionId: "def-1",
            name: "Webby",
            domainName: "Site",
            sessions: 1,
            tabId: "tab-1",
        });
        expect(h.start).toHaveBeenCalledWith({ agent_id: "def-1", name: "Webby" });
        expect(h.setMeta).toHaveBeenCalledWith("blk-1", { "moveIn:held": null, "agent:desired": "running" });
        expect(h.setActive).toHaveBeenCalledWith("w-1", "tab-1");
        expect(h.post).toHaveBeenCalledWith("/api/v1/move-in/status", { planId: "p1" });
    });
});
