// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** A failed call while opening the foreman's pane reads as "not taken", so the person is told. */

import { describe, expect, it, vi } from "vitest";

const hub = vi.hoisted(() => ({ first: "", agents: [] as unknown[] }));

vi.mock("@/app/modals/palette-agents", () => ({
    goToAgent: async () => {
        throw new Error("no window");
    },
    openBlockOf: async () => undefined,
}));
vi.mock("@/app/store/agent-runtime-live", () => ({ sharedAgentRuntime: () => ({ rows: () => [] }) }));
vi.mock("@/app/store/block-layout-actions", () => ({ createBlock: async () => "b" }));
vi.mock("@/app/store/first-start-state", () => ({ askForFirstStart: () => {}, firstStartForeman: () => hub.first }));
vi.mock("@/app/store/global", () => ({ atoms: {} }));
vi.mock("@/app/store/rpc-api", () => ({ RpcApi: { ListAgentDefinitionsCommand: async () => hub.agents } }));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
vi.mock("@/app/store/words-for-pane", () => ({ giveWords: async () => true }));

import { askForeman, foreman, loadForeman } from "./empty-tab";

describe("asking the foreman", () => {
    it("answers false when opening its pane throws", async () => {
        await expect(askForeman({ agent_id: "f", name: "Foreman" }, "hello", false)).resolves.toBe(false);
    });
});

describe("who the box speaks to", () => {
    it("is the agent in the foreman's seat, also after the first start's agent gave it up", async () => {
        hub.first = "old";
        hub.agents = [{ id: "old", name: "Foreman" }, { id: "new", name: "Nora", seat: { role: "foreman" } }];
        await loadForeman();
        expect(foreman()).toEqual({ agent_id: "new", name: "Nora" });
    });

    it("is the first start's agent while nobody has the seat", async () => {
        hub.first = "old";
        hub.agents = [{ id: "old", name: "Foreman" }, { id: "x", name: "Nora" }];
        await loadForeman();
        expect(foreman()).toEqual({ agent_id: "old", name: "Foreman" });
    });
});
