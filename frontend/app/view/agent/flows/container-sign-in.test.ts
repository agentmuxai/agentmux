// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it, vi } from "vitest";

const poll = vi.fn();
vi.mock("@/app/store/rpc-api", () => ({
    RpcApi: { AuthStartCommand: async () => ({ sessionId: "s1" }), AuthPollCommand: () => poll(), AuthCancelCommand: async () => ({}) },
}));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
vi.mock("./open-oauth-pane", () => ({ openOAuthBrowserPane: async () => "opened" }));

import { t } from "@/app/i18n/i18n";
import type { ProviderDefinition } from "../providers";
import { signInToContainer } from "./container-sign-in";

describe("a container sign-in left alone until it runs out", () => {
    it("says so in words for the person, not in srv's", async () => {
        poll.mockResolvedValue({ status: "failed", error: "auth session timed out after 600s" });
        const setAuthUrl = vi.fn();
        const result = await signInToContainer({
            provider: { id: "claude", cliCommand: "claude", authLoginCommand: [], authCheckCommand: [] } as unknown as ProviderDefinition,
            blockId: "b1",
            setAuthUrl,
            log: () => {},
            isCancelled: () => false,
            onWaiting: () => {},
        });
        expect(result).toEqual({ kind: "error", message: t("containerSignIn.timedOut") });
        expect(setAuthUrl).toHaveBeenLastCalledWith(null);
    });
});
