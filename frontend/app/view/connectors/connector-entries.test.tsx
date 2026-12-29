// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// What Connectors' list shows for each connector: its state in words, its tone, its one control and its place
// (docs/specs/SPEC_CONNECTORS_ONE_LIST_2026_11_19.md §4.2, §4.3, §3 D6, §4.10).

import { afterEach, beforeEach, describe, expect, it } from "vitest";

import { SERVICES, type GoogleService } from "@/app/view/accounts/google-services";
import { setOAuthNote } from "@/app/view/accounts/oauth-account-state";
import type { Account } from "@/app/view/identity/identity-model";
import { accountState, connectorEntries, connectorMatches, type CloudSession } from "./connector-entries";
import { linkTarget } from "./google-tile";
import { makeXaiTextOnly } from "./text-only-tile-for-tests";

function account(id: string, provider: string, email: string, extra: Record<string, unknown> = {}): Account {
    return {
        id,
        name: `${provider}-${id}`,
        provider,
        kind: "oauth",
        secret_ref: { backend: "keychain", service: "agentmux", account: id },
        context: { email },
        assigned_agents: [],
        status: "valid",
        created_at: "2026-10-01T00:00:00Z",
        updated_at: "2026-10-01T00:00:00Z",
        ...extra,
    } as unknown as Account;
}

/** A Google account that has these services on: the scopes its token was granted. */
function google(id: string, email: string, services: GoogleService[], extra: Record<string, unknown> = {}): Account {
    const granted_scopes = SERVICES.filter((x) => services.includes(x.service)).flatMap((x) => x.readScopes);
    return { ...account(id, "google", email, extra), context: { email, granted_scopes } } as unknown as Account;
}

const CLOUD_OK: CloudSession = { connected: true, valid: true, email: "cloud@example.com" };
const byKey = (entries: ReturnType<typeof connectorEntries>, key: string) => entries.find((e) => e.key === key)!;

// The cases below for an agent that signs in inside its own pane use xAI as that tile (the catalog has no other).
let restoreXai = () => {};
beforeEach(() => {
    restoreXai = makeXaiTextOnly();
});
afterEach(() => {
    restoreXai();
    setOAuthNote("g1", null);
});

describe("connector order", () => {
    it("lists every connector in the catalog's order with the text-only agents last, when nothing is connected", () => {
        const entries = connectorEntries([], null);
        expect(entries.map((e) => e.key)).toEqual([
            "agentmux", "github", "google", "aws", "openai", "anthropic", "slack", "custom", "xai",
        ]);
        expect(entries.every((e) => !e.connected && e.state === null)).toBe(true);
    });

    it("puts the connected ones first, AgentMux Cloud, then the catalog's order, and leaves the rest where they were", () => {
        const entries = connectorEntries([account("a", "aws", "ops@example.com", { kind: "role" }), account("c", "claude", "me@example.com")], CLOUD_OK);
        expect(entries.map((e) => e.key).slice(0, 5)).toEqual(["agentmux", "aws", "anthropic", "github", "google"]);
        expect(entries.slice(0, 3).every((e) => e.connected)).toBe(true);
        expect(entries.slice(3).every((e) => !e.connected)).toBe(true);
    });

    it("is the same order however many accounts there are (the order is data, never the pane's width)", () => {
        const some = connectorEntries([google("g1", "me@example.com", ["gmail"])], null).map((e) => e.key);
        expect(some).toEqual(["google", "agentmux", "github", "aws", "openai", "anthropic", "slack", "custom", "xai"]);
    });
});

describe("a connector that is not connected", () => {
    it("says what it is for and offers Connect", () => {
        const github = byKey(connectorEntries([], null), "github");
        expect(github.line).toBe("Repositories, pull requests and Actions for your agents");
        expect(github.control).toBe("connect");
    });

    it("offers How to connect, not a button that does nothing, for an agent that signs in inside its own pane", () => {
        const entries = connectorEntries([], null);
        expect(byKey(entries, "xai").control).toBe("howto");
        expect(byKey(entries, "xai").textOnly).toBe(true);
    });
});

