// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// "To review": no section while nothing is worth a look, a chip per kind with its count, a row that opens its entry, duplicates
// as one row of their entries, and a list narrowed to one Vault leaves out the other Vaults' entries.

import { cleanup, fireEvent, render, screen, waitFor } from "@solidjs/testing-library";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import type { AgentChange } from "@/types/rpc/AgentChange";
import type { VaultReviewData } from "./vault-store";

const loadReview = vi.fn<() => Promise<VaultReviewData>>();
let entries: { id: string; vault_id: string }[] = [];
let changes: AgentChange[] = [];
vi.mock("./vault-store", () => ({
    loadReview: () => loadReview(),
    vaultChangedMs: () => 0,
    vaultChanges: () => changes,
    vaultEntries: () => entries,
}));

import { reviewRows, VaultReview } from "./vault-review";

const group = (...labels: string[]) => ({ count: labels.length, entries: labels.map((l) => ({ id: `id-${l}`, label: l })) });
const none = { count: 0, entries: [] };
const data = (over: Partial<VaultReviewData> = {}): VaultReviewData => ({
    expired: none,
    refused: none,
    no_site: none,
    unused: none,
    never_used: none,
    proposals: none,
    duplicates: { count: 0, groups: [] },
    agent_changes: { count: 0, seqs: [] },
    ...over,
});

const show = (over: { vault?: string; narrowing?: boolean; onShowEntry?: (id: string) => void } = {}) =>
    render(() => <VaultReview vault={over.vault} open={true} onToggle={() => {}} narrowing={over.narrowing ?? false} onShowEntry={over.onShowEntry ?? (() => {})} />);

const section = () => document.querySelector('[data-section="review"]');

describe("To review", () => {
    beforeEach(() => {
        loadReview.mockReset();
        entries = [
            { id: "id-Old key", vault_id: "personal" },
            { id: "id-Work key", vault_id: "work" },
        ];
        changes = [];
    });
    afterEach(cleanup);

    it("is not there while nothing is worth a look", async () => {
        loadReview.mockResolvedValue(data());
        show();
        await waitFor(() => expect(loadReview).toHaveBeenCalled());
        expect(section()).toBeNull();
    });

    it("has a chip per kind with its count, and a row that opens its entry", async () => {
        loadReview.mockResolvedValue(data({ expired: group("Old key"), refused: group("Pulp") }));
        const opened: string[] = [];
        show({ onShowEntry: (id) => opened.push(id) });
        await waitFor(() => expect(section()).not.toBeNull());
        expect(screen.getByRole("button", { name: /Past their date 1/ })).toBeTruthy();
        expect(screen.getByRole("button", { name: /Refused by the site 1/ })).toBeTruthy();
        fireEvent.click(screen.getByRole("button", { name: "Open Old key" }));
        expect(opened).toEqual(["id-Old key"]);
    });

    it("shows one kind when its chip is pressed and all again on All", async () => {
        loadReview.mockResolvedValue(data({ expired: group("Old key"), refused: group("Pulp") }));
        show();
        await waitFor(() => expect(section()).not.toBeNull());
        fireEvent.click(screen.getByRole("button", { name: /Refused by the site 1/ }));
        expect(document.querySelector('[data-review="expired"]')).toBeNull();
        expect(document.querySelector('[data-review="refused"]')).not.toBeNull();
        fireEvent.click(screen.getByRole("button", { name: "All" }));
        expect(document.querySelector('[data-review="expired"]')).not.toBeNull();
    });

    it("is left out while the list is narrowed", async () => {
        loadReview.mockResolvedValue(data({ expired: group("Old key") }));
        show({ narrowing: true });
        await waitFor(() => expect(loadReview).toHaveBeenCalled());
        expect(section()).toBeNull();
    });

    it("names only the entries of the Vault the list is narrowed to", () => {
        const rows = reviewRows(data({ expired: group("Old key", "Work key") }), (id) => id === "id-Old key");
        expect(rows.expired.map((r) => r[0].label)).toEqual(["Old key"]);
    });

    it("shows a duplicate group as one row of its entries, and drops a group a narrowed Vault leaves with one", () => {
        const dup = { count: 2, groups: [[{ id: "a", label: "One" }, { id: "b", label: "Two" }], [{ id: "c", label: "Three" }, { id: "d", label: "Four" }]] };
        const rows = reviewRows(data({ duplicates: dup }), (id) => id !== "d");
        expect(rows.duplicates.map((g) => g.map((i) => i.label))).toEqual([["One", "Two"]]);
    });

    it("says how many changes by agents are unseen, pointing to the strip", async () => {
        changes = [
            { entry_id: "id-Old key", kind: "new value" },
            { entry_id: "id-Old key", kind: "changed details" },
            { entry_id: "id-Work key", kind: "new value" },
        ] as AgentChange[];
        loadReview.mockResolvedValue(data({ expired: group("Old key") }));
        show();
        await waitFor(() => expect(section()).not.toBeNull());
        expect(section()?.textContent).toContain("Agents changed 3 entries");
    });

    it("counts only changes belonging to the narrowed Vault", async () => {
        changes = [
            { entry_id: "id-Old key", kind: "new value" },
            { entry_id: "id-Work key", kind: "new value" },
        ] as AgentChange[];
        loadReview.mockResolvedValue(data());
        show({ vault: "personal" });
        await waitFor(() => expect(section()).not.toBeNull());
        expect(section()?.textContent).toContain("Agents changed 1 entries");
        expect(section()?.textContent).not.toContain("All");
    });
});
