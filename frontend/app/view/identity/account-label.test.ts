// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// SPEC_ACCOUNT_EMAIL_IN_ARMORY_2026_09_23.md §3: an account is called
// by its login email when the provider recorded one, else by its name.

import { describe, expect, it } from "vitest";
import { accountLabel, boundAccountEmail, sharedEmailLabel, shortenEmail } from "./identity-model";

/** An account as the label code reads it: provider, login email and, when srv names one, the organisation. */
const acct = (email: string, provider: "anthropic" | "openai", organization?: string) => ({
    name: "claude-oauth",
    provider,
    context: organization ? { email, organization } : { email },
});

describe("accountLabel", () => {
    it("is the login email when one is recorded", () => {
        expect(accountLabel({ name: "claude-oauth", context: { email: "me@example.com" } })).toBe(
            "me@example.com"
        );
    });

    it("falls back to the account name", () => {
        expect(accountLabel({ name: "claude-oauth", context: {} })).toBe("claude-oauth");
        expect(accountLabel({ name: "claude-oauth", context: { email: "" } })).toBe("claude-oauth");
        expect(accountLabel({ name: "claude-oauth" } as never)).toBe("claude-oauth");
    });

    it("is only the email: an old number on the account is never shown", () => {
        const a = { name: "claude-oauth", provider: "anthropic" as const, context: { email: "me@example.com", seq: 2 } as never };
        expect(accountLabel(a, [a, { ...a, context: { email: "ME@example.com", seq: 1 } as never }])).toBe("me@example.com");
    });

    it("adds the organisation while two accounts of one provider share the email", () => {
        const personal = acct("me@example.com", "anthropic", "Personal");
        const team = acct("ME@example.com", "anthropic", "Acme Team");
        expect(accountLabel(team, [personal, team])).toBe("ME@example.com (Acme Team)");
        expect(accountLabel(personal, [personal, team])).toBe("me@example.com (Personal)");
        expect(accountLabel(team)).toBe("ME@example.com");
    });

    it("leaves a lone account, another provider's account and an unnamed organisation as the email", () => {
        const a = acct("me@example.com", "anthropic", "Acme Team");
        const other = acct("me@example.com", "openai", "Acme Team");
        expect(sharedEmailLabel(a, "me@example.com", [a])).toBe("me@example.com");
        expect(sharedEmailLabel(a, "me@example.com", [a, other])).toBe("me@example.com");
        const unnamed = acct("me@example.com", "anthropic");
        expect(sharedEmailLabel(unnamed, "me@example.com", [unnamed, a])).toBe("me@example.com");
    });
});

// The agent composer's "Logged in" chip shows the account email instead, in
// at most 22 characters by default (full address in the tooltip). The part
// before the @ shortens first, in the middle, down to its first character +
// its last two; only then does the domain shorten the same way, keeping its TLD.
describe("shortenEmail", () => {
    it("keeps a trailing organisation whole and shortens the address before it", () => {
        expect(shortenEmail("jonathan.ross@anthropic.com (Acme Team)")).toBe("jonat…ss@anthropic.com (Acme Team)");
        expect(shortenEmail("me@x.com (Acme Team)")).toBe("me@x.com (Acme Team)");
    });

    describe("default budget (22)", () => {
        it("returns an email that fits unchanged", () => {
            expect(shortenEmail("alice@example.com")).toBe("alice@example.com");
            expect(shortenEmail("someone@anthropic.com")).toBe("someone@anthropic.com");
        });

        it("shortens only the part before @ while the whole domain still fits", () => {
            expect(shortenEmail("jonathan.ross@anthropic.com")).toBe("jonat…ss@anthropic.com");
            expect(shortenEmail("jonathan.ross@anthropic.com").length).toBeLessThanOrEqual(22);
        });

        it("keeps the last two characters before @ so similar names stay distinguishable", () => {
            expect(shortenEmail("alice.dev.one@example.com")).toBe("alice.d…ne@example.com");
            expect(shortenEmail("alice.dev.two@example.com")).toBe("alice.d…wo@example.com");
        });

        it("then shortens a long domain the same way, keeping its TLD", () => {
            const out = shortenEmail("someone@engineering.example-corporation.com");
            expect(out.startsWith("s…ne@")).toBe(true);
            expect(out.endsWith("n.com")).toBe(true);
            expect(out.length).toBeLessThanOrEqual(22);
        });

        it("middle-shortens a value with no @ rather than breaking", () => {
            const out = shortenEmail("claude-oauth-account-with-a-long-name");
            expect(out).toContain("…");
            expect(out.length).toBeLessThanOrEqual(22);
        });
    });

    describe("a tighter budget (12)", () => {
        const fits = (s: string) => expect(s.length).toBeLessThanOrEqual(12);

        it("returns an email that fits unchanged", () => {
            expect(shortenEmail("me@gmail.com", 12)).toBe("me@gmail.com");
        });

        it("shortens only the part before @ while the whole domain still fits", () => {
            expect(shortenEmail("jonathan.ross@ex.io", 12)).toBe("jon…ss@ex.io");
        });

        it("then shortens the domain the same way, keeping its TLD", () => {
            expect(shortenEmail("alice@example.com", 12)).toBe("a…ce@e…e.com");
            expect(shortenEmail("someone@anthropic.com", 12)).toBe("s…ne@a…c.com");
            fits(shortenEmail("alice@example.com", 12));
        });

        it("never shortens a part that is already at or below its minimum", () => {
            expect(shortenEmail("ab@engineering.example.com", 12)).toBe("ab@eng…e.com");
        });

        it("handles a domain without a dot", () => {
            const out = shortenEmail("someone@localhost-machine", 12);
            expect(out.startsWith("s…ne@")).toBe(true);
            fits(out);
        });
    });
});

describe("boundAccountEmail", () => {
    const accounts = [
        { id: "a1", name: "claude-oauth", context: { email: "alice@example.com" } },
        { id: "a2", name: "claude-oauth", context: {} },
    ];

    it("is the email of the account the agent is bound to", () => {
        expect(boundAccountEmail(accounts, "a1")).toBe("alice@example.com");
    });

    it("is undefined when unbound, unknown, or the account recorded no email", () => {
        expect(boundAccountEmail(accounts, undefined)).toBeUndefined();
        expect(boundAccountEmail(accounts, "missing")).toBeUndefined();
        expect(boundAccountEmail(accounts, "a2")).toBeUndefined();
    });
});
