// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The Vault's list: one long list of coloured sections, one per type of entry, under one filter that covers
// all of them (docs/specs/SPEC_VAULT_PANE_AGENTS_USE_SECRETS_UNSEEN_2026_10_19.md §5.8). After the types
// come what AgentMux keeps for itself, the Activity log and what was recently archived, folded until opened. `vault:section` no longer
// picks a tab: it names the section to open and scroll to.

import { createEffect, createMemo, createSignal, For, on, Show, type JSX } from "solid-js";

import { markPlace } from "@/app/deeplinks/place-mark";
import { Button, FilterInput } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import type { VaultSection } from "@/types/rpc/VaultSection";
import { VaultActivityLog } from "./vault-activity";
import { VaultArchived } from "./vault-archived";
import { VaultAgentUse } from "./vault-agent-use";
import { VaultNotices } from "./vault-notices";
import { VaultChangesStrip } from "./vault-changes";
import { isNarrowing, narrowedEntries, VaultEntries } from "./vault-entries";
import { expiryOf } from "./vault-format";
import { VaultKept } from "./vault-kept";
import { VaultKeyringLocked } from "./vault-keyring-locked";
import { VaultReview } from "./vault-review";
import type { VaultPaneSection } from "./vault-kinds";
import type { VaultViewModel } from "./vault-model";
import { vaultEntries, vaultLoading } from "./vault-store";

/** The types of entry, in the list's order. */
export const ENTRY_SECTIONS: VaultSection[] = ["personal", "cards", "api-keys", "logins", "notes"];

/** Which sections are folded, and the one the pane was asked to show: opened and scrolled to. */
function createSectionFolds(model: VaultViewModel, scroller: () => HTMLElement | undefined) {
    const [folded, setFolded] = createSignal<VaultPaneSection[]>(["kept", "activity", "archived", "review"]);
    const isOpen = (id: VaultPaneSection) => !folded().includes(id);
    const toggle = (id: VaultPaneSection) => setFolded((was) => (was.includes(id) ? was.filter((s) => s !== id) : [...was, id]));
    const open = (id: VaultPaneSection) => setFolded((was) => was.filter((s) => s !== id));
    // The request is taken off the pane once shown, so the same section can be asked for again (the default one too).
    createEffect(
        on(model.sectionAsked, (id) => {
            if (id === undefined) return;
            setFolded((was) => was.filter((s) => s !== id));
            queueMicrotask(() => scroller()?.querySelector<HTMLElement>(`[data-section="${id}"]`)?.scrollIntoView?.({ block: "start" }));
            model.setMeta({ "vault:section": null });
        })
    );
    return { isOpen, toggle, open };
}

