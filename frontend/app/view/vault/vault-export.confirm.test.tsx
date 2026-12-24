// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** The unencrypted export where the system has no prompt of its own (Linux): the export panel asks "Confirm it's you"
 *  and writes only after the host has taken the answer. */

import { cleanup, fireEvent, render, screen, waitFor, within } from "@solidjs/testing-library";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import type { VaultEntryInfo } from "@/types/rpc/VaultEntryInfo";

vi.mock("@/app/store/mps", () => ({ onMuxEvent: () => () => {} }));

const ENTRY: VaultEntryInfo = {
    id: "api-key-stripe",
    kind: "api-key",
    section: "api-keys",
    label: "Stripe",
    vault_id: "personal",
    fields: {},
    tags: [],
    parts_set: ["value"],
    tail: "6789",
    versions: 0,
    created_at: 1,
    updated_at: 1,
    last_used_at: 0,
    grants: [],
};
const PLACE = { pick_id: "place-1", file_name: "agentmux-test.csv", folder: "/home/a/Documents", synced_folder: null };

const vault = vi.fn(async (op: string): Promise<unknown> =>
    op === "list" ? { entries: [ENTRY], vaults: [], problem: null, requests: [], backend: "keychain" } : {}
);
const vaultExport = vi.fn();
const vaultConfirmBegin = vi.fn();
const vaultConfirmAnswer = vi.fn();
vi.mock("@/util/app-api", () => ({
    getApi: () => ({ approvals: { vault, vaultExport, vaultConfirmBegin, vaultConfirmAnswer } }),
}));

import { PLAIN_CONFIRM_WORD, VaultExportDialog } from "./vault-export";
import { refreshVault } from "./vault-store";

const btn = (name: string | RegExp) => screen.getByRole("button", { name });
const exportButton = () => btn(/Export unencrypted/);
/** The calls that ask srv for the file, as against choosing a place for it or forgetting one. */
const writes = () => vaultExport.mock.calls.map((c) => c[0]).filter((a) => a.confirmed);

/** Opens the dialog, chooses a CSV's place and types the word. */
async function readyToExport() {
    render(() => <VaultExportDialog onClose={() => {}} />);
    await screen.findByRole("dialog");
    vaultExport.mockResolvedValueOnce(PLACE);
    fireEvent.click(within(screen.getByRole("radiogroup", { name: "File format" })).getByRole("radio", { name: /CSV, unencrypted/ }));
    fireEvent.click(btn(/Choose where to save/));
    await screen.findByRole("group", { name: "Where it will be saved" });
    fireEvent.input(screen.getByLabelText(/to confirm/), { target: { value: PLAIN_CONFIRM_WORD } });
}

beforeEach(async () => {
    vault.mockClear();
    vaultExport.mockReset();
    vaultExport.mockResolvedValue({ count: 1, file_name: PLACE.file_name });
    vaultConfirmBegin.mockReset();
    vaultConfirmAnswer.mockReset();
    await refreshVault();
});
afterEach(cleanup);

