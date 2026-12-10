// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";
import { getCliCatalogEntry } from "./cli-catalog";
import { PROVIDER_ACCESS, getProviderAccess, type AccessClaim, type ProviderAccess } from "./provider-access";
import {
    AGING_DAYS,
    CARD_FILTERS,
    STALE_DAYS,
    accessTagsFor,
    checkedNote,
    daysSince,
    filterCounts,
    freeGuideFor,
    freeTagFor,
    localTagFor,
    matchesFilters,
    onFreeModelTag,
    plainNoteFor,
    providerFreeTag,
    type CardFilter,
} from "./provider-access-model";

const CHECKED = new Date("2026-10-29T12:00:00Z");

function daysAfter(iso: string, days: number): Date {
    return new Date(new Date(`${iso}T12:00:00Z`).getTime() + days * 24 * 60 * 60 * 1000);
}

function claimsOf(a: ProviderAccess): AccessClaim[] {
    return [
        ...(a.free ? [a.free.limits, ...a.free.catches] : []),
        ...(a.local ? [a.local.how, ...(a.local.note ? [a.local.note] : [])] : []),
        ...(a.successor ? [a.successor.text] : []),
        ...(a.plain ? [a.plain] : []),
    ];
}

describe("the access data", () => {
    it("names only providers the picker has a card for, once each", () => {
        const seen = new Set<string>();
        for (const a of PROVIDER_ACCESS) {
            expect(getCliCatalogEntry(a.provider), a.provider).not.toBeNull();
            expect(seen.has(a.provider), `${a.provider} twice`).toBe(false);
            seen.add(a.provider);
        }
    });

    it("gives every claim a source on https and a day that has already passed", () => {
        // Later than CHECKED: a claim re-read after the 2026-10-29 snapshot is still in the past.
        const today = new Date("2026-12-06T12:00:00Z");
        for (const a of PROVIDER_ACCESS) {
            for (const c of claimsOf(a)) {
                expect(c.text.trim().length, a.provider).toBeGreaterThan(0);
                expect(c.source.startsWith("https://"), `${a.provider}: ${c.source}`).toBe(true);
                expect(c.verifiedOn, a.provider).toMatch(/^\d{4}-\d{2}-\d{2}$/);
                expect(daysSince(c.verifiedOn, today), `${a.provider}: ${c.verifiedOn}`).toBeGreaterThanOrEqual(0);
            }
        }
    });

    it("keeps the sign-up link and the steps of every free route short and on https", () => {
        for (const a of PROVIDER_ACCESS) {
            if (!a.free) continue;
            expect(a.free.signupUrl.startsWith("https://"), a.provider).toBe(true);
            expect(a.free.steps.length, a.provider).toBeGreaterThanOrEqual(2);
            expect(a.free.steps.length, a.provider).toBeLessThanOrEqual(3);
            expect(a.free.catches.length, a.provider).toBeLessThanOrEqual(2);
        }
    });

    it("points a successor at a provider that has a card", () => {
        for (const a of PROVIDER_ACCESS) {
            if (a.successor) expect(getCliCatalogEntry(a.successor.provider)).not.toBeNull();
        }
    });

    // The card's own description must not contradict the Free tag on the same card: a person who reads "needs a paid
    // key" next to a Free tag trusts neither.
    it("does not describe a free route as paid-only or subscription-only on the same card", () => {
        const gemini = getCliCatalogEntry("gemini")!.popoverMarkdown;
        expect(gemini).not.toMatch(/paid Gemini API key/);
        expect(gemini).toMatch(/free one/);
        const grok = getCliCatalogEntry("grok")!.popoverMarkdown;
        expect(grok).toMatch(/SuperGrok or X Premium subscription/);
        expect(grok).toMatch(/free to try/);
        expect(grok).not.toMatch(/aren't published|Grok 4\.6/);
        for (const provider of ["gemini", "grok"]) expect(getProviderAccess(provider)?.free).toBeDefined();
    });
});

// The operator approved these sets on 2026-10-29 (SPEC_PROVIDER_CARD_TAGS_FREE_LOCAL §4 and §11). A
// change to one is a decision, so it changes this test on purpose.
describe("who gets which tag", () => {
    const tagged = (label: "Free" | "Local") =>
        PROVIDER_ACCESS.map((a) => a.provider).filter((p) => accessTagsFor(p, CHECKED).some((t) => t.label === label));

    it("gives Free to the four with a tier of their own and the four more that reach a free route model", () => {
        expect(tagged("Free").sort()).toEqual(["claude", "codex", "copilot", "gemini", "grok", "hermes", "opencode", "pi"]);
    });

    it("gives Codex no free tier of its own until it is tested on a real Free account, and Claude Code none either", () => {
        expect(freeTagFor(getProviderAccess("codex"), CHECKED)).toBeNull();
        expect(freeTagFor(getProviderAccess("claude"), CHECKED)).toBeNull();
    });

    it("gives Local to eight providers, Codex and Claude Code among them, and not to Gemini or Muse", () => {
        const local = tagged("Local");
        expect(local).toHaveLength(8);
        expect(local).toContain("codex");
        expect(local).toContain("claude");
        for (const none of ["gemini", "muse"]) expect(local).not.toContain(none);
    });

    it("lists Free before Local on a card that has both", () => {
        expect(accessTagsFor("opencode", CHECKED).map((t) => t.label)).toEqual(["Free", "Local"]);
    });

    it("points Gemini CLI's card at no other provider", () => {
        expect(getProviderAccess("gemini")?.successor).toBeUndefined();
    });
});

describe("how fresh a claim is", () => {
    const claim = (verifiedOn: string): AccessClaim => ({ text: "x", source: "https://example.com", verifiedOn });

    it("is fresh for a month, and says the day it was checked", () => {
        const note = checkedNote([claim("2026-10-29")], daysAfter("2026-10-29", AGING_DAYS));
        expect(note).toEqual({ date: "2026-10-29", state: "fresh", text: "checked 2026-10-29" });
    });

    it("ages after 30 days and says how long ago", () => {
        const note = checkedNote([claim("2026-10-29")], daysAfter("2026-10-29", AGING_DAYS + 11));
        expect(note.state).toBe("aging");
        expect(note.text).toBe("checked 41 days ago, may have changed");
    });

    it("goes stale after 90 days and says since when", () => {
        const fine = checkedNote([claim("2026-10-29")], daysAfter("2026-10-29", STALE_DAYS));
        expect(fine.state).toBe("aging");
        const note = checkedNote([claim("2026-10-29")], daysAfter("2026-10-29", STALE_DAYS + 1));
        expect(note).toEqual({ date: "2026-10-29", state: "stale", text: "Not re-checked since 2026-10-29" });
    });

    it("rests on the oldest claim", () => {
        const note = checkedNote([claim("2026-10-29"), claim("2026-06-01")], CHECKED);
        expect(note.date).toBe("2026-06-01");
        expect(note.state).toBe("stale");
    });
});

describe("the Free and Local tags", () => {
    it("shows Free in the accent tone with the lead, the limit and the catches, at most four lines", () => {
        const tag = freeTagFor(getProviderAccess("gemini"), CHECKED)!;
        expect(tag.label).toBe("Free");
        expect(tag.tone).toBe("accent");
        expect(tag.lines[0]).toBe("Free with an AI Studio key");
        expect(tag.lines.length).toBeLessThanOrEqual(4);
        expect(tag.lines.some((l) => /antigravity/i.test(l))).toBe(false);
        expect(tag.checked.text).toBe("checked 2026-10-29");
    });

    it("turns Free neutral, not hidden, once its claims are stale, and says so", () => {
        const stale = daysAfter("2026-10-29", STALE_DAYS + 1);
        const tag = freeTagFor(getProviderAccess("copilot"), stale)!;
        expect(tag.tone).toBe("neutral");
        expect(tag.checked.text).toBe("Not re-checked since 2026-10-29");
    });

    it("drops Free after a promotion's end date", () => {
        const base = getProviderAccess("grok")!;
        const withEnd: ProviderAccess = { ...base, free: { ...base.free!, expiresOn: "2026-11-15" } };
        expect(freeTagFor(withEnd, new Date("2026-11-15T12:00:00Z"))).not.toBeNull();
        expect(freeTagFor(withEnd, new Date("2026-11-16T12:00:00Z"))).toBeNull();
    });

    it("says Local is documented, not tested, until AgentMux has run it", () => {
        const tag = localTagFor(getProviderAccess("opencode"), CHECKED)!;
        expect(tag.tone).toBe("neutral");
        expect(tag.lines.at(-1)).toBe("Documented by the CLI, not tested by AgentMux.");
        const base = getProviderAccess("opencode")!;
        const tested: ProviderAccess = { ...base, local: { ...base.local!, testedOn: { model: "qwen3-coder:30b", date: "2026-11-02", ok: true } } };
        expect(localTagFor(tested, CHECKED)!.lines.at(-1)).toBe("Works in AgentMux's own test with qwen3-coder:30b (2026-11-02).");
    });

    it("keeps Codex's plain answer and its Responses API line for the card's tooltip and panel", () => {
        const tag = localTagFor(getProviderAccess("codex"), CHECKED)!;
        expect(tag.lines.join(" ")).toContain("Responses API");
        expect(tag.lines.join(" ")).toContain("No verified free OpenAI route");
        expect(plainNoteFor("codex", CHECKED)?.text).toContain("isn't confirmed");
    });

    it("gives nothing for a provider the file doesn't know", () => {
        expect(accessTagsFor("not-a-provider", CHECKED)).toEqual([]);
        expect(plainNoteFor("not-a-provider", CHECKED)).toBeNull();
    });
});

describe("the card filters", () => {
    const cards = [
        { provider: "opencode", installed: true },
        { provider: "dsh", installed: false },
        { provider: "gemini", installed: true },
        { provider: "codex", installed: undefined },
        { provider: "claude", installed: true },
        { provider: "muse", installed: false },
    ];
    const none = new Set<CardFilter>();
    const names = (sel: CardFilter[]) =>
        cards.filter((c) => matchesFilters(c, new Set(sel), CHECKED)).map((c) => c.provider);

    it("shows every card with nothing selected", () => {
        expect(names([])).toHaveLength(cards.length);
    });

    it("narrows: more than one selected keeps only a card that passes them all", () => {
        expect(names(["free"])).toEqual(["opencode", "gemini", "codex", "claude"]);
        expect(names(["free", "local"])).toEqual(["opencode", "codex", "claude"]);
        expect(names(["free", "local", "installed"])).toEqual(["opencode", "claude"]);
    });

    it("counts Installed only for a card the probe found, never one it hasn't answered for", () => {
        expect(names(["installed"])).toEqual(["opencode", "gemini", "claude"]);
    });

    it("gives each chip the count it would leave on top of what is selected", () => {
        expect(filterCounts(cards, none, CHECKED)).toEqual({ free: 4, local: 4, installed: 3 });
        expect(filterCounts(cards, new Set<CardFilter>(["free"]), CHECKED)).toEqual({ free: 4, local: 3, installed: 3 });
    });

    it("has the three chips the spec names", () => {
        expect([...CARD_FILTERS]).toEqual(["free", "local", "installed"]);
    });
});

describe("the free sign-up guide", () => {
    it("is the link, the steps, the limit and the catches for a sign-in provider", () => {
        const g = freeGuideFor("opencode", CHECKED)!;
        expect(g.signupUrl).toBe("https://opencode.ai/auth");
        expect(g.steps.length).toBeGreaterThanOrEqual(2);
        expect(g.lead).toBe("Free models through OpenCode");
        expect(g.checked.text).toBe("checked 2026-10-29");
        expect(g.stale).toBe(false);
    });

    it("says when its claims are stale, and still shows", () => {
        const g = freeGuideFor("copilot", daysAfter("2026-10-29", STALE_DAYS + 1))!;
        expect(g.stale).toBe(true);
        expect(g.checked.text).toBe("Not re-checked since 2026-10-29");
    });

    it("is not offered where the route is a pasted key, for no free route, or for a provider the file doesn't know", () => {
        expect(freeGuideFor("gemini", CHECKED)).toBeNull();
        expect(freeGuideFor("codex", CHECKED)).toBeNull();
        expect(freeGuideFor("claude", CHECKED)).toBeNull();
        expect(freeGuideFor("not-a-provider", CHECKED)).toBeNull();
    });

    it("is offered for exactly the three sign-in providers", () => {
        const offered = PROVIDER_ACCESS.map((a) => a.provider).filter((p) => freeGuideFor(p, CHECKED) !== null);
        expect(offered.sort()).toEqual(["copilot", "grok", "opencode"]);
    });

    it("leads Grok with the subscription, and still says it is free to try without one", () => {
        const now = new Date("2026-12-06T12:00:00Z");
        const g = freeGuideFor("grok", now)!;
        expect(g.titleKey).toBe("account");
        expect(g.lead).toBe("Sign in with your Grok or X account");
        expect(g.limits).toBe(
            "A SuperGrok or X Premium subscription on it is used; without one, Grok Build is free to try with limits."
        );
        expect(g.catches.join(" ")).not.toMatch(/4\.5|aren't published|launch announcement/);
        expect(g.steps.join(" ")).toMatch(/device-code/);
        expect(g.signupUrl).toBe("https://grok.com/pricing");
        expect(g.checked).toEqual({ date: "2026-12-06", state: "fresh", text: "checked 2026-12-06" });
    });
});

describe("free models through a route", () => {
    const now = new Date("2026-12-10T12:00:00Z");

    it("tags an agent type with no free tier of its own, naming the models and that they are not private", () => {
        for (const provider of ["claude", "codex", "pi", "hermes"]) {
            const tag = providerFreeTag(provider, now)!;
            expect(tag.label, provider).toBe("Free");
            expect(tag.lines).toHaveLength(4);
            expect(tag.lines[0]).toBe("Free models through OpenRouter");
            expect(tag.lines[1]).toContain("Nemotron 3 Ultra");
            expect(tag.lines[3]).toContain("Not private");
            expect(accessTagsFor(provider, now)[0].label).toBe("Free");
        }
    });

    it("keeps a sign-in's own tier first, and names the route only when a line is left", () => {
        expect(providerFreeTag("grok", now)!.lines.at(-1)).toContain("OpenRouter");
        expect(providerFreeTag("opencode", now)!.lines).toHaveLength(4);
        expect(providerFreeTag("copilot", now)!.lines.join(" ")).not.toContain("OpenRouter");
    });

    it("gives none to a type no free route serves", () => {
        expect(providerFreeTag("muse", now)).toBeNull();
        expect(providerFreeTag("dsh", now)).toBeNull();
    });

    it("says a pane is on a free model only for a free variant", () => {
        const on = { model: "nvidia/nemotron-3-ultra-550b-a55b:free", label: "Nemotron 3 Ultra (free)", routeLabel: "OpenRouter" };
        expect(onFreeModelTag("claude", on, now)!.lines[0]).toBe("Nemotron 3 Ultra via OpenRouter: no charge, requests are limited.");
        expect(onFreeModelTag("claude", { ...on, model: "z-ai/glm-5.3" }, now)).toBeNull();
        expect(onFreeModelTag("claude", null, now)).toBeNull();
    });
});
