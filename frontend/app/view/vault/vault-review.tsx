// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The Vault list's "To review" section: what is worth a look (entries past their date, logins a site refused, logins with no
// site, duplicates, unused or never used entries, proposals from agents), one chip per kind with its count, and under them
// the entries, each opening its row. The facts are read from the entry rows with no key (`review` in vault_handlers.rs), and
// never carry a value. There is no section while nothing is worth a look.

import { createEffect, createMemo, createResource, createSignal, For, Show, type JSX } from "solid-js";

import { Button } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import { VaultSectionBox } from "./vault-section";
import { loadReview, vaultChangedMs, vaultChanges, vaultEntries, type ReviewGroup, type ReviewItem, type VaultReviewData } from "./vault-store";

type GroupId = "expired" | "refused" | "no_site" | "duplicates" | "unused" | "never_used" | "proposals";

const ORDER: GroupId[] = ["expired", "refused", "no_site", "duplicates", "unused", "never_used", "proposals"];

const LABELS: Record<GroupId, () => string> = {
    expired: () => t("vault.review.expired"),
    refused: () => t("vault.review.refused"),
    no_site: () => t("vault.review.noSite"),
    duplicates: () => t("vault.review.duplicates"),
    unused: () => t("vault.review.unused"),
    never_used: () => t("vault.review.neverUsed"),
    proposals: () => t("vault.review.proposals"),
};

/** The rows of each kind: a duplicate group is one row naming its entries. A host that answers without a kind has none of it. */
export function reviewRows(data: VaultReviewData, inVault: (id: string) => boolean): Record<GroupId, ReviewItem[][]> {
    const keep = (items: ReviewItem[] | undefined) => (items ?? []).filter((i) => inVault(i.id));
    const single = (group: ReviewGroup | undefined) => keep(group?.entries).map((i) => [i]);
    return {
        expired: single(data.expired),
        refused: single(data.refused),
        no_site: single(data.no_site),
        duplicates: (data.duplicates?.groups ?? []).map(keep).filter((g) => g.length > 1),
        unused: single(data.unused),
        never_used: single(data.never_used),
        proposals: single(data.proposals),
    };
}

export interface VaultReviewProps {
    /** The one Vault the list is narrowed to (its id); empty shows every Vault's. */
    vault?: string;
    open: boolean;
    onToggle: () => void;
    /** The list is narrowed (a filter, or Expiring soon): this section is left out. */
    narrowing: boolean;
    /** Opens the row of an entry in the list. */
    onShowEntry: (id: string) => void;
}

export function VaultReview(props: VaultReviewProps): JSX.Element {
    const [data] = createResource(() => vaultChangedMs(), () => loadReview().catch(() => null));
    const [picked, setPicked] = createSignal<GroupId | null>(null);
    const inVault = (id: string) => !props.vault || (vaultEntries() ?? []).find((e) => e.id === id)?.vault_id === props.vault;
    const rows = createMemo(() => {
        const d = data();
        return d ? reviewRows(d, inVault) : null;
    });
    const total = createMemo(() => ORDER.reduce((n, g) => n + (rows()?.[g].length ?? 0), 0));
    const changes = createMemo(() => vaultChanges().filter((change) => change.kind !== "proposal" && inVault(change.entry_id)).length);
    // A kind that empties (an entry reviewed, or removed) cannot stay picked.
    createEffect(() => {
        const g = picked();
        if (g && (rows()?.[g].length ?? 0) === 0) setPicked(null);
    });
    const shown = () => ORDER.filter((g) => (rows()?.[g].length ?? 0) > 0 && (picked() === null || picked() === g));
    return (
        <Show when={!props.narrowing && (total() > 0 || changes() > 0)}>
            <VaultSectionBox id="review" count={String(total() || changes())} open={props.open} onToggle={props.onToggle}>
                <p class="warden-manager-summary">{t("vault.review.about")}</p>
                <Show when={total() > 0}>
                    <div class="vault-review__chips" role="group" aria-label={t("vault.review.groups")}>
                        <Button density="compact" pressed={picked() === null} onClick={() => setPicked(null)}>
                            {t("vault.review.all")}
                        </Button>
                        <For each={ORDER.filter((g) => (rows()?.[g].length ?? 0) > 0)}>
                            {(g) => (
                                <Button density="compact" pressed={picked() === g} onClick={() => setPicked(picked() === g ? null : g)}>
                                    {LABELS[g]()} {rows()?.[g].length}
                                </Button>
                            )}
                        </For>
                    </div>
                    <For each={shown()}>
                        {(g) => (
                            <div class="vault-review__group" data-review={g}>
                                <div class="vault-review__title">{LABELS[g]()}</div>
                                <ul class="vault-review__rows">
                                    <For each={rows()?.[g] ?? []}>
                                        {(row) => (
                                            <li class="vault-review__row">
                                                <For each={row}>
                                                    {(item) => (
                                                        <Button density="compact" tone="quiet" aria-label={t("vault.review.open", { label: item.label })} onClick={() => props.onShowEntry(item.id)}>
                                                            {item.label}
                                                        </Button>
                                                    )}
                                                </For>
                                            </li>
                                        )}
                                    </For>
                                </ul>
                            </div>
                        )}
                    </For>
                </Show>
                <Show when={changes() > 0 && picked() === null}>
                    <p class="warden-manager-dim vault-review__changes">{t("vault.review.changesNote", { count: changes() })}</p>
                </Show>
            </VaultSectionBox>
        </Show>
    );
}
