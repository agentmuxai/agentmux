// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// What a service-OAuth account's card says beyond its status
// (docs/specs/SPEC_GOOGLE_CONNECTORS_GMAIL_CALENDAR_DRIVE_2026_10_14.md §7).

import { afterEach, describe, expect, it } from "vitest";

import type { Account } from "@/app/view/identity/identity-model";
import {
    canReconnect,
    cliSignInOf,
    clientModeTag,
    githubConnectedAs,
    githubGrantIsGone,
    isBlockedError,
    isBrokeredGithub,
    isServiceOAuthAccount,
    oauthNote,
    partlyGrantedLine,
    reconnectScopes,
    requestReconnect,
    scopeLabel,
    setOAuthNote,
    takeReconnectRequest,
} from "./oauth-account-state";

const CAL = "https://www.googleapis.com/auth/calendar.events";

function google(over: Partial<Account> = {}): Account {
    return {
        id: "g1",
        name: "google",
        provider: "google",
        kind: "oauth",
        secret_ref: { backend: "keychain", service: "agentmux", account: "g1" },
        context: { email: "me@example.com", oauth_client: { mode: "byo", client_id: "cid" } },
        assigned_agents: [],
        status: "valid",
        created_at: "0",
        updated_at: "0",
        ...over,
    };
}

afterEach(() => {
    setOAuthNote("g1", null);
    takeReconnectRequest("g1");
});

describe("service-OAuth accounts", () => {
    it("are OAuth accounts whose tokens srv keeps in the keychain", () => {
        expect(isServiceOAuthAccount(google())).toBe(true);
        // A CLI login (Claude's config dir) isn't one, nor is a key.
        expect(isServiceOAuthAccount(google({ provider: "claude" as Account["provider"], secret_ref: { backend: "oauth_config_dir" } }))).toBe(false);
        expect(isServiceOAuthAccount(google({ kind: "api_key" }))).toBe(false);
    });

    it("tag the user's own client and a Workspace internal one, not AgentMux's", () => {
        expect(clientModeTag(google())).toBe("Your own client");
        expect(clientModeTag(google({ context: { oauth_client: { mode: "workspace" } } }))).toBe("Workspace internal");
        expect(clientModeTag(google({ context: { oauth_client: { mode: "builtin" } } }))).toBeNull();
        expect(clientModeTag(google({ context: {} }))).toBeNull();
    });

    it("recognize the organization's block srv reports for admin_policy_enforced", () => {
        expect(
            isBlockedError(
                "blocked by your organization: a google Workspace administrator doesn't allow this app (admin_policy_enforced).",
            ),
        ).toBe(true);
        expect(isBlockedError("access denied: the consent screen was cancelled or declined")).toBe(false);
        expect(isBlockedError(undefined)).toBe(false);
    });

    it("name permissions in words and say which weren't granted", () => {
        expect(scopeLabel(CAL)).toBe("Calendar events");
        expect(scopeLabel("email")).toBe("Email address");
        expect(scopeLabel("https://www.googleapis.com/auth/unknown.scope")).toBe("unknown.scope");
        expect(partlyGrantedLine([])).toBeNull();
        expect(partlyGrantedLine([CAL])).toBe("Partly granted: Calendar events wasn't allowed");
        expect(partlyGrantedLine([CAL, "email", "https://www.googleapis.com/auth/userinfo.email"])).toBe(
            "Partly granted: Calendar events, Email address weren't allowed",
        );
    });

    it("reconnect for the scopes the account had beyond the base sign-in", () => {
        const a = google({
            context: { granted_scopes: ["openid", "https://www.googleapis.com/auth/userinfo.email", CAL] },
        });
        expect(reconnectScopes(a)).toEqual([CAL]);
        expect(reconnectScopes(google({ context: {} }))).toEqual([]);
    });

    it("offer Reconnect when the login stopped working or the organization blocked it", () => {
        expect(canReconnect(google())).toBe(false);
        expect(canReconnect(google({ status: "needs_reauth" }))).toBe(true);
        setOAuthNote("g1", { blocked: "blocked by your organization" });
        expect(canReconnect(google())).toBe(true);
        // A CLI login can't be reconnected from here.
        expect(canReconnect(google({ id: "c1", secret_ref: { backend: "oauth_config_dir" }, status: "needs_reauth" }))).toBe(false);
    });

    it("offer Reconnect when the provider refused the sign-in", () => {
        // What the card calls "Couldn't connect": agents can't run on it, so signing in again is the way on.
        expect(canReconnect(google({ status: "invalid" }))).toBe(true);
    });

    it("keep a note only while it says something", () => {
        setOAuthNote("g1", { missingScopes: [CAL] });
        expect(oauthNote("g1")?.missingScopes).toEqual([CAL]);
        setOAuthNote("g1", { missingScopes: [] });
        expect(oauthNote("g1")).toBeUndefined();
    });

    it("hand a card's Reconnect to its details once", () => {
        requestReconnect("g1");
        expect(takeReconnectRequest("other")).toBe(false);
        expect(takeReconnectRequest("g1")).toBe(true);
        expect(takeReconnectRequest("g1")).toBe(false);
    });
});

