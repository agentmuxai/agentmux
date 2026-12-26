// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The Vault list's "Recently archived" section: the entries an agent archived or merged away, kept sealed for 30 days
// (docs/specs/SPEC_VAULT_AGENTS_FIND_CREDENTIALS_SAVE_WITHOUT_CARDS_TIDY_AND_IN_PANE_CARDS_2026_12_09.md §5). The
// person restores one, or deletes it for good after a confirm in the row. There is no section while nothing is archived.

import { createEffect, createMemo, createSignal, For, Show, type JSX } from "solid-js";

import { Button, ConfirmPanel } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import { createAsyncAction } from "./vault-action";
import { formatWhen } from "./vault-format";
import { VaultSectionBox } from "./vault-section";
import { deleteEntry, restoreArchived, vaultArchived, type ArchivedEntry } from "./vault-store";

export interface VaultArchivedProps {
    /** The one Vault the list is narrowed to (its id); empty shows every Vault's. */
    vault?: string;
    open: boolean;
    onToggle: () => void;
    filter: string;
    /** The list is narrowed (a filter, or Expiring soon): a section with nothing to show for it is left out. */
    narrowing: boolean;
    /** Only what expires soon is asked for, which nothing here does. */
    soonOnly: boolean;
    /** Told whether the section shows a match of the narrowed list. */
    onMatch?: (matched: boolean) => void;
}

function archivedMatches(e: ArchivedEntry, filter: string): boolean {
    const q = filter.trim().toLowerCase();
    return !q || [e.label, e.by, e.reason].some((s) => s.toLowerCase().includes(q));
}

function ArchivedRow(props: { entry: ArchivedEntry }): JSX.Element {
    const e = () => props.entry;
    const [confirming, setConfirming] = createSignal(false);
    const action = createAsyncAction();
    return (
        <li class="vault-archived__row" data-archived={e().id}>
            <div class="vault-archived__name">{e().label}</div>
            <div class="warden-manager-dim">
                {t("vault.archived.by", { agent: e().by, when: formatWhen(e().archived_at) })}{" "}
                {t("vault.archived.until", { date: new Date(e().removed_at).toLocaleDateString() })}
            </div>
            <Show when={e().reason}>
                <p class="vault-archived__reason">
                    <q>{e().reason}</q>
                </p>
            </Show>
            <Show
                when={confirming()}
                fallback={
                    <div class="vault-archived__actions">
                        <Button
                            density="compact"
                            disabled={action.busy()}
                            aria-label={t("vault.archived.restoreLabel", { label: e().label })}
                            onClick={() => action.run(() => restoreArchived(e().id))}
                        >
                            {t("vault.archived.restore")}
                        </Button>
                        <Button
                            density="compact"
                            tone="quiet"
                            disabled={action.busy()}
                            aria-label={t("vault.archived.deleteLabel", { label: e().label })}
                            onClick={() => setConfirming(true)}
                        >
                            {t("vault.entries.delete")}
                        </Button>
                    </div>
                }
            >
                <ConfirmPanel
                    operatorOnly
                    title={t("vault.entries.deleteTitle", { label: e().label })}
                    confirmLabel={t("vault.entries.delete")}
                    cancelLabel={t("vault.archived.keep")}
                    destructive
                    onConfirm={async () => {
                        await action.run(() => deleteEntry(e().id));
                        setConfirming(false);
                    }}
                    onCancel={() => setConfirming(false)}
                >
                    <p>{t("vault.archived.deleteAbout")}</p>
                </ConfirmPanel>
            </Show>
            <Show when={action.error()}>
                {(message) => (
                    <div class="warden-manager-error" role="alert">
                        ⚠ {message()}
                    </div>
                )}
            </Show>
        </li>
    );
}

export function VaultArchived(props: VaultArchivedProps): JSX.Element {
    const all = createMemo(() => vaultArchived().filter((e) => !props.vault || e.vault_id === props.vault));
    const rows = createMemo(() => all().filter((e) => archivedMatches(e, props.filter)));
    const matched = () => props.narrowing && props.open && !props.soonOnly && rows().length > 0;
    createEffect(() => props.onMatch?.(matched()));
    const count = () => (props.narrowing ? t("vault.section.countOf", { shown: rows().length, total: all().length }) : String(all().length));
    return (
        <Show when={all().length > 0 && (!props.narrowing || matched())}>
            <VaultSectionBox id="archived" count={count()} open={props.open} onToggle={props.onToggle}>
                <p class="warden-manager-summary">{t("vault.archived.about")}</p>
                <ul class="vault-archived">
                    <For each={rows()}>{(e) => <ArchivedRow entry={e} />}</For>
                </ul>
            </VaultSectionBox>
        </Show>
    );
}
