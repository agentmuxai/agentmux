// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The pills on an entry's row: each status as an icon and a word, in the spec's order, two on the row and "+N" for the rest
// (docs/specs/SPEC_VAULT_PANE_READABILITY_COLOUR_ESSENTIALS_AND_INSTANT_DETAILS_2026_12_05.md §4.1).

import { cleanup, render } from "@solidjs/testing-library";
import { createSignal } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import type { AgentChange } from "@/types/rpc/AgentChange";
import type { VaultEntryInfo } from "@/types/rpc/VaultEntryInfo";

const [changes, setChanges] = createSignal<AgentChange[]>([]);
vi.mock("./vault-store", () => ({ vaultChanges: () => changes() }));

import { CodeMark, expiryPill, PILLS_SHOWN, StatusPills, statusPills, unusedPill } from "./vault-status-pills";

const NOW = new Date(2026, 11, 5, 12).getTime();
const DAY = 86_400_000;
const on = (days: number) => {
    const d = new Date(NOW + days * DAY);
    return `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, "0")}-${String(d.getDate()).padStart(2, "0")}`;
};

const entry = (over: Partial<VaultEntryInfo> = {}): VaultEntryInfo => ({
    id: "api-key-mail",
    kind: "api-key",
    section: "api-keys",
    label: "Mail key",
    vault_id: "personal",
    fields: {},
    tags: [],
    parts_set: ["value"],
    grants: [],
    tail: "9f3a",
    versions: 0,
    created_at: NOW - 3 * DAY,
    updated_at: NOW - 3 * DAY,
    last_used_at: NOW - DAY,
    ...over,
});
const proposal: AgentChange = {
    seq: 3,
    at: NOW,
    agent: "builder",
    entry_id: "api-key-mail",
    entry_label: "Mail key",
    kind: "proposal",
    action: "proposed a change",
    target: "field site",
    reason: "",
    seen: false,
    undo: "",
    replaces_yours: false,
    proposal: { field: "site", at: NOW, value: "https://b.example", current: "https://a.example", pane: "" },
};
const added: AgentChange = { ...proposal, seq: 1, kind: "added", action: "imported", undo: "remove", proposal: undefined };

describe("an entry's expiry as a pill", () => {
    const at = (days: number) => expiryPill(on(days), new Date(NOW));

    it("is an error once past, a warning within 14 days, quiet to 30, and nothing after", () => {
        expect(at(-1)).toMatchObject({ key: "expired", tone: "error", text: "Expired" });
        expect(at(0)).toMatchObject({ key: "expiring", tone: "warn", text: "Expires today" });
        expect(at(1)).toMatchObject({ tone: "warn", text: "Expires tomorrow" });
        expect(at(14)).toMatchObject({ tone: "warn", text: "Expires in 14 days" });
        expect(at(15)).toMatchObject({ key: "expiring-soon", tone: "neutral", text: "Expires in 15 days" });
        expect(at(30)).toMatchObject({ tone: "neutral" });
        expect(at(31)).toBeNull();
        expect(expiryPill(undefined, new Date(NOW))).toBeNull();
    });

    it("always has an icon and words, never colour alone", () => {
        for (const d of [-5, 0, 3, 20]) {
            const p = at(d)!;
            expect(p.icon).not.toBe("");
            expect(p.text).not.toBe("");
        }
    });
});

describe("unused", () => {
    it("is an entry never used and over 30 days old, or last used over 90 days ago", () => {
        expect(unusedPill({ created_at: NOW - 31 * DAY, last_used_at: 0 }, NOW)).toMatchObject({ key: "unused", text: "Unused" });
        expect(unusedPill({ created_at: NOW - 29 * DAY, last_used_at: 0 }, NOW)).toBeNull();
        expect(unusedPill({ created_at: NOW - 400 * DAY, last_used_at: NOW - 91 * DAY }, NOW)).toMatchObject({ key: "unused" });
        expect(unusedPill({ created_at: NOW - 400 * DAY, last_used_at: NOW - 89 * DAY }, NOW)).toBeNull();
    });
});

describe("an entry's pills", () => {
    it("come in the spec's order: proposal, expiry, new or changed, machine copy, unused, Default", () => {
        const e = entry({
            kind: "card",
            fields: { expires: on(-2), default: "yes" },
            created_at: NOW - 90 * DAY,
            last_used_at: 0,
            source_checked: { at: NOW, outcome: "different" },
        });
        expect(statusPills(e, [proposal, added], NOW).map((p) => p.key)).toEqual(["proposal", "expired", "agent", "copy-differs", "unused", "default"]);
    });

    it("are none for an entry with nothing to say", () => {
        expect(statusPills(entry(), [], NOW)).toEqual([]);
    });

    it("say a machine copy differs only when it does", () => {
        const same = entry({ source_checked: { at: NOW, outcome: "same" } });
        expect(statusPills(same, [], NOW)).toEqual([]);
    });
});

describe("the pills on a row", () => {
    // StatusPills reads the real clock: freeze it at NOW so "Expires in 3 days" holds on any day the suite runs.
    beforeEach(() => {
        vi.useFakeTimers({ toFake: ["Date"] });
        vi.setSystemTime(NOW);
    });

    afterEach(() => {
        vi.useRealTimers();
        cleanup();
        setChanges([]);
    });

    it("show two, and the others as +N whose tooltip says what they are", () => {
        setChanges([proposal]);
        // Made long ago and never used, so it is unused too: three pills in all.
        const e = entry({ fields: { expires: on(3) }, created_at: Date.now() - 90 * DAY, last_used_at: 0 });
        const { container } = render(() => <StatusPills entry={e} />);
        const pills = [...container.querySelectorAll<HTMLElement>(".vault-status-pill")];
        expect(pills.length).toBe(PILLS_SHOWN + 1);
        expect(pills[0].textContent).toContain("Proposal waiting");
        expect(pills[1].textContent).toContain("Expires in");
        expect(pills[2].textContent).toContain("+1");
        expect(pills[2].getAttribute("title")).toBe("Unused");
        // Each pill shown has an icon and its words as text, so it reads without the colour.
        expect(pills.slice(0, 2).every((p) => p.querySelector("i") && (p.textContent ?? "").trim().length > 0)).toBe(true);
    });

    it("draw nothing for an entry with no status", () => {
        const { container } = render(() => <StatusPills entry={entry({ created_at: Date.now(), last_used_at: Date.now() })} />);
        expect(container.querySelector(".vault-status-pills")).toBeNull();
    });
});


describe("the code mark", () => {
    afterEach(cleanup);

    it("marks a login that holds a one-time code key, beside the pills and not among them", () => {
        const login = entry({ kind: "login", section: "logins", parts_set: ["password", "totp"] });
        const { container } = render(() => <CodeMark entry={login} />);
        expect(container.querySelector(".vault-status-pill--code")?.textContent).toContain("Code");
        expect(statusPills(login, [], NOW).some((p) => p.key === "code")).toBe(false);
    });

    it("marks no other entry", () => {
        for (const e of [entry({ kind: "login", section: "logins", parts_set: ["password"] }), entry({ parts_set: ["value", "totp"] })]) {
            const { container } = render(() => <CodeMark entry={e} />);
            expect(container.querySelector(".vault-status-pill--code")).toBeNull();
            cleanup();
        }
    });
});
