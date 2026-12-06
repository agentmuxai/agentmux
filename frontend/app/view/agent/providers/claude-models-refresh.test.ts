// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { beforeEach, describe, expect, it, vi } from "vitest";

const h = vi.hoisted(() => ({ calls: 0, reply: { models: [] } as unknown, fail: false }));

vi.mock("@/app/store/rpc-api", () => ({
    RpcApi: {
        ProvidersModelsCommand: async () => {
            h.calls++;
            if (h.fail) throw new Error("rpc down");
            return h.reply;
        },
    },
}));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));

import { _resetClaudeModelsRefreshForTests, FRESH_MS, refreshClaudeModels, RETRY_MS } from "./claude-models-refresh";
import { getProvider } from "./model-overlay";

const opusLabel = () => getProvider("claude")!.models!.find((m) => m.value === "opus")!.label;

describe("refreshClaudeModels", () => {
    beforeEach(() => {
        _resetClaudeModelsRefreshForTests();
        h.calls = 0;
        h.fail = false;
        h.reply = { models: [] };
    });

    it("asks again after an empty answer, so a login that came after startup still gets the live list", async () => {
        refreshClaudeModels(0);
        await vi.waitFor(() => expect(h.calls).toBe(1));
        refreshClaudeModels(RETRY_MS - 1);
        expect(h.calls).toBe(1);

        h.reply = { models: [{ id: "claude-opus-5-8", display_name: "Claude Opus 5.8" }] };
        refreshClaudeModels(RETRY_MS);
        await vi.waitFor(() => expect(opusLabel()).toBe("Opus 5.8"));
    });

    it("does not ask again for a while once it has the list, then does when the menu opens later", async () => {
        h.reply = { models: [{ id: "claude-opus-5-8", display_name: "Claude Opus 5.8" }] };
        refreshClaudeModels(0);
        await vi.waitFor(() => expect(h.calls).toBe(1));
        await vi.waitFor(() => expect(opusLabel()).toBe("Opus 5.8"));
        refreshClaudeModels(FRESH_MS - 1);
        expect(h.calls).toBe(1);

        h.reply = { models: [{ id: "claude-opus-5-9", display_name: "Claude Opus 5.9" }] };
        refreshClaudeModels(FRESH_MS);
        await vi.waitFor(() => expect(opusLabel()).toBe("Opus 5.9"));
    });

    it("keeps what it has when the call fails, and tries again after the retry time", async () => {
        h.fail = true;
        refreshClaudeModels(0);
        await vi.waitFor(() => expect(h.calls).toBe(1));
        h.fail = false;
        refreshClaudeModels(RETRY_MS);
        await vi.waitFor(() => expect(h.calls).toBe(2));
    });
});
