// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** The Vault's strip while the keyring that holds its key is locked (Linux). */

import { cleanup, fireEvent, render, screen } from "@solidjs/testing-library";
import { createSignal } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const load = vi.hoisted(() => vi.fn(async () => ({ keyring_locked: true })));
const unlock = vi.hoisted(() => vi.fn(async () => ({ asked: true })));
vi.mock("./vault-store", async (original) => ({
    ...(await original<Record<string, unknown>>()),
    loadVaultKeyring: load,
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
        load.mockImplementation(async () => ({ keyring_locked: true }));
        vi.useRealTimers();
    });

    it("says the keyring is locked and offers Unlock", async () => {
        render(() => <VaultKeyringLocked shown={true} />);
        await settle();
        expect(screen.queryByText(t("vault.keyringLocked"))).not.toBeNull();
        expect(unlock).not.toHaveBeenCalled();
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

    it("shows nothing and asks nothing while the pane is hidden", async () => {
        render(() => <VaultKeyringLocked shown={false} />);
        await vi.advanceTimersByTimeAsync(10_000);
        expect(load).not.toHaveBeenCalled();
        expect(button()).toBeNull();
    });
});
