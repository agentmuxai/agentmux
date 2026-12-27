// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The strip shown while the keyring that holds the Vault key is locked (Linux): the entries can't be opened until it is
 * unlocked, and Unlock is what opens the system's dialog. An unlock by another program sends no event, so the state is
 * looked at again while it is locked.
 */

import { createEffect, createSignal, on, onCleanup, Show, type JSX } from "solid-js";

import { Button } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import { unlockMuxBusKeyring } from "@/app/view/accounts/muxbus-keyring-unlock";
import { loadVaultKeyring, refreshVault, vaultReadMemo } from "./vault-store";

const LOOK_AGAIN_MS = 3000;

export function VaultKeyringLocked(props: { shown: boolean }): JSX.Element {
    const [locked, setLocked] = createSignal(false);
    const [error, setError] = createSignal("");
    // Read again when it is shown, but not for a tab switched away and back with nothing changed (as the other
    // sections do). A look that fails leaves what was last seen.
    const readMemo = vaultReadMemo();
    const look = () =>
        loadVaultKeyring().then(
            (r) => {
                const opened = locked() && !r.keyring_locked;
                setLocked(r.keyring_locked);
                // The list was read without the key: read it again, so the entries' details come back.
                if (opened) void refreshVault();
            },
            () => readMemo.failed()
        );
    createEffect(
        on(
            () => props.shown,
            (shown) => {
                if (!shown || readMemo.fresh()) return;
                readMemo.start();
                void look();
            }
        )
    );
    createEffect(() => {
        if (!props.shown || !locked()) return;
        const timer = setInterval(() => void look(), LOOK_AGAIN_MS);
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
                        {t("vault.keyringLocked")}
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