describe("a connected connector", () => {
    it("says who, in words, for one account", () => {
        const g = byKey(connectorEntries([google("g1", "me@example.com", ["gmail"])], null), "google");
        expect(g.connected).toBe(true);
        expect(g.state).toBe("Connected · me@example.com · Gmail");
        expect(g.tone).toBe("ok");
        // Its Connect stays, to add another account (§4.10).
        expect(g.control).toBe("connect");
    });

    it("files a CLI sign-in under its brand (a claude account is Anthropic's)", () => {
        const a = byKey(connectorEntries([account("c", "claude", "me@example.com")], null), "anthropic");
        expect(a.connected).toBe(true);
        expect(a.accounts.map((x) => x.id)).toEqual(["c"]);
    });

    it("says how many accounts, and what is wrong with which, for several", () => {
        const accounts = [
            account("a1", "github", "octo@example.com", { kind: "pat", status: "expired" }),
            account("a2", "github", "other@example.com", { kind: "pat" }),
            account("a3", "github", "third@example.com", { kind: "pat", status: "invalid" }),
        ];
        const github = byKey(connectorEntries(accounts, null), "github");
        expect(github.state).toBe("3 accounts · 1 needs sign-in again · 1 couldn't connect");
        expect(github.tone).toBe("error");
        expect(github.control).toBe("connect");
    });

    it("says 2 accounts alone when both are fine, and the singular for one that needs sign-in", () => {
        const fine = [account("a1", "github", "a@example.com", { kind: "pat" }), account("a2", "github", "b@example.com", { kind: "pat" })];
        expect(byKey(connectorEntries(fine, null), "github").state).toBe("2 accounts");
        const mixed = [fine[0], account("a2", "github", "b@example.com", { kind: "pat", status: "expired" })];
        expect(byKey(connectorEntries(mixed, null), "github").state).toBe("2 accounts · 1 needs sign-in again");
    });

    it("replaces Connect with Reconnect when its one account needs a sign-in again that can be re-run", () => {
        const g = byKey(connectorEntries([google("g1", "me@example.com", ["gmail"], { status: "needs_reauth" })], null), "google");
        expect(g.state).toBe("Needs sign-in again · me@example.com");
        expect(g.tone).toBe("warn");
        expect(g.control).toBe("reconnect");
        expect(g.reconnect?.id).toBe("g1");
    });

    it("keeps Connect when the stored sign-in can't be re-run from here (an expired token)", () => {
        const a = byKey(connectorEntries([account("a1", "github", "octo@example.com", { kind: "pat", status: "expired" })], null), "github");
        expect(a.tone).toBe("warn");
        expect(a.control).toBe("connect");
        expect(a.reconnect).toBeUndefined();
    });

    it("says an organization blocked it", () => {
        setOAuthNote("g1", { blocked: "blocked by your organization: … (admin_policy_enforced)." });
        const g = byKey(connectorEntries([google("g1", "me@example.com", ["gmail"])], null), "google");
        expect(g.state).toBe("Blocked by your organization · me@example.com");
        expect(g.tone).toBe("error");
        expect(g.control).toBe("reconnect");
    });
});

