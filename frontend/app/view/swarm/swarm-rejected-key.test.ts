// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { createRoot, createSignal } from "solid-js";
import { describe, expect, it, vi } from "vitest";
import type { AgentUnavailable } from "@/app/store/agent-unavailable";

const hub = vi.hoisted(() => ({ account: { kind: "api_key", provider: "anthropic", status: "valid" } as { kind: string; provider: string; status: string } }));
vi.mock("@/app/view/agent/flows/login-and-confirm", () => ({ linkedAccountFor: async () => "acct" }));
vi.mock("@/app/store/rpc-api", () => ({ RpcApi: { GetIdentityAccountCommand: async () => hub.account } }));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));

import { withRejectedKey } from "./swarm-rejected-key";

const settle = () => new Promise((done) => setTimeout(done, 0));
async function row(first: AgentUnavailable | null, failure?: { code: string; title: string }) {
    const [state, setState] = createSignal<AgentUnavailable | null>(first);
    const meta = () => ({ agentId: "a1", agentProvider: "claude", ...(failure ? { "agent:last_failure": failure } : {}) });
    const made = createRoot((dispose) => ({ read: withRejectedKey(state, meta), dispose }));
    await settle();
    return { ...made, setState };
}

const key = (status: string) => ({ kind: "api_key", provider: "anthropic", status });
const signedOut: AgentUnavailable = { reason: "signed_out", notSignedIn: true };

describe("a signed-out row on an API key", () => {
    it("says rejected for a key marked invalid", async () => {
        hub.account = key("invalid");
        const r = await row(signedOut);
        expect(r.read()?.key).toBe("Anthropic");
        r.setState(null);
        expect(r.read()).toBeNull();
        r.dispose();
    });

    it("says rejected for a key a turn was refused on", async () => {
        hub.account = key("valid");
        const r = await row({ reason: "signed_out" }, { code: "auth", title: "Authentication failed" });
        expect(r.read()?.key).toBe("Anthropic");
        r.dispose();
    });

    it("keeps today's words for a good key with nothing signed in", async () => {
        hub.account = key("valid");
        const r = await row(signedOut, { code: "auth", title: "Not signed in" });
        expect(r.read()).toEqual(signedOut);
        r.dispose();
    });

    it("keeps today's words for a good key that could not be read", async () => {
        hub.account = key("valid");
        const r = await row(signedOut);
        expect(r.read()).toEqual(signedOut);
        r.dispose();
    });

    it("is left as it was on a sign-in account, and on another reason", async () => {
        hub.account = { kind: "oauth", provider: "claude", status: "invalid" };
        const signIn = await row({ reason: "signed_out" });
        expect(signIn.read()).toEqual({ reason: "signed_out" });
        signIn.dispose();
        hub.account = key("invalid");
        const limited = await row({ reason: "limited" });
        expect(limited.read()).toEqual({ reason: "limited" });
        limited.dispose();
    });
});
