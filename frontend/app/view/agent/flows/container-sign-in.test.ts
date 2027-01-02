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

const params = () => ({
    provider: { id: "claude", cliCommand: "claude", authLoginCommand: [], authCheckCommand: [] } as unknown as ProviderDefinition,
    blockId: "b1",
    setAuthUrl: vi.fn(),
    log: () => {},
    isCancelled: () => false,
    onWaiting: () => {},
});

describe("a container that takes long to get ready", () => {
    it("leaves the person their whole time once the link is up", async () => {
        vi.useFakeTimers();
        const start = Date.now();
        poll.mockImplementation(async () => {
            const minutes = (Date.now() - start) / 60_000;
            if (minutes < 25) return { status: "pending" };
            if (minutes < 33) return { status: "url-available", authUrl: "https://example.com/sign-in" };
            return { status: "success", email: "me@example.com" };
        });
        const result = signInToContainer(params());
        await vi.advanceTimersByTimeAsync(34 * 60_000);
        expect(await result).toEqual({ kind: "signed-in", email: "me@example.com" });
        vi.useRealTimers();
    });
});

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
