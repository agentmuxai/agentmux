// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The line under an entry's label, by kind (docs/specs/SPEC_VAULT_PANE_READABILITY_COLOUR_ESSENTIALS_AND_INSTANT_DETAILS_2026_12_05.md §4.1).

import { describe, expect, it } from "vitest";

import type { VaultEntryInfo } from "@/types/rpc/VaultEntryInfo";
import { entrySubtitle } from "./vault-subtitle";

const entry = (kind: string, fields: Record<string, string>): VaultEntryInfo => ({
    id: `${kind}-x`,
    kind,
    section: "personal",
    label: "X",
    vault_id: "personal",
    fields,
    tags: [],
    parts_set: [],
    grants: [],
    tail: "1234",
    versions: 0,
    created_at: 0,
    updated_at: 0,
    last_used_at: 0,
});

describe("an entry's subtitle", () => {
    it("is a login's username and the host of its site", () => {
        expect(entrySubtitle(entry("login", { username: "sam", site: "https://accounts.example.com/login?x=1" }))).toBe("sam · accounts.example.com");
        expect(entrySubtitle(entry("login", { site: "https://shop.example.com" }))).toBe("shop.example.com");
    });

    it("is a passkey's user name and the host of its site, as a login's is", () => {
        expect(entrySubtitle(entry("passkey", { username: "pat", site: "https://accounts.example.com/login" }))).toBe("pat · accounts.example.com");
    });

    it("is an API key's service and variable name", () => {
        expect(entrySubtitle(entry("api-key", { service: "Stripe", env_name: "STRIPE_API_KEY" }))).toBe("Stripe · STRIPE_API_KEY");
    });

    it("is a card's brand, owner and expiry as month and year", () => {
        expect(entrySubtitle(entry("card", { brand: "visa", owner: "Alex Doe", expires: "2027-04-30" }))).toBe("Visa · Alex Doe · exp 04/27");
        expect(entrySubtitle(entry("card", { brand: "amex" }))).toBe("American Express");
    });

    it("is a bank account's bank and owner", () => {
        expect(entrySubtitle(entry("bank-account", { bank: "First Example Bank", owner: "Alex Doe" }))).toBe("First Example Bank · Alex Doe");
    });

    it("is an identity number's owner and the kind's name, an ID's owner and issuer, a note's kind", () => {
        expect(entrySubtitle(entry("ssn", { owner: "Alex Doe" }))).toBe("Alex Doe · Social Security number");
        expect(entrySubtitle(entry("passport", { owner: "Alex Doe", issuer: "Country" }))).toBe("Alex Doe · Country");
        expect(entrySubtitle(entry("note", {}))).toBe("Secret note");
    });

    it("falls back when a kind has no line, or its fields give none", () => {
        expect(entrySubtitle(entry("login", {}), "linked to a place")).toBe("linked to a place");
        expect(entrySubtitle(entry("something-new", {}), "plain details")).toBe("plain details");
    });

    it("never holds the masked tail or a part of a value", () => {
        for (const kind of ["login", "api-key", "card", "bank-account", "ssn", "passport", "note"]) {
            expect(entrySubtitle(entry(kind, { owner: "Alex" }))).not.toContain("1234");
        }
    });
});
