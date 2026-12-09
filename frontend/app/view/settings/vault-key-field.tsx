// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// A settings key that lives in the Vault: choose one of its API keys, or add one in the Vault's own form. The
// setting holds only a reference (`vault:<entry id>`); srv opens the entry when it uses the key, so the value is
// never written to settings.json or shown here. Choosing also gives the Vault's grant (the entry may be read by
// this setting): a file that merely names an entry reads nothing.

import { t } from "@/app/i18n/i18n";
import { Button, Notice, Select } from "@/app/element/ui";
import { createSignal, onMount, Show, type JSX } from "solid-js";

import { VaultEntryForm } from "@/app/view/vault/vault-entry-form";
import { allowSetting, refreshVault, vaultAvailable, vaultEntries } from "@/app/view/vault/vault-store";
import { entryIdOf, keyChoices, keyState, referenceTo } from "./vault-key-field-model";

export function VaultKeyField(p: {
    /** What the setting holds: a `vault:<id>` reference, a placeholder for a plain key, or nothing. */
    value: string | undefined;
    /** The settings key this field is for (`voice:groqApiKey`): the grant the Vault keeps is for this key. */
    setting: string;
    /** The person chose an entry, and the Vault has allowed the setting to read it: the reference to store. */
    onChoose: (reference: string) => void;
    /** What to call the key in the control's own words ("Groq key"). */
    what: string;
}): JSX.Element {
    const [adding, setAdding] = createSignal(false);
    const [error, setError] = createSignal<string | null>(null);
    /** The grant first, then the setting: a reference with no grant would read nothing. */
    const choose = async (id: string) => {
        try {
            await allowSetting(id, p.setting);
            // The list the field reads (the entry it was just added to, and its new grant) is the store's.
            await refreshVault();
            setError(null);
            p.onChoose(referenceTo(id));
        } catch (e) {
            setError(t("settingsVaultKey.useFailed", { message: e instanceof Error ? e.message : String(e) }));
        }
    };
    onMount(() => {
        if (vaultAvailable()) void refreshVault();
    });
    const state = () => keyState(p.value, vaultEntries(), p.setting);
    const options = () => [
        { value: "", label: keyChoices(vaultEntries() ?? []).length ? t("settingsVaultKey.choose", { what: p.what }) : t("settingsVaultKey.noKeys") },
        ...keyChoices(vaultEntries() ?? []).map((e) => ({ value: e.id, label: e.label })),
    ];
    return (
        <div class="setting-vault-key">
            <div class="setting-vault-key-controls">
                <Select
                    class="setting-select"
                    ariaLabel={t("settingsVaultKey.entryAria", { what: p.what })}
                    value={state() === "vault" ? (entryIdOf(p.value) ?? "") : ""}
                    options={options()}
                    disabled={!vaultAvailable()}
                    onChange={(id) => id && void choose(id)}
                />
                <Button disabled={!vaultAvailable()} onClick={() => setAdding(true)}>
                    {t("settingsVaultKey.add")}
                </Button>
            </div>
            <Show when={error()}>
                <Notice tone="danger">{error()}</Notice>
            </Show>
            <Show when={!vaultAvailable()}>
                <div class="setting-description">{t("settingsVaultKey.needsDesktop")}</div>
            </Show>
            <Show when={state() === "gone"}>
                <Notice tone="warning">{t("settingsVaultKey.gone")}</Notice>
            </Show>
            <Show when={state() === "plain"}>
                <Notice tone="warning">{t("settingsVaultKey.plain")}</Notice>
            </Show>
            <Show when={adding()}>
                <VaultEntryForm
                    target={{ mode: "new", section: "api-keys" }}
                    onClose={(savedId) => {
                        setAdding(false);
                        if (savedId) void choose(savedId);
                    }}
                />
            </Show>
        </div>
    );
}
