// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** A failed call while opening the foreman's pane reads as "not taken", so the person is told. */

import { describe, expect, it, vi } from "vitest";

vi.mock("@/app/modals/palette-agents", () => ({
    goToAgent: async () => {
        throw new Error("no window");
    },
    openBlockOf: async () => undefined,
}));
vi.mock("@/app/store/agent-runtime-live", () => ({ sharedAgentRuntime: () => ({ rows: () => [] }) }));
vi.mock("@/app/store/block-layout-actions", () => ({ createBlock: async () => "b" }));
vi.mock("@/app/store/first-start-state", () => ({ askForFirstStart: () => {}, firstStartForeman: () => "" }));
vi.mock("@/app/store/global", () => ({ atoms: {} }));
vi.mock("@/app/store/rpc-api", () => ({ RpcApi: {} }));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
vi.mock("@/app/store/words-for-pane", () => ({ giveWords: async () => true }));

import { askForeman } from "./empty-tab";

describe("asking the foreman", () => {
    it("answers false when opening its pane throws", async () => {
        await expect(askForeman({ agent_id: "f", name: "Foreman" }, "hello", false)).resolves.toBe(false);
    });
});
