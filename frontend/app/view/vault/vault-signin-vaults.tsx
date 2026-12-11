// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The Vault each browser profile saves its sign-ins to and offers them from
// (docs/specs/SPEC_VAULT_SHARED_ACROSS_MACHINES_LAN_AND_CLOUD_2026_11_01.md §5.3).

import { createSignal, For, Show, type JSX } from "solid-js";

import { Field, Select } from "@/app/element/ui";
import { browserProfiles, ensureBrowserProfiles } from "@/app/view/browser/browser-profiles";
import { errorText } from "./vault-action";
import { setSigninVault, signinVaultOf, vaultList } from "./vault-store";
import { vaultChoices } from "./vault-vaults";
import { t } from "@/app/i18n/i18n";

/** The profiles that keep sign-ins: Personal, then the person's own. Incognito never saves one. */
export function profileRows(): { key: string; label: string }[] {
    const named = browserProfiles()
        .filter((p) => !p.owner_agent)
        .map((p) => ({ key: `profile:${p.id}`, label: p.name }));
    return [{ key: "personal", label: t("settings.browser.profile.personal") }, ...named];
}

export function VaultSigninVaults(): JSX.Element {
    ensureBrowserProfiles();
    const [error, setError] = createSignal<string | null>(null);
    const choose = async (profile: string, vaultId: string) => {
        try {
            await setSigninVault(profile, vaultId);
            setError(null);
        } catch (e) {
            setError(errorText(e));
        }
    };
    return (
        <Show when={vaultList().length > 1}>
            <section class="vault-signin-vaults" aria-label={t("vaultSigninVaults.title")}>
                <h4>{t("vaultSigninVaults.title")}</h4>
                <p class="warden-manager-dim">
                    {t("vaultSigninVaults.note")}
                </p>
                <For each={profileRows()}>
                    {(p) => (
                        <Field label={p.label} layout="inline">
                            <Select
                                value={signinVaultOf()[p.key] ?? "personal"}
                                onChange={(v) => void choose(p.key, v)}
                                options={vaultChoices()}
                                ariaLabel={t("vaultSigninVaults.profileLabel", { profile: p.label })}
                            />
                        </Field>
                    )}
                </For>
                <Show when={error()}>
                    <div class="warden-manager-error" role="alert">
                        {error()}
                    </div>
                </Show>
            </section>
        </Show>
    );
}
