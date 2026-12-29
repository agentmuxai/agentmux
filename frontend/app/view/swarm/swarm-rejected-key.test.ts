// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { createRoot, createSignal } from "solid-js";
import { describe, expect, it, vi } from "vitest";
import type { AgentUnavailable } from "@/app/store/agent-unavailable";

const hub = vi.hoisted(() => ({ account: { kind: "api_key", provider: "anthropic" } as { kind: string; provider: string } }));
vi.mock("@/app/view/agent/flows/login-and-confirm", () => ({ linkedAccountFor: async () => "acct" }));
vi.mock("@/app/store/rpc-api", () => ({ RpcApi: { GetIdentityAccountCommand: async () => hub.account } }));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));

import { withRejectedKey } from "./swarm-rejected-key";

const settle = () => new Promise((done) => setTimeout(done, 0));
const meta = () => ({ agentId: "a1", agentProvider: "claude" });

async function row(first: AgentUnavailable | null) {
    const [state, setState] = createSignal<AgentUnavailable | null>(first);
    const made = createRoot((dispose) => ({ read: withRejectedKey(state, meta), dispose }));
    await settle();
    return { ...made, setState };
}

describe("a signed-out row on an API key", () => {
    it("carries who issued the key", async () => {
        hub.account = { kind: "api_key", provider: "anthropic" };
        const r = await row({ reason: "signed_out", notSignedIn: true });
        expect(r.read()?.key).toBe("Anthropic");
        r.setState(null);
        expect(r.read()).toBeNull();
        r.dispose();
    });

    it("is left as it was on a sign-in, and on another reason", async () => {
        hub.account = { kind: "oauth", provider: "claude" };
        const signIn = await row({ reason: "signed_out" });
        expect(signIn.read()).toEqual({ reason: "signed_out" });
        signIn.dispose();
        hub.account = { kind: "api_key", provider: "anthropic" };
        const limited = await row({ reason: "limited" });
        expect(limited.read()).toEqual({ reason: "limited" });
        limited.dispose();
    });
});