describe("Connect stays (§4.10)", () => {
    it("is on every connector that can take another account, connected or not", () => {
        const connected = connectorEntries([account("a1", "github", "a@example.com", { kind: "pat" }), account("k1", "custom", "k", { kind: "api_key" })], null);
        for (const key of ["github", "custom", "aws", "slack"]) {
            expect(byKey(connected, key).canAdd).toBe(true);
            expect(byKey(connected, key).control).toBe("connect");
        }
        expect(byKey(connected, "github").connected).toBe(true);
        expect(byKey(connected, "aws").connected).toBe(false);
    });

    it("is not on the agents that sign in inside their own pane", () => {
        const entries = connectorEntries([], null);
        expect(byKey(entries, "xai").canAdd).toBe(false);
    });

    it("is on xAI as the catalog has it: Grok Build's browser sign-in, in its place in the list, not last", () => {
        restoreXai();
        const entries = connectorEntries([], null);
        const xai = byKey(entries, "xai");
        expect(xai.textOnly).toBe(false);
        expect(xai.canAdd).toBe(true);
        expect(xai.control).toBe("connect");
        expect(entries.map((e) => e.key)).toEqual([
            "agentmux", "github", "google", "aws", "openai", "anthropic", "xai", "slack", "custom",
        ]);
        expect(xai.line).toBe("Grok Build, by browser sign-in with your Grok or X account");
    });
});

describe("Google is one tile", () => {
    const tile = (accounts: Account[]) => byKey(connectorEntries(accounts, null), "google");

    it("takes the place of the service cards, names what is inside, and offers Connect", () => {
        const entries = connectorEntries([], null);
        expect(entries.filter((e) => e.tile.id === "google").map((e) => e.key)).toEqual(["google"]);
        const g = tile([]);
        expect(g.name).toBe("Google");
        expect(g.line).toBe("Gmail, Calendar, Drive, Gemini and Vertex");
        expect(g.control).toBe("connect");
    });

    it("says who, and the services on", () => {
        expect(tile([google("g1", "me@example.com", ["gmail", "drive"])]).state).toBe("Connected · me@example.com · Gmail, Drive");
    });

    it("counts several accounts and names every service any of them has on", () => {
        const g = tile([google("g1", "me@example.com", ["gmail"]), google("g2", "work@example.com", ["drive", "calendar"])]);
        expect(g.state).toBe("2 accounts · Gmail, Calendar, Drive");
    });

    it("counts an address once when it is signed in for a service and for Antigravity", () => {
        const me = [google("g1", "me@example.com", ["gmail"]), account("a1", "agy", "Me@Example.com")];
        expect(tile(me).state).toBe("Connected · me@example.com · Gmail, Gemini");
        expect(tile([...me, google("g2", "work@example.com", ["drive"])]).state).toBe("2 accounts · Gmail, Drive, Gemini");
        const stale = tile([me[0], account("a1", "agy", "me@example.com", { status: "needs_reauth" })]);
        expect(stale.state).toBe("Needs sign-in again · me@example.com");
        expect(stale.tone).toBe("warn");
    });

    it("lets an account that needs attention win, without listing services under it", () => {
        const g = tile([google("g1", "me@example.com", ["gmail"]), google("g2", "work@example.com", ["drive"], { status: "needs_reauth" })]);
        expect(g.state).toBe("2 accounts · 1 needs sign-in again");
        expect(g.tone).toBe("warn");
        // Exactly one needs it, so the tile offers to sign that one in again.
        expect(g.control).toBe("reconnect");
        expect(g.reconnect?.id).toBe("g2");
    });

    it("does not say Connected for a sign-in with no service on: agents can use nothing with it", () => {
        const g = tile([google("g1", "me@example.com", [])]);
        expect(g.state).toBe("Signed in, no service on · me@example.com");
        expect(g.tone).toBe("idle");
    });

    it("holds every Google account once, the Antigravity and Gemini CLI sign-ins included", () => {
        const accounts = [google("g1", "me@example.com", ["gmail"]), account("a1", "agy", "me@example.com"), account("c1", "gemini", "old@example.com")];
        const entries = connectorEntries(accounts, null);
        expect(tile(accounts).accounts.map((x) => x.id).sort()).toEqual(["a1", "c1", "g1"]);
        expect(entries.flatMap((e) => e.accounts)).toHaveLength(3);
        expect(tile([accounts[1]]).state).toBe("Connected · me@example.com · Gemini");
    });

    it("is found by any service name, connected or not, and by any account on it", () => {
        for (const accounts of [[], [google("g1", "me@example.com", ["gmail"])]]) {
            for (const word of ["gmail", "calendar", "drive", "gemini", "vertex", "antigravity"]) expect(connectorMatches(tile(accounts), word), word).toBe(true);
        }
        expect(connectorMatches(tile([google("g1", "me@example.com", ["gmail"])]), "me@example")).toBe(true);
        expect(connectorMatches(tile([]), "slack")).toBe(false);
    });
});

