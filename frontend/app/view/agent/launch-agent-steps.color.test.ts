// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// The border color a launch gives the pane, and what it saves: nothing for an agent that has one or whose content could
// not be read, else a default that srv only adds.
import { beforeEach, describe, expect, it, vi } from "vitest";

const rpc = vi.hoisted(() => ({ GetAllAgentContentCommand: vi.fn(), SetAgentContentCommand: vi.fn() }));
vi.mock("@/app/store/rpc-api", () => ({ RpcApi: rpc }));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
vi.mock("@/app/view/identity/identity-model", () => ({ refreshAccountCache: vi.fn() }));
vi.mock("@/util/logger", () => ({ Logger: { warn: vi.fn(), error: vi.fn(), info: vi.fn() } }));

import { pickAgentColor } from "./agent-color";
import { launchAgentColor, loadAgentContent } from "./launch-agent-steps";

const agent = { id: "agent-1", is_seeded: 0 } as never;
const picked = pickAgentColor("agent-1");
const launchedColor = async () => launchAgentColor(agent, await loadAgentContent("agent-1"));

beforeEach(() => {
    rpc.GetAllAgentContentCommand.mockReset().mockResolvedValue([]);
    rpc.SetAgentContentCommand.mockReset().mockImplementation(async (_client, data) => data);
});

describe("the border color a launch gives the pane", () => {
    it("is the agent's own, and saves nothing", async () => {
        rpc.GetAllAgentContentCommand.mockResolvedValue([{ content_type: "ui:color", content: "#336699" }]);
        expect(await launchedColor()).toBe("#336699");
        expect(rpc.SetAgentContentCommand).not.toHaveBeenCalled();
    });

    it("is a pick for an agent with none, saved only where the shared definition has none", async () => {
        expect(await launchedColor()).toBe(picked);
        expect(rpc.SetAgentContentCommand.mock.calls.map(([, data]) => data)).toEqual([
            { agent_id: "agent-1", content_type: "ui:color", content: picked, only_if_missing: true },
        ]);
    });

    it("is the one the shared definition already has, when srv answers with it", async () => {
        rpc.SetAgentContentCommand.mockResolvedValue({ content_type: "ui:color", content: "#336699" });
        expect(await launchedColor()).toBe("#336699");
    });

    it("saves nothing after a failed read", async () => {
        rpc.GetAllAgentContentCommand.mockRejectedValue(new Error("srv is busy"));
        expect(await launchedColor()).toBe(picked);
        expect(rpc.SetAgentContentCommand).not.toHaveBeenCalled();
    });

    it("is the pick when srv is slow to answer, so the launch goes on", async () => {
        vi.useFakeTimers();
        try {
            rpc.SetAgentContentCommand.mockReturnValue(new Promise(() => {}));
            const color = launchAgentColor(agent, {});
            await vi.advanceTimersByTimeAsync(1500);
            expect(await color).toBe(picked);
        } finally {
            vi.useRealTimers();
        }
    });

    it("is the pick when it could not be saved", async () => {
        rpc.SetAgentContentCommand.mockRejectedValue(new Error("the store is read-only"));
        expect(await launchedColor()).toBe(picked);
    });
});
