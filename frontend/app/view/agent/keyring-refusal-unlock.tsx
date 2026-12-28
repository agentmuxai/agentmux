// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** The Unlock button under a refusal that a locked keyring made. Unlock is what opens the system's dialog. */

import { createSignal, Show, type JSX } from "solid-js";

import { Button } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import { unlockMuxBusKeyring } from "@/app/view/accounts/muxbus-keyring-unlock";
import { isKeyringLockedRefusal } from "./keyring-refusal";

/** Nothing for any other refusal. */
export function KeyringRefusalUnlock(props: { refusal: string | null | undefined }): JSX.Element {
    const [error, setError] = createSignal("");
    const unlock = () => {
        setError("");
        return unlockMuxBusKeyring().catch((e) => setError(String(e?.message ?? e)));
    };
    return (
        <Show when={isKeyringLockedRefusal(props.refusal ?? "")}>
            <div class="agent-row-panel-actions">
                <Button data-operator-only="Only the person at this computer unlocks the keyring." onClick={unlock}>
                    {t("muxbusDelivery.unlock")}
                </Button>
            </div>
            <Show when={error()}>
                <p class="agent-row-panel-note" role="alert">
                    {error()}
                </p>
            </Show>
        </Show>
    );
}
