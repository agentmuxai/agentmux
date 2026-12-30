// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Shown with the MuxBus status while the keyring that holds the sign-in is locked (Linux): Unlock, the one thing that
 * may open the system's unlock dialog. `muxbus:status` says when it is unlocked.
 */

import { createSignal, Show, type JSX } from "solid-js";

import { Button } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import { muxbusDelivery, muxbusDeliveryLine } from "@/store/muxbus-delivery";

/** Asks the system to unlock the keyring. A dialog already open is left as it is. */
export function unlockMuxBusKeyring(): Promise<unknown> {
    return RpcApi.MuxBusUnlockKeyringCommand(TabRpcClient);
}

/** `withLine` says the status too, for a place that doesn't already show it. */
export function MuxBusKeyringUnlock(props: { withLine?: boolean }): JSX.Element {
    const [error, setError] = createSignal("");
    const unlock = () => {
        setError("");
        return unlockMuxBusKeyring().catch((e) => setError(String(e?.message ?? e)));
    };
    return (
        <Show when={muxbusDelivery()?.keyring_locked}>
            <Show when={props.withLine}>
                <div class="oauth-byo-note" role="status">
                    {muxbusDeliveryLine(muxbusDelivery())}
                </div>
            </Show>
            <div class="identity-key-actions">
                <Button data-operator-only="Only the person at this computer unlocks the keyring." onClick={unlock}>
                    {t("muxbusDelivery.unlock")}
                </Button>
            </div>
            <Show when={error()}>
                <div class="settings-config-error" role="alert">
                    {error()}
                </div>
            </Show>
        </Show>
    );
}
