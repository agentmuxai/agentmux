// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// MuxBus: whether cloud messages (other computers, GitHub reviews and CI)
// reach this channel's agents, in one line, with Sign in or Sign out. The
// same state the status bar indicator shows (`@/store/muxbus-delivery`).

import { onMount, Show, type JSX } from "solid-js";

import { useMuxBusStatus } from "@/app/view/accounts/AgentMuxConnectPanel";
import { MuxBusCodeEntry, MuxBusSignInAddress } from "@/app/view/accounts/muxbus-code-entry";
import { MuxBusKeyringUnlock } from "@/app/view/accounts/muxbus-keyring-unlock";
import { t } from "@/app/i18n/i18n";
import { MuxBusSignInChoices } from "@/app/view/accounts/muxbus-sign-in-choices";
import { MuxBusSignOutButton } from "@/app/view/accounts/muxbus-sign-out";
import { muxbusDelivery, muxbusDeliveryLine, muxbusOffersSignIn } from "@/store/muxbus-delivery";
import { accountSignInOffered } from "@/app/store/server-caps";
import { settingEntry, type SettingsIndexEntry } from "../settings-model";

export const MUXBUS_SIGN_IN_SETTING = settingEntry({
    id: "devices.muxbus",
    labelKey: "settings.devices.muxbus.label",
    descriptionKey: "settings.devices.muxbus.description",
    section: "devices",
    keywords: ["muxbus", "cloud", "sign in", "sign out", "login", "messages", "github", "reviews", "relay", "account"],
});

export function MuxBusSignIn(): JSX.Element {
    const muxbus = useMuxBusStatus();
    onMount(() => void muxbus.refresh());
    const offersSignIn = () => accountSignInOffered() && muxbusOffersSignIn(muxbusDelivery());

    return (
        <div id={`setting-${MUXBUS_SIGN_IN_SETTING.id}`} class="setting-row">
            <div class="setting-devices-description">{MUXBUS_SIGN_IN_SETTING.description}</div>
            <div class="setting-presence">
                <span class="setting-presence-line" role="status">
                    {muxbusDeliveryLine(muxbusDelivery())}
                </span>
                <Show when={!accountSignInOffered()}>
                    <div class="setting-presence-note">{t("settings.devices.muxbus.workspaceProvided")}</div>
                </Show>
                <Show when={accountSignInOffered() && !offersSignIn()}>
                    <MuxBusSignOutButton muxbus={muxbus} />
                </Show>
            </div>
            <MuxBusKeyringUnlock />
            <Show when={offersSignIn()}>
                <div class="setting-presence-note">
                    <MuxBusSignInChoices
                        identityProviders={muxbus.identityProviders()}
                        loading={muxbus.loading()}
                        disabled={!muxbus.isConfigured()}
                        label={t("signin.signIn")}
                        cancelLabel={t("signin.cancel")}
                        onSignIn={(provider) => void muxbus.connect(provider)}
                        onCancel={() => void muxbus.cancel()}
                    />
                    <MuxBusCodeEntry muxbus={muxbus} />
                    <MuxBusSignInAddress muxbus={muxbus} class="setting-presence-note" />
                </div>
            </Show>
            <Show when={muxbus.error()}>
                {(error) => (
                    <div class="settings-config-error" role="alert">
                        {error()}
                    </div>
                )}
            </Show>
        </div>
    );
}
