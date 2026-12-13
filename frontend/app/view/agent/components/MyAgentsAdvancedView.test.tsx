// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** The Advanced view of a My Agents row: one entry, Instruction sets, with how many the agent has picked. */

import { cleanup, fireEvent, render, screen, waitFor } from "@solidjs/testing-library";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const getAgentBundles = vi.fn();
vi.mock("@/app/store/rpc-api", () => ({
    RpcApi: { GetAgentBundlesCommand: (...args: unknown[]) => getAgentBundles(...args) },
}));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));

import type { RecentSessionRow } from "@/types/rpc/RecentSessionRow";
import { MyAgentsAdvancedView } from "./MyAgentsAdvancedView";

const row = { definition_id: "agent-7" } as unknown as RecentSessionRow;

beforeEach(() => {
    getAgentBundles.mockReset();
});
afterEach(cleanup);

describe("MyAgentsAdvancedView", () => {
    it("offers Instruction sets, and opens the agent's list from it", async () => {
        getAgentBundles.mockResolvedValue({ bundle_ids: [] });
        const openSubView = vi.fn();
        render(() => <MyAgentsAdvancedView row={row} panels={{ openSubView }} />);
        const button = screen.getByTestId("agent-my-agents-bundles");
        expect(button.textContent).toContain("Instruction sets…");
        fireEvent.click(button);
        expect(openSubView).toHaveBeenCalledWith(row, "bundles");
        expect(getAgentBundles).toHaveBeenCalledWith({}, { agent_id: "agent-7" });
    });

    it("shows how many the agent has picked, so an agent that already has some finds them", async () => {
        getAgentBundles.mockResolvedValue({ bundle_ids: ["a"] });
        render(() => <MyAgentsAdvancedView row={row} panels={{ openSubView: vi.fn() }} />);
        await waitFor(() => expect(screen.getByTestId("agent-my-agents-bundles-count").textContent).toBe("1 picked"));
    });

    it("shows no count for an agent with none, or when the list can't be read", async () => {
        getAgentBundles.mockImplementation(() => Promise.reject(new Error("offline")));
        render(() => <MyAgentsAdvancedView row={row} panels={{ openSubView: vi.fn() }} />);
        await waitFor(() => expect(getAgentBundles).toHaveBeenCalled());
        expect(screen.queryByTestId("agent-my-agents-bundles-count")).toBeNull();
    });
});
