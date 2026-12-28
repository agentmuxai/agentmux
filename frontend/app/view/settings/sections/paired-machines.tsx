// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Machines paired by code (docs/specs/SPEC_LAN_PEOPLE_AND_PAIRING_CODE_GATE_2026_12_07.md section 8): whose each one is, what is shared with it
// and Unpair as a panel inside its row. Pairing itself is done in the status bar's network panel (the pill with the host's name), where the machines are listed.

import { Button } from "@/app/element/ui";
import { TextInput } from "@/app/element/ui/inputs";
import { Notice } from "@/app/element/ui/Notice";
import { useTick } from "@/app/hook/useTick";
import { t } from "@/app/i18n/i18n";
import { REREAD_MS } from "@/app/lan-pairing/lan-computers";
import { createActor } from "@/app/lan-pairing/lan-pairing-actor";
import { PairedRow, rosterAgents } from "@/app/lan-pairing/lan-pairing-row";
import { createPairingState, pairingAvailable, type PairingState } from "@/app/lan-pairing/lan-pairing-state";
import { followAgentNames } from "@/app/store/agent-names";
import { createEffect, createSignal, For, on, Show, type JSX } from "solid-js";
import { settingEntry } from "../settings-model";

export const PAIRED_MACHINES_SETTING = settingEntry({
    id: "devices.paired_machines",
    labelKey: "settings.devices.pairedMachines.label",
    descriptionKey: "settings.devices.pairedMachines.description",
    section: "devices",
    keywords: ["pair", "paired", "lan", "network", "person", "people", "unpair", "code", "nickname", "share", "trust", "machine"],
});

/** The name this machine's person shows when they pair: a claim the other side's person reads, so it is theirs to set. */
function MyName(props: { name: string; save: (name: string) => Promise<unknown> }): JSX.Element {
    const [text, setText] = createSignal<string | null>(null);
    const shown = () => text() ?? props.name;
    return (
        <div class="lan-pair-entry" data-testid="lan-pair-my-name">
            <span class="lan-pair-note">{t("lanPairing.myNameLabel")}</span>
            <TextInput
                value={shown()}
                maxLength={40}
                aria-label={t("lanPairing.myNameAria")}
                placeholder={t("lanPairing.myNamePlaceholder")}
                onInput={(e) => setText(e.currentTarget.value)}
            />
            <Button
                disabled={text() === null || text()!.trim() === props.name || !text()!.trim()}
                onClick={async () => {
                    await props.save(text()!.trim());
                    setText(null);
                }}
            >
                {t("lanPairing.save")}
            </Button>
        </div>
    );
}

export function PairedMachines(props: { state?: PairingState }): JSX.Element {
    const state = props.state ?? (pairingAvailable() ? createPairingState() : undefined);
    if (!state) return <></>;
    const actor = createActor(state);
    followAgentNames();
    // When a computer was last seen is as true as the last read.
    const tick = useTick(REREAD_MS);
    createEffect(on(tick, () => void state.refresh(), { defer: true }));
    return (
        <div id={`setting-${PAIRED_MACHINES_SETTING.id}`} class="setting-row" data-operator-only="">
            <div class="setting-devices-description">{PAIRED_MACHINES_SETTING.description}</div>
            <Show when={state.error()}>
                <div class="settings-config-error" role="alert">
                    {state.error()}
                </div>
            </Show>
            <Show when={state.loaded() && !state.error()}>
                <MyName name={state.list().me.name} save={(name) => actor.run({ action: "rename_me", name })} />
                <Show when={actor.error()}>
                    <Notice tone="danger" onDismiss={actor.clearError}>
                        {actor.error()}
                    </Notice>
                </Show>
                <Show when={state.list().pairings.length > 0} fallback={<div class="setting-devices-empty">{t("settings.devices.pairedMachines.none")}</div>}>
                    <For each={state.list().pairings}>{(p) => <PairedRow p={p} actor={actor} names={rosterAgents()} />}</For>
                </Show>
            </Show>
        </div>
    );
}
