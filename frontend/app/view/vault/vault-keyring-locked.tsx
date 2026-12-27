// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The strip shown while the keyring that holds the Vault key is locked (Linux). Unlock is what opens the system's
 * dialog. Before the key has been read the Vault's entries can't be opened; after it they can, but nothing kept in the
 * keyring itself can be read or saved. A lock or an unlock by another program sends no event, so the state is looked at
 * again while the strip's pane is shown.
 */

import { createEffect, createMemo, createSignal, on, onCleanup, Show, type JSX } from "solid-js";

import { Button } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import { unlockMuxBusKeyring } from "@/app/view/accounts/muxbus-keyring-unlock";
import { loadVaultKeyring, refreshVault, vaultReadMemo, type VaultKeyringState } from "./vault-store";

const LOOK_AGAIN_LOCKED_MS = 3000;
const LOOK_AGAIN_UNLOCKED_MS = 10_000;

export function VaultKeyringLocked(props: { shown: boolean }): JSX.Element {
    const [state, setState] = createSignal<VaultKeyringState>({ keyring_locked: false });
    const locked = () => state().keyring_locked;
    const [error, setError] = createSignal("");
    // Read again when it is shown; where the keyring can't lock, not for a tab switched away and back with nothing
    // changed (as the other sections do). A look that fails leaves what was last seen.
    const readMemo = vaultReadMemo();
    const look = () =>
        loadVaultKeyring().then(
            (r) => {
                const opened = locked() && !r.keyring_locked;
                setState(r);
                // The list was read without the key: read it again, so the entries' details come back.
                if (opened) void refreshVault();
            },
            () => readMemo.failed()
        );
    createEffect(
        on(
            () => props.shown,
            (shown) => {
                if (!shown || (readMemo.fresh() && !state().can_lock)) return;
                readMemo.start();
                void look();
            }
        )
    );
    const every = createMemo(() => (locked() ? LOOK_AGAIN_LOCKED_MS : state().can_lock ? LOOK_AGAIN_UNLOCKED_MS : 0));
    createEffect(() => {
        if (!props.shown || !every()) return;
        const timer = setInterval(() => void look(), every());
        onCleanup(() => clearInterval(timer));
    });
    const unlock = () => {
        setError("");
        return unlockMuxBusKeyring().catch((e) => setError(String(e?.message ?? e)));
    };
    return (
        <Show when={locked()}>
            <section class="vault-changes" data-tone="info">
                <div class="vault-changes__bar" role="status">
                    <span class="vault-changes__group" data-tone="needs">
                        {t(state().vault_opens ? "vault.keyringLockedOpen" : "vault.keyringLocked")}
                    </span>
                    <Button density="compact" data-operator-only="Only the person at this computer unlocks the keyring." onClick={unlock}>
                        {t("muxbusDelivery.unlock")}
                    </Button>
                </div>
                <Show when={error()}>
                    <div class="warden-manager-error" role="alert">
                        {error()}
                    </div>
                </Show>
            </section>
        </Show>
    );
}
