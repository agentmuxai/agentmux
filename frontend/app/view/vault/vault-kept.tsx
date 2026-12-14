// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The Vault list's "Kept by AgentMux" section (vault-list.tsx): the secrets AgentMux keeps for itself. They are
// managed where they are used; the Vault only lists them. Folded until opened, and read each time it is.

import { createEffect, createMemo, createSignal, For, on, Show, type JSX } from "solid-js";

import { Button } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import { VaultSectionBox } from "./vault-section";
import { VaultKeyBackupDialog, VaultKeyRestoreDialog } from "./vault-key";
import { loadKept, vaultReadMemo, type KeptSecret } from "./vault-store";

/** The Vault key's own row: its home is here and its backup and restore open from it. */
const KEY_ROW = "vault-key";
const MANAGED_IN = ["accounts", "muxbus", "tower", "browser", KEY_ROW];

const managedIn = (k: KeptSecret): string =>
    k.managed_in === KEY_ROW ? t("vault.key.managedIn") : MANAGED_IN.includes(k.managed_in) ? t(`vault.kept.in.${k.managed_in}`) : k.managed_in;

function keptMatches(k: KeptSecret, filter: string): boolean {
    const q = filter.trim().toLowerCase();
    return !q || [k.label, k.what, managedIn(k)].some((s) => s.toLowerCase().includes(q));
}

export interface VaultListSectionProps {
    /** The Vault is on screen. */
    shown: boolean;
    open: boolean;
    onToggle: () => void;
    /** The list's one filter: an open section shows its rows that match. */
    filter: string;
    /** The list is narrowed (a filter, or Expiring soon): a section with nothing to show for it is left out. */
    narrowing: boolean;
    /** Only what expires soon is asked for, which nothing here does. */
    soonOnly: boolean;
    /** Told whether the section shows a match of the narrowed list, so the list doesn't say nothing matches over it. */
    onMatch?: (matched: boolean) => void;
}

function KeptTable(props: { rows: KeptSecret[]; onKey: (mode: "backup" | "restore") => void }): JSX.Element {
    return (
        <table class="warden-manager-table vault-table">
            <thead>
                <tr>
                    <th>{t("vault.kept.name")}</th>
                    <th>{t("vault.kept.what")}</th>
                    <th>{t("vault.kept.managedIn")}</th>
                </tr>
            </thead>
            <tbody>
                <For each={props.rows}>
                    {(k) => (
                        <tr>
                            <td>{k.label}</td>
                            <td>{k.what}</td>
                            <td class="warden-manager-dim">
                                <Show when={k.managed_in === KEY_ROW} fallback={managedIn(k)}>
                                    <span class="vault-key-home">{t("vault.kept.in.vault-key", { where: k.key_home ?? "" })}</span>{" "}
                                    <Button density="compact" tone="quiet" onClick={() => props.onKey("backup")}>
                                        {t("vault.key.backup")}
                                    </Button>{" "}
                                    <Button density="compact" tone="quiet" onClick={() => props.onKey("restore")}>
                                        {t("vault.key.restore")}
                                    </Button>
                                </Show>
                            </td>
                        </tr>
                    )}
                </For>
            </tbody>
        </table>
    );
}

export function VaultKept(props: VaultListSectionProps): JSX.Element {
    const [kept, setKept] = createSignal<KeptSecret[] | null>(null);
    const [error, setError] = createSignal<string | null>(null);
    const [keyDialog, setKeyDialog] = createSignal<"backup" | "restore" | null>(null);
    const keyRow = () => (kept() ?? []).find((k) => k.managed_in === KEY_ROW);
    const visible = () => props.shown && props.open;
    // Read again each time it is opened, but not when the pane comes back a moment later with the section as it was
    // (a tab switched away and back): the keychain changes where these secrets are managed, with no event, so it is
    // the time that bounds it.
    const readMemo = vaultReadMemo();
    createEffect(
        on([() => props.shown, () => props.open], ([shown, open], prev) => {
            if (!shown || !open) return;
            const sameFold = prev?.[1] === true;
            if (sameFold && kept() !== null && readMemo.fresh()) return;
            readMemo.start();
            loadKept()
                .then((list) => {
                    setKept(list);
                    setError(null);
                })
                .catch((e) => {
                    readMemo.failed();
                    setError(String(e));
                });
        })
    );
    const rows = createMemo(() => (kept() ?? []).filter((k) => keptMatches(k, props.filter)));
    const matched = () => props.narrowing && props.open && !props.soonOnly && rows().length > 0;
    createEffect(() => props.onMatch?.(matched()));
    const count = () => {
        const all = kept();
        if (all === null) return undefined;
        return props.narrowing ? t("vault.section.countOf", { shown: rows().length, total: all.length }) : String(all.length);
    };
    return (
        <>
            <Show when={!props.narrowing || matched()}>
                <VaultSectionBox id="kept" count={count()} open={props.open} onToggle={props.onToggle}>
                    <p class="warden-manager-summary">{t("vault.kept.about")}</p>
                    <Show when={error()}>
                        <div class="warden-manager-error">⚠ {error()}</div>
                    </Show>
                    <Show when={rows().length > 0} fallback={<div class="warden-section-stub">{kept() === null ? t("vault.list.loading") : t("vault.kept.none")}</div>}>
                        <KeptTable rows={rows()} onKey={(mode) => setKeyDialog(mode)} />
                    </Show>
                    <p class="warden-manager-footnote">{t("vault.kept.footnote")}</p>
                </VaultSectionBox>
            </Show>
            <Show when={keyDialog() === "backup"}>
                <VaultKeyBackupDialog
                    onClose={() => setKeyDialog(null)}
                    readable={keyRow()?.key_readable !== false}
                    home={keyRow()?.key_home ?? ""}
                />
            </Show>
            <Show when={keyDialog() === "restore"}>
                <VaultKeyRestoreDialog onClose={() => setKeyDialog(null)} />
            </Show>
        </>
    );
}