/** `vault` narrows the list to one Vault (its id); empty shows every Vault's entries. */
export function VaultList(props: { model: VaultViewModel; vault?: string; onShowVault?: (vault: string) => void }): JSX.Element {
    const [filter, setFilter] = createSignal("");
    const [soonAsked, setSoonAsked] = createSignal(false);
    let scroller: HTMLDivElement | undefined;
    const folds = createSectionFolds(props.model, () => scroller);
    const entries = createMemo(() => (vaultEntries() ?? []).filter((e) => !props.vault || e.vault_id === props.vault));
    // Expiring soon is offered while something has a date, and means nothing once nothing has.
    const dated = createMemo(() => entries().some((e) => expiryOf(e.fields.expires) !== null));
    const soonOnly = () => soonAsked() && dated();
    const narrowing = () => isNarrowing(filter(), soonOnly());
    const found = createMemo(() => narrowedEntries(entries(), filter(), soonOnly()).length);
    /** Takes the person to an entry's row from the changes strip: the filter is cleared and its section opened, so the row is
     *  there, then it is scrolled to and marked (the mark a link to an entry leaves). */
    const showEntry = (entryId: string) => {
        const entry = (vaultEntries() ?? []).find((e) => e.id === entryId);
        if (!entry) return;
        setFilter("");
        setSoonAsked(false);
        folds.open(entry.section);
        // A list narrowed to another Vault has no such row: show the entry's own Vault.
        if (props.vault && entry.vault_id !== props.vault) props.onShowVault?.(entry.vault_id);
        requestAnimationFrame(() => requestAnimationFrame(() => {
            const row = [...(scroller?.querySelectorAll<HTMLElement>("[data-entry]") ?? [])].find((r) => r.dataset.entry === entryId);
            if (row) markPlace(row, { focus: true });
        }));
    };
    // A linked entry is revealed (vault-view.tsx): the list makes room for its row — the filter and
    // Expiring soon cleared, its section opened, and the entry's own Vault shown when another is
    // narrowed to — so the reveal can scroll to and mark it where it renders.
    createEffect(
        on(props.model.revealAtom, (asked) => {
            if (!asked) return;
            const entry = (vaultEntries() ?? []).find((e) => e.id === asked.entryId);
            if (!entry) return;
            setFilter("");
            setSoonAsked(false);
            folds.open(entry.section);
            if (props.vault && entry.vault_id !== props.vault) props.onShowVault?.(entry.vault_id);
        })
    );
    // An open Kept by AgentMux or Activity section can match the filter when no entry does.
    const [keptMatched, setKeptMatched] = createSignal(false);
    const [activityMatched, setActivityMatched] = createSignal(false);
    const [archivedMatched, setArchivedMatched] = createSignal(false);
    const note = () => {
        if (vaultEntries() === null) return vaultLoading() ? t("vault.list.loading") : null;
        if (narrowing()) return found() === 0 && !keptMatched() && !activityMatched() && !archivedMatched() ? t("vault.list.noMatch") : null;
        return entries().length === 0 ? t("vault.list.empty") : null;
    };
    return (
        <div class="vault-list">
            <div class="vault-list__bar">
                <FilterInput value={filter()} onInput={setFilter} placeholder={t("vault.list.filter")} class="vault-list__filter" />
                <Show when={dated()}>
                    <Button density="compact" icon="clock" pressed={soonAsked()} onClick={() => setSoonAsked(!soonAsked())}>
                        {t("vault.list.soon")}
                    </Button>
                </Show>
            </div>
            <VaultKeyringLocked shown={props.model.shown()} />
            <VaultChangesStrip onShowEntry={showEntry} />
            <VaultAgentUse />
            <VaultNotices />
            <div class="vault-list__sections" ref={scroller} aria-label={t("vault.list.sections")}>
                <Show when={note()}>{(text) => <div class="warden-section-stub vault-list__note">{text()}</div>}</Show>
                <For each={ENTRY_SECTIONS}>
                    {(s) => (
                        <VaultEntries section={s} vault={props.vault} filter={filter()} soonOnly={soonOnly()} open={folds.isOpen(s)} onToggle={() => folds.toggle(s)} />
                    )}
                </For>
                <VaultReview vault={props.vault} open={folds.isOpen("review")} onToggle={() => folds.toggle("review")} narrowing={narrowing()} onShowEntry={showEntry} />
                <VaultKept shown={props.model.shown()} open={folds.isOpen("kept")} onToggle={() => folds.toggle("kept")} filter={filter()} narrowing={narrowing()} soonOnly={soonOnly()} onMatch={setKeptMatched} />
                <VaultActivityLog
                    shown={props.model.shown()}
                    open={folds.isOpen("activity")}
                    onToggle={() => folds.toggle("activity")}
                    filter={filter()}
                    narrowing={narrowing()}
                    soonOnly={soonOnly()}
                    onMatch={setActivityMatched}
                />
                <VaultArchived vault={props.vault} open={folds.isOpen("archived")} onToggle={() => folds.toggle("archived")} filter={filter()} narrowing={narrowing()} soonOnly={soonOnly()} onMatch={setArchivedMatched} />
            </div>
        </div>
    );
}
