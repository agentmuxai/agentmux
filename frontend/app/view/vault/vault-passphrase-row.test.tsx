// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** The Vault passphrase row: only where the passphrase is the way (Linux), with Change and Forgot it. */

import { cleanup, fireEvent, render, screen, waitFor } from "@solidjs/testing-library";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const vaultConfirmStatus = vi.fn();
const vaultConfirmPassphrase = vi.fn();
vi.mock("@/util/app-api", () => ({ getApi: () => ({ approvals: { vaultConfirmStatus, vaultConfirmPassphrase } }) }));
vi.mock("@/app/store/mps", () => ({ onMuxEvent: () => () => {} }));

import { VaultPassphraseRow } from "./vault-passphrase-row";

describe("the Vault passphrase row", () => {
    beforeEach(() => {
        vaultConfirmStatus.mockReset();
        vaultConfirmPassphrase.mockReset();
    });
    afterEach(cleanup);

    it("shows nothing where the system confirms the person", async () => {
        vaultConfirmStatus.mockResolvedValue({ way: "os" });
        render(() => <VaultPassphraseRow />);
        await waitFor(() => expect(vaultConfirmStatus).toHaveBeenCalled());
        expect(screen.queryByTestId("vault-passphrase")).toBeNull();
    });

    it("says it is not set yet, and which display AgentMux runs under", async () => {
        vaultConfirmStatus.mockResolvedValue({ way: "passphrase", set: false, display: "wayland" });
        render(() => <VaultPassphraseRow />);
        expect((await screen.findByTestId("vault-passphrase")).textContent).toContain("not set");
        expect(screen.getByTestId("vault-passphrase").textContent).toContain("Display: Wayland.");
        expect(screen.queryByRole("button", { name: "Change passphrase" })).toBeNull();
    });

    it("says the login password is ready, and that the passphrase is only the fallback", async () => {
        vaultConfirmStatus.mockResolvedValue({ way: "password", password_service: "login", set: false, display: "x11" });
        render(() => <VaultPassphraseRow />);
        const row = await screen.findByTestId("vault-passphrase");
        expect(row.textContent).toContain('Login password: ready (service "login").');
        expect(row.textContent).toContain("asked only when your login password can't be checked");
    });

    it("says why the login password is not available", async () => {
        vaultConfirmStatus.mockResolvedValue({ way: "passphrase", password_unavailable: "libpam isn't installed on this system", set: true });
        render(() => <VaultPassphraseRow />);
        const row = await screen.findByTestId("vault-passphrase");
        expect(row.textContent).toContain("Login password: not available (libpam isn't installed on this system).");
        expect(row.textContent).toContain("Vault passphrase: set.");
    });

    it("changes the passphrase with the old one, and refuses two that differ", async () => {
        vaultConfirmStatus.mockResolvedValue({ way: "passphrase", set: true, display: "x11" });
        vaultConfirmPassphrase.mockResolvedValue({ confirmed: true });
        render(() => <VaultPassphraseRow />);
        fireEvent.click(await screen.findByRole("button", { name: "Change passphrase" }));
        fireEvent.input(screen.getByLabelText("Current passphrase"), { target: { value: "the old passphrase" } });
        fireEvent.input(screen.getByLabelText("New passphrase"), { target: { value: "a new passphrase" } });
        fireEvent.input(screen.getByLabelText("Repeat the passphrase"), { target: { value: "another one" } });
        fireEvent.click(screen.getByRole("button", { name: "Save" }));
        await screen.findByText("The two passphrases are not the same.");
        expect(vaultConfirmPassphrase).not.toHaveBeenCalled();
        // The first Save has finished (its button is free again) before the next press.
        await waitFor(() => expect(screen.getByRole("button", { name: "Save" })).not.toBeDisabled());
        fireEvent.input(screen.getByLabelText("Repeat the passphrase"), { target: { value: "a new passphrase" } });
        fireEvent.click(screen.getByRole("button", { name: "Save" }));
        await screen.findByText("Passphrase changed.");
        expect(vaultConfirmPassphrase).toHaveBeenCalledWith({ op: "change", old: "the old passphrase", new: "a new passphrase", repeat: "a new passphrase" });
        expect(document.body.innerHTML).not.toContain("a new passphrase");
    });

    it("starts the wait for a forgotten passphrase, and says how long is left", async () => {
        vaultConfirmStatus.mockResolvedValueOnce({ way: "passphrase", set: true });
        vaultConfirmStatus.mockResolvedValue({ way: "passphrase", set: true, forgot_left_secs: 86_400 });
        vaultConfirmPassphrase.mockResolvedValue({ forgot_left_secs: 86_400 });
        render(() => <VaultPassphraseRow />);
        fireEvent.click(await screen.findByRole("button", { name: "Forgot it" }));
        await screen.findByText(/choose a new passphrase in 24 h/);
        expect(vaultConfirmPassphrase).toHaveBeenCalledWith({ op: "forgot" });
        expect(screen.getByRole("button", { name: "I remembered it" })).toBeTruthy();
    });

    it("offers the new passphrase once the wait is over", async () => {
        vaultConfirmStatus.mockResolvedValue({ way: "passphrase", set: true, forgot_left_secs: 0 });
        render(() => <VaultPassphraseRow />);
        fireEvent.click(await screen.findByRole("button", { name: "Choose a new passphrase" }));
        expect(screen.queryByLabelText("Current passphrase")).toBeNull();
        expect(screen.getByLabelText("Repeat the passphrase")).toBeTruthy();
    });
});
