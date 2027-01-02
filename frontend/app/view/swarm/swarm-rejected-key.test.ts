// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// @vitest-environment jsdom
import { createComponent, createRoot, createSignal, type JSX, Suspense } from "solid-js";
import { render } from "solid-js/web";
import { describe, expect, it, vi } from "vitest";
import type { AgentUnavailable } from "@/app/store/agent-unavailable";

const hub = vi.hoisted(() => ({
    account: { kind: "api_key", provider: "anthropic", status: "valid" } as { kind: string; provider: string; status: string },
    listening: new Map<string, () => void>(),
    linked: (): Promise<string> => Promise.resolve("acct"),
}));
vi.mock("@/app/store/mps", () => ({
    onMuxEvent: (event: string, handler: () => void) => {
        hub.listening.set(event, handler);
        return () => hub.listening.delete(event);
    },
}));
vi.mock("@/app/view/agent/flows/login-and-confirm", () => ({ linkedAccountFor: () => hub.linked() }));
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

    it("reads the account again when it or the agent's link changes, while the row is signed out", async () => {
        hub.account = key("valid");
        const r = await row(signedOut);
        expect(r.read()?.key).toBeUndefined();
        hub.account = key("invalid");
        hub.listening.get("identityaccounts:changed")?.();
        await settle();
        expect(r.read()?.key).toBe("Anthropic");
        hub.account = key("valid");
        hub.listening.get("agentidentities:changed:a1")?.();
        await settle();
        expect(r.read()?.key).toBeUndefined();
        r.setState(null);
        await settle();
        expect(hub.listening.size).toBe(0);
        r.dispose();
    });

    it("does not suspend the pane while it asks the first time", async () => {
        hub.linked = () => new Promise<string>(() => {});
        const host = document.createElement("div");
        const Row = (): JSX.Element => {
            const read = withRejectedKey(() => signedOut, () => ({ agentId: "a1", agentProvider: "claude" }));
            return (() => read()?.reason) as unknown as JSX.Element;
        };
        const stop = render(
            () => createComponent(Suspense, { fallback: "pane suspended", get children() { return createComponent(Row, {}); } }),
            host,
        );
        await settle();
        expect(host.textContent).toBe("signed_out");
        stop();
        hub.linked = () => Promise.resolve("acct");
    });
});
