// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The AgentMux Cloud gateway (`cloud:gateway`): production (the default) or an https address of your own. A saved
// `staging` is still accepted and shows as your own, with the address it stands for.
// One line says which gateway is in use and where that came from (the setting, the AGENTMUX_MUXBUS_REST_URL environment
// variable, or the default); a change applies the next time AgentMux starts, and the line says so while it waits. A sign-in
// belongs to one gateway: switching signs this install in to the new gateway's own sign-in, and switching back finds the old
// one. The gateway's side is crates/srv-core/src/muxbus/gateway.rs.

import { Button, SegmentedControl, TextInput } from "@/app/element/ui";
import { createEffect, createMemo, createSignal, on, onMount, Show, type JSX } from "solid-js";

import { t } from "@/app/i18n/i18n";
import { settingsAtom } from "@/app/store/global";
import { useMuxBusStatus } from "@/app/view/accounts/AgentMuxConnectPanel";
import { gatewayLine, gatewaySettingValue, gatewayTextProblem } from "@/app/view/accounts/muxbus-gateway";
import { set } from "../settings-controls";
import { settingEntry } from "../settings-model";

export const CLOUD_GATEWAY_SETTING = settingEntry({
    id: "devices.cloud_gateway",
    labelKey: "settings.devices.cloudGateway.label",
    descriptionKey: "settings.devices.cloudGateway.description",
    section: "devices",
    keywords: ["cloud", "gateway", "production", "muxbus", "relay", "self-hosted", "own gateway", "cloud:gateway"],
});

type Choice = "production" | "own";

/** The address `staging` stands for (`STAGING_BASE` in crates/srv-core/src/muxbus/gateway.rs). */
const STAGING_BASE = "https://muxbus.staging.agentmux.ai";

/** Which choice a saved setting text is. */
export function choiceOf(text: string): Choice {
    const value = text.trim().toLowerCase();
    return value === "" || value === "production" ? "production" : "own";
}

/** The address a saved setting shows as your own; none for production. Shown only: the setting stays as it is. */
function ownAddress(text: string): string {
    if (choiceOf(text) !== "own") return "";
    return text.trim().toLowerCase() === "staging" ? STAGING_BASE : text;
}

export function CloudGateway(): JSX.Element {
    const muxbus = useMuxBusStatus();
    onMount(() => void muxbus.refresh());
    // A memo: the settings are a new object whenever any key is saved, and only this key changing may move the row.
    const saved = createMemo(() => settingsAtom()?.["cloud:gateway"] ?? "production");
    const [choice, setChoice] = createSignal<Choice>(choiceOf(saved()));
    const [draft, setDraft] = createSignal(ownAddress(saved()));
    // The setting also changes from elsewhere (an agent's setconfig, an edit of the file, a reset): the row follows it,
    // unless the person is typing an address they have not saved.
    // Not `defer`: a deferred `on` gives the first change no previous value. The first run has nothing to follow.
    createEffect(
        on(saved, (text, before) => {
            if (before === undefined) return;
            if (choice() === "own" && draft().trim() !== ownAddress(before)) return;
            setChoice(choiceOf(text));
            if (choiceOf(text) === "own") setDraft(ownAddress(text));
        })
    );
    const problem = () => (choice() === "own" ? (draft().trim() === "" ? "Type the gateway's https address." : gatewayTextProblem(draft())) : null);

    // Saving what is already shown would only rewrite the setting in another form (`staging` as its address).
    const canSave = () => !problem() && draft().trim() !== ownAddress(saved()).trim();

    const save = (text: string) => {
        set("cloud:gateway", gatewaySettingValue(text));
        // The status line reads the setting back from srv a moment after the write lands.
        window.setTimeout(() => void muxbus.refresh(), 600);
    };
    const choose = (next: Choice) => {
        setChoice(next);
        if (next === "production") save("");
    };

    return (
        <div id={`setting-${CLOUD_GATEWAY_SETTING.id}`} class="setting-row">
            <div class="setting-devices-description">{CLOUD_GATEWAY_SETTING.description}</div>
            <div class="setting-presence">
                <SegmentedControl<Choice>
                    ariaLabel={CLOUD_GATEWAY_SETTING.label}
                    value={choice()}
                    onChange={choose}
                    options={[
                        { value: "production", label: t("settings.devices.cloudGateway.production") },
                        { value: "own", label: t("settings.devices.cloudGateway.own") },
                    ]}
                />
            </div>
            <Show when={choice() === "own"}>
                <div class="setting-presence">
                    <TextInput
                        class="setting-text setting-text--address"
                        aria-label={t("settings.devices.cloudGateway.addressLabel")}
                        placeholder={t("settings.devices.cloudGateway.addressExample")}
                        spellcheck={false}
                        autocomplete="off"
                        value={draft()}
                        invalid={problem() !== null && draft().trim() !== ""}
                        onInput={(e) => setDraft(e.currentTarget.value)}
                        onKeyDown={(e) => {
                            if (e.key === "Enter" && canSave()) save(draft());
                        }}
                    />
                    <Button tone="accent" disabled={!canSave()} onClick={() => save(draft())}>
                        {t("settings.devices.cloudGateway.save")}
                    </Button>
                </div>
                <Show when={problem() && draft().trim() !== ""}>
                    <div class="settings-config-error" role="alert">
                        {problem()}
                    </div>
                </Show>
            </Show>
            <div class="setting-presence-note" role="status">
                {gatewayLine(muxbus.status()?.gateway)}
            </div>
        </div>
    );
}
