// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** The held pane of an agent Move in created stopped: it says so, and Start starts the agent and clears the hold. */

import { cleanup, fireEvent, render, screen, waitFor } from "@solidjs/testing-library";
import { afterEach, describe, expect, it, vi } from "vitest";

const h = vi.hoisted(() => ({
    start: vi.fn(),
    setMeta: vi.fn(),
    settled: vi.fn(),
}));
vi.mock("@/app/store/rpc-api", () => ({ RpcApi: { AgentStartCommand: (...a: unknown[]) => h.start(...a) } }));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
vi.mock("@/app/store/block-meta", () => ({ setBlockMeta: (...a: unknown[]) => h.setMeta(...a) }));
vi.mock("@/app/tab/agent-mount-watch", () => ({ agentMountSettled: (...a: unknown[]) => h.settled(...a) }));

import { AgentHeldPane } from "./AgentHeldPane";

afterEach(() => {
    cleanup();
    h.start.mockReset();
    h.setMeta.mockReset();
    h.settled.mockReset();
});

describe("AgentHeldPane", () => {
    it("shows the agent stopped and starts it on Start, then clears the hold", async () => {
        h.start.mockResolvedValue({});
        h.setMeta.mockResolvedValue(undefined);
        render(() => <AgentHeldPane blockId="blk-1" agentId="def-1" name="Webby" />);
        expect(screen.getByTestId("agent-held-pane").textContent).toContain("Webby");
        expect(screen.getByTestId("agent-held-pane").textContent).toContain("stopped until you start it");
        expect(h.settled).toHaveBeenCalledWith("blk-1");
        fireEvent.click(screen.getByRole("button", { name: "Start Webby" }));
        await waitFor(() => expect(h.setMeta).toHaveBeenCalled());
        expect(h.start).toHaveBeenCalledWith({}, { agent_id: "def-1" });
        expect(h.setMeta).toHaveBeenCalledWith("blk-1", { "moveIn:held": null, "agent:desired": "running" });
    });

    it("says why when the agent could not be started and keeps the hold", async () => {
        h.start.mockRejectedValue(new Error("capacity: memory is full"));
        render(() => <AgentHeldPane blockId="blk-1" agentId="def-1" name="Webby" />);
        fireEvent.click(screen.getByRole("button", { name: "Start Webby" }));
        await waitFor(() => expect(screen.getByText("Could not start: Memory is full. Free up memory or stop an agent, then try again.")).toBeTruthy());
        expect(h.setMeta).not.toHaveBeenCalled();
    });
});
