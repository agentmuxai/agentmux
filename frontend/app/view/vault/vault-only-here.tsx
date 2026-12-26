// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Only on this computer: keep or delete (docs/specs/SPEC_VAULT_SYNC_WITH_CONSENT_2026_11_21.md section 5). A computer that was away
// longer than removals are kept for lists the entries only it still has; its person answers for each. The delete question is a
// panel inside the entry's own row, never a window over the pane.

import { createSignal, For, Show, type JSX } from "solid-js";

import { Button, ConfirmPanel, Notice } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import type { OnlyHereLine } from "@/types/rpc/OnlyHereLine";
import type { VaultInfo } from "@/types/rpc/VaultInfo";
import { createAsyncAction } from "./vault-action";
import { vaultKind } from "./vault-kinds";
import { arrivedName } from "./vault-sharing";
import { answerOnlyHere, vaultList } from "./vault-store";

/** One entry only this computer still has. */
function OnlyHereRow(props: { vaultId: string; line: OnlyHereLine }): JSX.Element {
    const [asking, setAsking] = createSignal(false);
    const { busy, error, run } = createAsyncAction({ keepError: true });
    const answer = async (keep: boolean) => {
        await run(async () => {
            await answerOnlyHere(props.vaultId, props.line.id, keep);
            setAsking(false);
        });
    };
    return (
        <li class="vault-machine">
            <div class="vault-machine-row">
                <span class="vault-machine-name">{props.line.label}</span>
                <span class="warden-manager-dim">{vaultKind(props.line.kind)?.label ?? props.line.kind}</span>
                <Button density="compact" disabled={busy() || asking()} onClick={() => answer(true)}>
                    {t("vault.sharing.onlyHereKeep")}
                </Button>
                <Button density="compact" disabled={busy() || asking()} onClick={() => setAsking(true)}>
                    {t("vault.sharing.onlyHereDelete")}
                </Button>
            </div>
            <Show when={asking()}>
                <ConfirmPanel
                    operatorOnly
                    title={t("vault.sharing.onlyHereDeleteTitle", { entry: props.line.label })}
                    confirmLabel={t("vault.sharing.onlyHereDelete")}
                    cancelLabel={t("vault.sharing.cancel")}
                    destructive
                    onConfirm={() => answer(false)}
                    onCancel={() => setAsking(false)}
                >
                    <p>{t("vault.sharing.onlyHereDeleteBody")}</p>
                </ConfirmPanel>
            </Show>
            <Show when={error()}>
                <div class="warden-manager-error" role="alert">
                    {error()}
                </div>
            </Show>
        </li>
    );
}

/** Under the Vaults row: a card for each shared Vault with entries only this computer still has. */
export function VaultOnlyHereCards(): JSX.Element {
    // By id, so a card and its open question stay as they are when the list is read again.
    const waiting = () => vaultList().filter((v) => (v.sharing?.only_here?.length ?? 0) > 0).map((v) => v.id);
    const vault = (id: string): VaultInfo | undefined => vaultList().find((v) => v.id === id);
    const lines = (id: string) => vault(id)?.sharing?.only_here ?? [];
    return (
        <For each={waiting()}>
            {(id) => (
                <Notice class="vault-arrival-card" title={t("vault.sharing.onlyHereTitle", { name: arrivedName(vault(id)?.name ?? "") })}>
                    {t("vault.sharing.onlyHereBody")}
                    <ul class="vault-machine-list">
                        <For each={lines(id).map((l) => l.id)}>
                            {(entry) => <Show when={lines(id).find((l) => l.id === entry)}>{(line) => <OnlyHereRow vaultId={id} line={line()} />}</Show>}
                        </For>
                    </ul>
                </Notice>
            )}
        </For>
    );
}