describe("a link to a card", () => {
    it("lands on the Google tile with that service's row open, for the old names and the new ones", () => {
        for (const row of ["gmail", "calendar", "drive", "gemini", "vertex"]) expect(linkTarget(row), row).toEqual({ key: "google", row });
        expect(linkTarget("google")).toEqual({ key: "google", row: null });
        expect(linkTarget("github")).toEqual({ key: "github", row: null });
    });
});

describe("AgentMux Cloud", () => {
    it("is connected, with its email, when its session works", () => {
        const c = byKey(connectorEntries([], CLOUD_OK), "agentmux");
        expect(c.name).toBe("AgentMux Cloud");
        expect(c.state).toBe("Connected · cloud@example.com");
        expect(c.control).toBe("open");
    });

    it("is the one connector with a single sign-in: no Connect once connected", () => {
        const c = byKey(connectorEntries([], CLOUD_OK), "agentmux");
        expect(c.canAdd).toBe(false);
        expect(c.control).toBe("open");
    });

    it("offers Reconnect when the cloud wants a sign-in again", () => {
        const c = byKey(connectorEntries([], { connected: true, valid: false, needsReauth: true }), "agentmux");
        expect(c.state).toBe("Needs sign-in again");
        expect(c.tone).toBe("warn");
        expect(c.control).toBe("reconnect");
    });

    it("is not connected when signed out", () => {
        const c = byKey(connectorEntries([], { connected: false, valid: false }), "agentmux");
        expect(c.connected).toBe(false);
        expect(c.control).toBe("connect");
    });
});

describe("accountState", () => {
    it("maps every stored status to words and a tone", () => {
        const of = (status: string) => accountState({ id: "x", kind: "api_key", status } as Pick<Account, "id" | "kind" | "status">);
        expect(of("valid")).toEqual({ tone: "ok", word: "Connected" });
        expect(of("expired").tone).toBe("warn");
        expect(of("needs_reauth").word).toBe("Needs sign-in again");
        expect(of("invalid")).toEqual({ tone: "error", word: "Couldn't connect" });
        expect(of("checking").tone).toBe("busy");
        expect(of("unknown")).toEqual({ tone: "idle", word: "Connected, not checked yet" });
    });
});

describe("the filter", () => {
    const entries = connectorEntries([google("g1", "me@example.com", ["gmail"])], CLOUD_OK);
    it("matches every word over the name, the line, the state and the accounts", () => {
        expect(connectorMatches(byKey(entries, "google"), "gmail google")).toBe(true);
        expect(connectorMatches(byKey(entries, "github"), "me@example")).toBe(false);
        expect(connectorMatches(byKey(entries, "agentmux"), "cloud@example", "cloud@example.com")).toBe(true);
        expect(connectorMatches(byKey(entries, "slack"), "")).toBe(true);
    });
});

describe("AgentMux Cloud while the keyring is locked", () => {
    it("stays among the connected ones and says why, though its sign-in can't be read", () => {
        const cloud: CloudSession = { connected: false, valid: false, keyringLocked: true, email: "cloud@example.com" };
        const entry = byKey(connectorEntries([], cloud), "agentmux");
        expect(entry.connected).toBe(true);
        expect(entry.control).toBe("unlock");
        expect(entry.tone).toBe("warn");
        expect(entry.state).toContain("Keyring locked");
        expect(entry.state).toContain("cloud@example.com");
    });
});
