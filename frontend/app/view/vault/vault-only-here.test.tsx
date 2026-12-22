// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** Entries only this computer still has after it was away: each is listed with Keep and Delete, and Delete asks first
 *  (docs/specs/SPEC_VAULT_SYNC_WITH_CONSENT_2026_11_21.md section 5). */

import { cleanup, fireEvent, render, screen, waitFor } from "@solidjs/testing-library";
import { createSignal } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import type { VaultInfo } from "@/types/rpc/VaultInfo";

const [vaults, setVaults] = createSignal<VaultInfo[]>([]);
const answerOnlyHere = vi.fn<(id: string, entry: string, keep: boolean) => Promise<unknown>>();
vi.mock("./vault-store", () => ({
    vaultList: () => vaults(),
    answerOnlyHere: (id: string, entry: string, keep: boolean) => answerOnlyHere(id, entry, keep),
}));

import { VaultOnlyHereCards } from "./vault-only-here";

const back: VaultInfo = {
    id: "vault-r",
    name: "Work (from maple-laptop)",
    agents: { mode: "all" },
    entries: 2,
    label: "Work (from maple-laptop)",
    sharing: {
        tier: "lan",
        role: "replica",
        from: "maple-laptop",
        joins: [],
        machines: [],
        removed: false,
        rejoining: false,
        only_here: [{ id: "entry-1", label: "Invoice provider key", kind: "api-key" }],
    },
};

beforeEach(() => {
    answerOnlyHere.mockReset().mockResolvedValue({});
    setVaults([back]);
});
afterEach(cleanup);

describe("entries only this computer still has", () => {
    it("are listed by name under their Vault, and Keep answers for that entry", async () => {
        render(() => <VaultOnlyHereCards />);
        expect(screen.getByText("Only on this computer: Work")).toBeTruthy();
        expect(screen.getByText("Invoice provider key")).toBeTruthy();
        fireEvent.click(screen.getByRole("button", { name: "Keep" }));
        await waitFor(() => expect(answerOnlyHere).toHaveBeenCalledWith("vault-r", "entry-1", true));
    });

    it("are deleted only after the question in the row is answered", async () => {
        render(() => <VaultOnlyHereCards />);
        fireEvent.click(screen.getByRole("button", { name: "Delete" }));
        expect(screen.getByText("Delete Invoice provider key?")).toBeTruthy();
        expect(answerOnlyHere).not.toHaveBeenCalled();
        const buttons = screen.getAllByRole("button", { name: "Delete" });
        fireEvent.click(buttons[buttons.length - 1]);
        await waitFor(() => expect(answerOnlyHere).toHaveBeenCalledWith("vault-r", "entry-1", false));
    });

    it("show a refusal the host gives, and there is no card when nothing waits", async () => {
        answerOnlyHere.mockRejectedValue(new Error("the Vault cannot be written yet: try again after it has synced"));
        render(() => <VaultOnlyHereCards />);
        fireEvent.click(screen.getByRole("button", { name: "Keep" }));
        await waitFor(() => expect(screen.getByRole("alert").textContent).toContain("cannot be written yet"));
        setVaults([{ ...back, sharing: { ...back.sharing!, only_here: undefined } }]);
        expect(screen.queryByText(/Only on this computer/)).toBeNull();
    });
});