describe("an unencrypted export where the panel asks", () => {
    it("asks inside the export panel, and writes only once the answer is right", async () => {
        vaultConfirmBegin.mockResolvedValue({ way: "password", confirmed: false });
        vaultConfirmAnswer.mockResolvedValueOnce({ confirmed: false, wrong: true, free: 1 });
        await readyToExport();
        fireEvent.click(exportButton());
        const password = await screen.findByLabelText("Login password");
        expect(screen.getByRole("group", { name: "Where it will be saved" })).toContainElement(password);
        expect(document.body.textContent).toContain("export every secret you chose, unencrypted");
        expect(vaultConfirmBegin).toHaveBeenCalledWith(expect.objectContaining({ id: "", part: "", action: "exported" }));
        expect(writes()).toHaveLength(0);
        expect(exportButton()).toBeDisabled();

        fireEvent.input(password, { target: { value: "not it" } });
        fireEvent.click(btn("Confirm"));
        await screen.findByRole("alert");
        expect(writes()).toHaveLength(0);

        vaultConfirmAnswer.mockResolvedValueOnce({ confirmed: true });
        fireEvent.input(password, { target: { value: "made-up" } });
        fireEvent.click(btn("Confirm"));
        await waitFor(() => expect(writes()).toEqual([expect.objectContaining({ format: "csv", pick_id: PLACE.pick_id })]));
        expect(vaultConfirmAnswer).toHaveBeenLastCalledWith(expect.objectContaining({ id: "", part: "", action: "exported", passphrase: "made-up" }));
        await screen.findByRole("status");
    });

    it("writes at once when the desktop's own prompt confirmed", async () => {
        vaultConfirmBegin.mockResolvedValue({ way: "polkit", confirmed: true });
        await readyToExport();
        fireEvent.click(exportButton());
        await waitFor(() => expect(writes()).toHaveLength(1));
        expect(screen.queryByText("Confirm it's you")).toBeNull();
    });

    it("writes nothing when the desktop's prompt is dismissed, and says nothing went wrong", async () => {
        vaultConfirmBegin.mockRejectedValue(new Error("cancelled"));
        await readyToExport();
        fireEvent.click(exportButton());
        await waitFor(() => expect(exportButton()).not.toBeDisabled());
        expect(writes()).toHaveLength(0);
        expect(screen.queryByRole("alert")).toBeNull();
    });

    it("writes nothing when the panel is cancelled, and asks again on the next press", async () => {
        vaultConfirmBegin.mockResolvedValue({ way: "passphrase", confirmed: false, set: true });
        await readyToExport();
        fireEvent.click(exportButton());
        await screen.findByLabelText("Vault passphrase");
        fireEvent.click(within(screen.getByRole("group", { name: "Where it will be saved" })).getByRole("button", { name: "Cancel" }));
        expect(screen.queryByLabelText("Vault passphrase")).toBeNull();
        expect(writes()).toHaveLength(0);
        await waitFor(() => expect(exportButton()).not.toHaveAttribute("aria-busy"));
        fireEvent.click(exportButton());
        await screen.findByLabelText("Vault passphrase");
    });

    it.each(["Cancel", "Escape"])("gives focus back to the export button when the panel is left by %s", async (how) => {
        vaultConfirmBegin.mockResolvedValue({ way: "passphrase", confirmed: false, set: true });
        await readyToExport();
        fireEvent.click(exportButton());
        const field = await screen.findByLabelText("Vault passphrase");
        // The press that asked has settled, as it has long since when a person leaves the panel.
        await waitFor(() => expect(exportButton()).not.toHaveAttribute("aria-busy"));
        if (how === "Escape") fireEvent.keyDown(field, { key: "Escape" });
        else fireEvent.click(within(screen.getByRole("group", { name: "Where it will be saved" })).getByRole("button", { name: "Cancel" }));
        expect(screen.queryByLabelText("Vault passphrase")).toBeNull();
        expect(document.activeElement).toBe(exportButton());
    });

    // Enter sends the answer while Cancel can still be pressed, so the host's yes can arrive after the panel is gone.
    it("writes nothing when the panel is cancelled while the answer is being checked", async () => {
        vaultConfirmBegin.mockResolvedValue({ way: "password", confirmed: false });
        let reply!: (r: unknown) => void;
        vaultConfirmAnswer.mockReturnValue(new Promise((r) => (reply = r)));
        await readyToExport();
        fireEvent.click(exportButton());
        const password = await screen.findByLabelText("Login password");
        fireEvent.input(password, { target: { value: "made-up" } });
        fireEvent.keyDown(password, { key: "Enter" });
        await waitFor(() => expect(vaultConfirmAnswer).toHaveBeenCalled());
        fireEvent.click(within(screen.getByRole("group", { name: "Where it will be saved" })).getByRole("button", { name: "Cancel" }));
        expect(screen.queryByLabelText("Login password")).toBeNull();

        reply({ confirmed: true });
        await new Promise((r) => setTimeout(r, 0));
        expect(writes()).toHaveLength(0);
    });

    it("goes straight on where the system asks as it writes", async () => {
        vaultConfirmBegin.mockResolvedValue({ way: "os", confirmed: false });
        await readyToExport();
        fireEvent.click(exportButton());
        await waitFor(() => expect(writes()).toHaveLength(1));
    });
});
