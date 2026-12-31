// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { createRoot, createSignal } from "solid-js";
import { describe, expect, it, vi } from "vitest";

vi.mock("@/app/store/global", () => ({ getApi: () => ({ getAboutModalDetails: () => ({ version: "1.0.0" }) }) }));
vi.mock("@/app/store/agent-pane-state-store", () => ({ snapshot: () => undefined }));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
vi.mock("@/app/store/rpc-api", () => ({
    RpcApi: {
        AgentPeerLabelsCommand: async () => ({}),
        GetAgentContentCommand: async () => null,
        ListAgentIdentitiesCommand: async () => [],
    },
}));
vi.mock("@/app/view/identity/identity-model", () => ({ loadAccounts: () => [] }));

import { startupOnReady } from "./startupOnReady";

const settle = () => new Promise((r) => setTimeout(r, 0));

describe("startupOnReady", () => {
    it("holds the opening turn of a stopped agent until somebody starts it", async () => {
        const send = vi.fn(async () => {});
        const [meta, setMeta] = createSignal<Record<string, unknown>>({ "agent:desired": "stopped" });
        let onReady!: () => Promise<void>;
        const dispose = createRoot((dispose) => {
            onReady = startupOnReady({
                blockId: "blk-1",
                agentId: "a1",
                block: () => ({ meta: meta() }),
                currentAgent: () => ({ id: "a1", name: "Quiet", provider: "codex" }) as never,
                peerAgents: () => [],
                providerDisplayName: () => "Codex",
                send,
                log: () => {},
            });
            return dispose;
        });

        await onReady();
        expect(send).not.toHaveBeenCalled();

        setMeta({ "agent:desired": "running" });
        await settle();
        expect(send).toHaveBeenCalledTimes(1);
        dispose();
    });
});