describe("a GitHub account made through the broker", () => {
    const gh = (context: Record<string, unknown>) => ({ provider: "github" as const, context });

    it("reads as who is connected", () => {
        expect(githubConnectedAs(gh({ github_login: "octo", github_user_id: 42 }))).toBe("@octo (id 42)");
        expect(githubConnectedAs(gh({ github_login: "octo" }))).toBe("@octo");
        expect(githubConnectedAs(gh({}))).toBeNull();
        expect(githubConnectedAs({ provider: "google", context: { github_login: "octo" } })).toBeNull();
    });

    it("is the broker's only when its context says so", () => {
        expect(isBrokeredGithub(gh({ broker: true }))).toBe(true);
        expect(isBrokeredGithub(gh({}))).toBe(false);
        expect(isBrokeredGithub({ provider: "google", context: { broker: true } })).toBe(false);
    });

    it("is gone only on a clear answer: revoked, blocked or never made", () => {
        for (const status of ["revoked", "blocked", "none"]) expect(githubGrantIsGone({ signedIn: true, status })).toBe(true);
        expect(githubGrantIsGone({ signedIn: true, status: "active" })).toBe(false);
        // A failure to ask says nothing, and nothing was asked when signed out.
        expect(githubGrantIsGone({ signedIn: true, error: "unavailable" })).toBe(false);
        expect(githubGrantIsGone({ signedIn: false, status: "revoked" })).toBe(false);
    });
});

function cli(provider: string, over: Partial<Account> = {}): Account {
    return google({
        id: "c1",
        name: `${provider}-oauth`,
        provider: provider as Account["provider"],
        secret_ref: { backend: "oauth_config_dir", dir: "/tmp/acct-1" },
        context: {},
        ...over,
    });
}

describe("a CLI sign-in's account", () => {
    it("is one whose login Connectors runs: Claude Code's, Codex's and Grok Build's, kept in a directory of its own", () => {
        expect(cliSignInOf(cli("claude"))).toEqual({ provider: "claude", brand: "Anthropic" });
        expect(cliSignInOf(cli("codex"))).toEqual({ provider: "codex", brand: "ChatGPT" });
        expect(cliSignInOf(cli("grok"))).toEqual({ provider: "grok", brand: "Grok" });
        // A login Connectors doesn't run, a service sign-in and a key are none.
        expect(cliSignInOf(cli("copilot"))).toBeUndefined();
        expect(cliSignInOf(google())).toBeUndefined();
        expect(cliSignInOf(cli("claude", { kind: "api_key" }))).toBeUndefined();
        expect(cliSignInOf(cli("claude", { secret_ref: { backend: "keychain", service: "s", account: "a" } }))).toBeUndefined();
    });

    it("offers Reconnect once the provider no longer accepts the login", () => {
        expect(canReconnect(cli("claude"))).toBe(false);
        expect(canReconnect(cli("claude", { status: "unknown" }))).toBe(false);
        for (const status of ["expired", "needs_reauth", "invalid"] as const) {
            expect(canReconnect(cli("claude", { status })), status).toBe(true);
            expect(canReconnect(cli("codex", { status })), status).toBe(true);
            expect(canReconnect(cli("grok", { status })), status).toBe(true);
        }
        // Not for a login Connectors doesn't run.
        expect(canReconnect(cli("copilot", { status: "needs_reauth" }))).toBe(false);
    });
});
