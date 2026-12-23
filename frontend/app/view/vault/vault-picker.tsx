// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The Vaults row, at the top of the pane: the dropdown that narrows the list to one Vault, Change and Delete for
// the chosen one, and New Vault, whose form opens in the pane under the row
// (docs/specs/SPEC_VAULT_PANE_AGENTS_USE_SECRETS_UNSEEN_2026_10_19.md §5.8).

import { createEffect, createMemo, createSignal, on, Show, type JSX } from "solid-js";

import { ConfirmModal } from "@/app/element/confirm-modal";
import { Button, IconButton, Select, type SelectOption } from "@/app/element/ui";
import { ConfirmPanel } from "@/app/element/ui/ConfirmPanel";
import { t } from "@/app/i18n/i18n";
import type { VaultInfo } from "@/types/rpc/VaultInfo";
import { errorText } from "./vault-action";
import { VaultManagePanel } from "./vault-manage";
import { VaultArrivalCards, VaultJoinCards } from "./vault-sharing";
import { deleteVault, vaultList } from "./vault-store";
import { agentsSummary, ALL_VAULTS } from "./vault-vaults";

/** What the Vaults row has open under it, and the Vault about to be deleted. */
function createVaultsRow(props: { value: string; onChange: (id: string) => void }) {
    // `undefined`: nothing; `null`: a new Vault's form; a Vault: that one's.
    const [editing, setEditing] = createSignal<VaultInfo | null | undefined>(undefined);
    const [deleting, setDeleting] = createSignal<VaultInfo | null>(null);
    const [error, setError] = createSignal<string | null>(null);
    // The only Vault there is needs no choosing: it is the chosen one.
    const chosen = createMemo(() => vaultList().find((v) => v.id === props.value) ?? (vaultList().length === 1 ? vaultList()[0] : undefined));
    const options = createMemo<SelectOption[]>(() => [
        ...(vaultList().length > 1 ? [{ value: ALL_VAULTS, label: t("vault.vaults.all") }] : []),
        ...vaultList().map((v) => ({ value: v.id, label: `${v.label} (${v.entries})` })),
    ]);
    // Whether the open form has changes not saved, and the Vault picked while it had: asked about before leaving them.
    const [dirty, setDirty] = createSignal(false);
    const [asking, setAsking] = createSignal<string | null>(null);
    const close = () => {
        setEditing(undefined);
        setDirty(false);
        setAsking(null);
    };
    const done = (created?: string) => {
        const picked = created ?? asking();
        close();
        if (picked !== null) props.onChange(picked);
    };
    const pick = (id: string) => {
        const open = editing();
        if (open && dirty() && id !== open.id) return void setAsking(id);
        setAsking(null);
        props.onChange(id);
    };
    const follow = () => {
        const open = editing();
        const picked = chosen();
        if (!open || picked?.id === open.id) return;
        close();
        setEditing(picked);
    };
    const discard = () => {
        const id = asking();
        setDirty(false);
        setAsking(null);
        if (id !== null) props.onChange(id);
        follow();
    };
    const keepEditing = () => {
        const open = editing();
        setAsking(null);
        // The pick was changed from elsewhere in the pane: it goes back to the form's Vault.
        if (open && chosen()?.id !== open.id) props.onChange(open.id);
    };
    // A Vault's open form is that of the picked Vault: it follows the pick, and closes when its Vault is gone or
    // none is picked. A new Vault's form belongs to no Vault and stays.
    createEffect(
        on([chosen, vaultList], ([picked, list]) => {
            const open = editing();
            if (!open) return;
            if (!list.some((v) => v.id === open.id)) return close();
            if (picked?.id === open.id) return;
            if (dirty()) setAsking(props.value);
            else follow();
        })
    );
    const confirmDelete = async () => {
        const v = deleting();
        if (!v) return;
        try {
            await deleteVault(v.id);
            setError(null);
            setEditing(undefined);
            props.onChange(ALL_VAULTS);
        } catch (e) {
            setError(errorText(e));
        }
        setDeleting(null);
    };
    return { editing, setEditing, deleting, setDeleting, error, chosen, options, done, confirmDelete, asking, setDirty, pick, discard, keepEditing };
}

/** The Vaults row: a dropdown that narrows the list to one Vault (or all of them), who the chosen Vault is for,
 *  Change and Delete for it, and New Vault. A form opens in the pane, under the row. */
export function VaultPicker(props: { value: string; onChange: (id: string) => void; extra?: JSX.Element }): JSX.Element {
    const s = createVaultsRow(props);
    let row: HTMLDivElement | undefined;
    const keepEditing = () => {
        s.keepEditing();
        row?.querySelector("select")?.focus();
    };
    return (
        <>
            <div class="vault-picker" ref={row}>
                <Select class="vault-picker-select" density="compact" ariaLabel={t("vault.vaults.choose")} options={s.options()} value={s.asking() ?? s.chosen()?.id ?? ALL_VAULTS} onChange={s.pick} />
                <Show when={s.chosen()}>
                    {(v) => (
                        <>
                            <span class="warden-manager-dim vault-picker-agents">{agentsSummary(v().agents)}</span>
                            <IconButton icon="pen" label={t("vault.vaults.change", { name: v().name })} density="compact" onClick={() => s.setEditing(v())} />
                            <Show when={v().id !== "personal"}>
                                <IconButton icon="trash" label={t("vault.vaults.delete", { name: v().name })} density="compact" onClick={() => s.setDeleting(v())} />
                            </Show>
                        </>
                    )}
                </Show>
                <Button density="compact" icon="plus" onClick={() => s.setEditing(null)}>
                    {t("vault.vaults.new")}
                </Button>
                {props.extra}
            </div>
            <Show when={s.asking() !== null}>
                <ConfirmPanel
                    title={t("vault.vaults.discardTitle", { name: s.editing()?.name ?? "" })}
                    confirmLabel={t("vault.vaults.discardConfirm")}
                    cancelLabel={t("vault.vaults.discardKeep")}
                    destructive
                    onConfirm={s.discard}
                    onCancel={keepEditing}
                >
                    {t("vault.vaults.discardAbout")}
                </ConfirmPanel>
            </Show>
            <VaultArrivalCards />
            <VaultJoinCards />
            <Show when={s.error()}>
                <div class="warden-manager-error vault-problem" role="alert">
                    {s.error()}
                </div>
            </Show>
            {/* Keyed by the Vault, so choosing Change on another Vault starts its form afresh. */}
            <Show when={s.editing() !== undefined ? { vault: s.editing() ?? null } : undefined} keyed>
                {(open) => <VaultManagePanel vault={open.vault} onDone={s.done} onDirty={s.setDirty} />}
            </Show>
            <Show when={s.deleting()}>
                {(v) => (
                    <ConfirmModal
                        open={true}
                        scope="pane"
                        title={t("vault.vaults.deleteTitle", { name: v().name })}
                        description={t("vault.vaults.deleteAbout")}
                        confirmLabel={t("vault.vaults.deleteConfirm")}
                        destructive
                        onConfirm={s.confirmDelete}
                        onCancel={() => s.setDeleting(null)}
                    />
                )}
            </Show>
        </>
    );
}
