// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** The Vault's strip while the keyring that holds its key is locked (Linux). */

import { cleanup, fireEvent, render, screen } from "@solidjs/testing-library";
import { createSignal } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

type State = { keyring_locked: boolean; vault_opens?: boolean; can_lock?: boolean };
const load = vi.hoisted(() => vi.fn(async (): Promise<State> => ({ keyring_locked: true })));
const unlock = vi.hoisted(() => vi.fn(async () => ({ asked: true })));
const refresh = vi.hoisted(() => vi.fn(async () => {}));
vi.mock("./vault-store", async (original) => ({
    ...(await original<Record<string, unknown>>()),
    loadVaultKeyring: load,
    refreshVault: refresh,
}));
vi.mock("@/app/view/accounts/muxbus-keyring-unlock", () => ({ unlockMuxBusKeyring: unlock }));

import { t } from "@/app/i18n/i18n";
import { VaultKeyringLocked } from "./vault-keyring-locked";

const button = () => screen.queryByRole("button", { name: t("muxbusDelivery.unlock") });
const settle = () => vi.advanceTimersByTimeAsync(0);

describe("the Vault's locked keyring strip", () => {
    beforeEach(() => vi.useFakeTimers());
    afterEach(() => {
        cleanup();
        load.mockClear();
        unlock.mockClear();
        refresh.mockClear();
        load.mockImplementation(async () => ({ keyring_locked: true }));
        vi.useRealTimers();
    });

    it("says the keyring is locked and offers Unlock", async () => {
        render(() => <VaultKeyringLocked shown={true} />);
        await settle();
        expect(screen.queryByText(t("vault.keyringLocked"))).not.toBeNull();
        expect(unlock).not.toHaveBeenCalled();
        expect(button()!.closest("[data-operator-only]")).not.toBeNull();
        fireEvent.click(button()!);
        expect(unlock).toHaveBeenCalledTimes(1);
    });

    it("goes away once the keyring is unlocked, by AgentMux or another program", async () => {
        render(() => <VaultKeyringLocked shown={true} />);
        await settle();
        load.mockImplementation(async () => ({ keyring_locked: false }));
        await vi.advanceTimersByTimeAsync(3000);
        expect(button()).toBeNull();
        load.mockClear();
        await vi.advanceTimersByTimeAsync(30_000);
        expect(load).not.toHaveBeenCalled();
    });

    it("reads the list again once unlocked, so the entries come back", async () => {
        render(() => <VaultKeyringLocked shown={true} />);
        await settle();
        expect(refresh).not.toHaveBeenCalled();
        load.mockImplementation(async () => ({ keyring_locked: false }));
        await vi.advanceTimersByTimeAsync(3000);
        expect(refresh).toHaveBeenCalledTimes(1);
        await vi.advanceTimersByTimeAsync(30_000);
        expect(refresh).toHaveBeenCalledTimes(1);
    });

    it("leaves the list alone when the keyring was never locked", async () => {
        load.mockImplementation(async () => ({ keyring_locked: false }));
        render(() => <VaultKeyringLocked shown={true} />);
        await settle();
        expect(refresh).not.toHaveBeenCalled();
    });

    it("isn't looked at again for a tab switched away and back", async () => {
        load.mockImplementation(async () => ({ keyring_locked: false }));
        const [shown, setShown] = createSignal(true);
        render(() => <VaultKeyringLocked shown={shown()} />);
        await settle();
        setShown(false);
        setShown(true);
        await settle();
        expect(load).toHaveBeenCalledTimes(1);
    });

    it("says the Vault still opens when its key is already read, until another program unlocks", async () => {
        load.mockImplementation(async () => ({ keyring_locked: true, vault_opens: true, can_lock: true }));
        render(() => <VaultKeyringLocked shown={true} />);
        await settle();
        expect(screen.queryByText(t("vault.keyringLockedOpen"))).not.toBeNull();
        expect(screen.queryByText(t("vault.keyringLocked"))).toBeNull();
        expect(button()).not.toBeNull();
        load.mockImplementation(async () => ({ keyring_locked: false, vault_opens: true, can_lock: true }));
        await vi.advanceTimersByTimeAsync(3000);
        expect(button()).toBeNull();
        expect(screen.queryByText(t("vault.keyringLockedOpen"))).toBeNull();
    });

    it("appears when the keyring locks while the pane is shown", async () => {
        load.mockImplementation(async () => ({ keyring_locked: false, vault_opens: true, can_lock: true }));
        render(() => <VaultKeyringLocked shown={true} />);
        await settle();
        expect(button()).toBeNull();
        load.mockImplementation(async () => ({ keyring_locked: true, vault_opens: true, can_lock: true }));
        await vi.advanceTimersByTimeAsync(10_000);
        expect(button()).not.toBeNull();
        expect(unlock).not.toHaveBeenCalled();
    });

    it("looks again on switching back where the keyring can lock, and not while hidden", async () => {
        load.mockImplementation(async () => ({ keyring_locked: false, vault_opens: true, can_lock: true }));
        const [shown, setShown] = createSignal(true);
        render(() => <VaultKeyringLocked shown={shown()} />);
        await settle();
        setShown(false);
        load.mockImplementation(async () => ({ keyring_locked: true, vault_opens: true, can_lock: true }));
        setShown(true);
        await settle();
        expect(button()).not.toBeNull();
        setShown(false);
        load.mockClear();
        await vi.advanceTimersByTimeAsync(60_000);
        expect(load).not.toHaveBeenCalled();
    });

    it("isn't polled where the keyring can't lock", async () => {
        load.mockImplementation(async () => ({ keyring_locked: false, vault_opens: true, can_lock: false }));
        render(() => <VaultKeyringLocked shown={true} />);
        await settle();
        await vi.advanceTimersByTimeAsync(60_000);
        expect(load).toHaveBeenCalledTimes(1);
    });

    it("shows nothing and asks nothing while the pane is hidden", async () => {
        render(() => <VaultKeyringLocked shown={false} />);
        await vi.advanceTimersByTimeAsync(10_000);
        expect(load).not.toHaveBeenCalled();
        expect(button()).toBeNull();
    });
});
