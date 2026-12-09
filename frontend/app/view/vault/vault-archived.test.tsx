// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// "Recently archived": no section while nothing is archived, who archived it and why, Restore, and Delete asked in the
// row with no modal.

import { cleanup, fireEvent, render, screen, waitFor } from "@solidjs/testing-library";
import { createSignal } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import type { ArchivedEntry } from "./vault-store";

const [archived, setArchived] = createSignal<ArchivedEntry[]>([]);
const restoreArchived = vi.fn<(id: string) => Promise<unknown>>();
const deleteEntry = vi.fn<(id: string) => Promise<unknown>>();
vi.mock("./vault-store", () => ({
    vaultArchived: () => archived(),
    restoreArchived: (id: string) => restoreArchived(id),
    deleteEntry: (id: string) => deleteEntry(id),
}));

import { VaultArchived } from "./vault-archived";

const entry = (over: Partial<ArchivedEntry> = {}): ArchivedEntry => ({
    id: "login-old-staging",
    kind: "login",
    label: "Old staging",
    vault_id: "personal",
    archived_at: Date.now() - 120_000,
    removed_at: Date.now() + 30 * 86_400_000,
    by: "builder",
    reason: "dead test login",
    ...over,
});

const show = (over: { vault?: string; filter?: string; narrowing?: boolean; open?: boolean } = {}) =>
    render(() => <VaultArchived vault={over.vault} open={over.open ?? true} onToggle={() => {}} filter={over.filter ?? ""} narrowing={over.narrowing ?? false} soonOnly={false} />);

const section = () => document.querySelector('[data-section="archived"]');

describe("Recently archived", () => {
    beforeEach(() => {
        for (const f of [restoreArchived, deleteEntry]) f.mockReset().mockResolvedValue({});
        setArchived([]);
    });
    afterEach(cleanup);

    it("is not there while nothing is archived", () => {
        show();
        expect(section()).toBeNull();
    });

    it("says who archived an entry and why, as quoted text", () => {
        setArchived([entry()]);
        show();
        expect(section()?.textContent).toContain("Old staging");
        expect(section()?.textContent).toContain("builder");
        expect(document.querySelector(".vault-archived__reason q")?.textContent).toBe("dead test login");
    });

    it("restores an entry", async () => {
        setArchived([entry()]);
        show();
        fireEvent.click(screen.getByRole("button", { name: "Restore Old staging" }));
        await waitFor(() => expect(restoreArchived).toHaveBeenCalledWith("login-old-staging"));
        expect(deleteEntry).not.toHaveBeenCalled();
    });

    it("asks in the row before deleting for good, with no modal", async () => {
        setArchived([entry()]);
        show();
        fireEvent.click(screen.getByRole("button", { name: "Delete Old staging for good" }));
        expect(deleteEntry).not.toHaveBeenCalled();
        expect(document.querySelector(".modal")).toBeNull();
        const row = document.querySelector('[data-archived="login-old-staging"]') as HTMLElement;
        const confirm = [...row.querySelectorAll("button")].find((b) => b.textContent === "Delete") as HTMLButtonElement;
        fireEvent.click(confirm);
        await waitFor(() => expect(deleteEntry).toHaveBeenCalledWith("login-old-staging"));
    });

    it("follows the chosen Vault and the filter", () => {
        setArchived([entry(), entry({ id: "api-key-ci", label: "CI key", vault_id: "fleet", reason: "replaced" })]);
        show({ vault: "fleet" });
        expect(section()?.textContent).toContain("CI key");
        expect(section()?.textContent).not.toContain("Old staging");
        cleanup();
        show({ filter: "nothing like it", narrowing: true });
        expect(section()).toBeNull();
    });
});
