// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// This install's Jekt identity card and its fingerprint, to copy into a standalone `jekt` (`jekt peer add`) and to compare with what
// the other side shows. Public values: the same card an agent reads with `Identity install_card`. In the Devices section, in place:
// no modal. srv's `jekt.install_card` (crates/srv/src/server/jekt_install_card.rs).
// reactive-coverage: one-shot the card is made from this install's key and name, which do not change while the section is open

import { Button, TextArea } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import { createSignal, onMount, Show, type JSX } from "solid-js";

import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import type { JektInstallCardResult } from "@/types/rpc/JektInstallCardResult";
import { writeText } from "@/util/clipboard";
import { settingEntry } from "../settings-model";

export const JEKT_CARD_SETTING = settingEntry({
    id: "devices.jekt_card",
    labelKey: "settings.devices.jektCard.label",
    descriptionKey: "settings.devices.jektCard.description",
    section: "devices",
    keywords: ["jekt", "card", "fingerprint", "identity", "install", "key", "peer add", "pin", "copy", "standalone"],
});

export function JektInstallCard(): JSX.Element {
    const [card, setCard] = createSignal<JektInstallCardResult | null>(null);
    const [error, setError] = createSignal<string | null>(null);
    const [note, setNote] = createSignal("");

    onMount(async () => {
        try {
            setCard(await RpcApi.JektInstallCardCommand(TabRpcClient));
        } catch (e) {
            setError(e instanceof Error ? e.message : String(e));
        }
    });

    // What was copied is on screen, so a clipboard that takes nothing leaves the text to select by hand.
    const copy = (text: string, done: string) => {
        void writeText(text).then(
            () => setNote(done),
            () => setNote(t("settings.jektCard.copyFailed"))
        );
    };

    return (
        <div id={`setting-${JEKT_CARD_SETTING.id}`} class="setting-row">
            <div class="setting-devices-description">{JEKT_CARD_SETTING.description}</div>
            <Show when={error()}>
                <div class="settings-config-error" role="alert">
                    {error()}
                </div>
            </Show>
            <Show when={card()} fallback={<Show when={!error()}><div class="setting-devices-empty">{t("settings.jektCard.loading")}</div></Show>}>
                {(c) => (
                    <>
                        <div class="setting-jekt-card-fingerprint">
                            <span class="setting-devices-muted">{t("settings.jektCard.fingerprint")}</span>{" "}
                            <code data-testid="jekt-card-fingerprint">{c().fingerprint}</code>
                        </div>
                        <TextArea mono readOnly rows={6} aria-label={t("settings.jektCard.cardAria")} value={c().card} />
                        <div class="setting-presence">
                            <span class="setting-jekt-card-buttons">
                                <Button onClick={() => copy(c().card, t("settings.jektCard.copiedCard"))}>{t("settings.jektCard.copyCard")}</Button>
                                <Button onClick={() => copy(c().fingerprint, t("settings.jektCard.copiedFingerprint"))}>
                                    {t("settings.jektCard.copyFingerprint")}
                                </Button>
                            </span>
                            <span class="setting-presence-note" role="status" aria-live="polite">
                                {note()}
                            </span>
                        </div>
                    </>
                )}
            </Show>
        </div>
    );
}
