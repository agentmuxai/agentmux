// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** The first start's foreman is greeted by AgentMux: connecting it must not spend a model turn. */

import { describe, expect, it, vi } from "vitest";

const sent = vi.hoisted(() => vi.fn(async () => {}));

vi.mock("@/app/store/global", () => ({ getApi: () => ({}) }));
vi.mock("@/app/store/agent-pane-state-store", () => ({ snapshot: () => undefined }));
vi.mock("@/app/store/first-start-state", () => ({ firstStartUnspoken: () => "foreman-1", writeFirstStart: async () => {} }));
vi.mock("@/app/store/rpc-api", () => ({ RpcApi: {} }));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
vi.mock("@/app/view/identity/identity-model", () => ({ loadAccounts: () => [] }));
vi.mock("./sendStartupSequence", () => ({ sendStartupSequence: sent }));

import { startupOnReady } from "./startupOnReady";

const ready = (agentId: string, meta: Record<string, unknown> = {}) =>
    startupOnReady({
        blockId: "b",
        agentId,
        block: () => ({ meta }),
        currentAgent: () => undefined,
        peerAgents: () => [],
        providerDisplayName: () => "Claude",
        send: async () => {},
        log: () => {},
    })();

describe("startupOnReady", () => {
    it("sends the new foreman no opening turn", async () => {
        await ready("foreman-1");
        expect(sent).not.toHaveBeenCalled();
    });

    it("sends it for any other agent, and for the foreman resuming a session", async () => {
        await ready("someone-else");
        await ready("foreman-1", { "agent:sessionid": "s1" });
        expect(sent).toHaveBeenCalledTimes(2);
    });
});
