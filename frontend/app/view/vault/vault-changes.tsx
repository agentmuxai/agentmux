// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// What an agent changed in the Vault that the person has not looked at: a quiet strip at the top of the entries list, and a
// list behind its Review button (docs/specs/SPEC_VAULT_AGENT_ADDS_AND_EDITS_WITHOUT_ASKING_2026_11_25.md §5). No card, no
// modal, no sound. An agent's words are shown as text, quoted and attributed, and decide nothing. Undo, Seen, Accept and
// Dismiss are the person's own actions; a removal is confirmed in the row, not in a modal.

import { createMemo, createSignal, For, Show, type JSX } from "solid-js";

import { Button } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import type { AgentChange } from "@/types/rpc/AgentChange";
import { createAsyncAction } from "./vault-action";
import { formatWhen } from "./vault-format";
import { OriginWarnings } from "./vault-origin";
import { acceptProposal, dismissProposal, markAllChangesSeen, markChangeSeen, undoChange, vaultChanges } from "./vault-store";

/** How many waiting proposals the strip opens on; the rest are one press away (spec §4.4). */
export const PROPOSALS_SHOWN = 2;

const isProposal = (c: AgentChange): boolean => c.kind === "proposal";

/** The proposals waiting for the person, the one an agent has waited on longest first. */
export function proposalsOf(changes: AgentChange[] | null | undefined): AgentChange[] {
    return (changes ?? []).filter(isProposal).sort((a, b) => (a.proposal?.at ?? a.at) - (b.proposal?.at ?? b.at));
}

/** Every change that is not a proposal: nothing to decide, only to look at. */
export function othersOf(changes: AgentChange[] | null | undefined): AgentChange[] {
    return (changes ?? []).filter((c) => !isProposal(c));
}

/** Whether a proposal on this entry waits for the person: its row says so (markOf has nothing for a proposal). */
export function proposalWaiting(entryId: string, changes: AgentChange[] | null | undefined = vaultChanges()): boolean {
    return (changes ?? []).some((c) => isProposal(c) && c.entry_id === entryId);
}

/** The words after the proposals' count: "1 proposal needs your answer". */
export function needsWords(count: number): string {
    return count === 1 ? t("vault.changes.needsOne") : t("vault.changes.needsMany");
}

/** The words after the other changes' count: "2 changes by agents". */
export function changesWords(count: number): string {
    return count === 1 ? t("vault.changes.changesOne") : t("vault.changes.changesMany");
}

/** What one change says, in words: who did what to which entry. The agent's reason is shown apart, quoted. */
export function changeSentence(c: AgentChange): string {
    const base = { agent: c.agent, label: c.entry_label };
    switch (c.kind) {
        case "added":
            return t("vault.changes.added", base);
        case "new value":
            return c.replaces_yours ? t("vault.changes.replacedYours", base) : t("vault.changes.newValue", base);
        case "changed details":
            return t("vault.changes.changed", { ...base, what: c.target });
        case "archived":
            return t("vault.changes.archived", base);
        case "proposal":
            return t("vault.changes.proposal", { ...base, field: c.proposal?.field ?? "", value: c.proposal?.value || t("vault.changes.nothing"), current: c.proposal?.current || t("vault.changes.nothing") });
        default:
            return t("vault.changes.changed", { ...base, what: c.target });
    }
}

/** The small mark on an entry's row: new, or changed by an agent, until the person has looked. */
export function markOf(entryId: string, changes: AgentChange[] = vaultChanges()): string | null {
    const mine = (changes ?? []).filter((c) => c.entry_id === entryId && c.kind !== "proposal");
    if (mine.length === 0) return null;
    return mine.some((c) => c.kind === "added") ? t("vault.changes.markNew") : t("vault.changes.markChanged", { agent: mine[0].agent });
}

function ChangeRow(props: { change: AgentChange; busy: boolean; run: (what: () => Promise<unknown>) => void; onShowEntry?: (entryId: string) => void }): JSX.Element {
    const c = () => props.change;
    const [confirming, setConfirming] = createSignal(false);
    const proposal = () => isProposal(c());
    // A row that can be accepted or undone is the person's to answer; it holds nothing else in the pane back.
    const persons = () => (proposal() || c().undo ? "" : undefined);
    return (
        <li class="vault-change" data-seq={c().seq} data-kind={c().kind} data-first={proposal() || c().replaces_yours ? "" : undefined} data-operator-only={persons()} data-operator-item={persons()}>
            <div class="vault-change__what">{changeSentence(c())}</div>
            {/* What the sentence says, as a before and after: for the eye, so a screen reader is not read it twice. */}
            <Show when={c().proposal}>
                {(p) => (
                    <div class="vault-change__diff" aria-hidden="true">
                        <span class="vault-change__from">{p().current || t("vault.changes.nothing")}</span>
                        <span class="vault-change__arrow">→</span>
                        <span class="vault-change__to">{p().value || t("vault.changes.nothing")}</span>
                    </div>
                )}
            </Show>
            {/* What is wrong with a proposed site, in words: never aria-hidden like the diff above. */}
            <Show when={c().proposal?.field === "site" ? c().proposal : undefined}>
                {(p) => <OriginWarnings value={p().value} context={{ current: p().current, label: c().entry_label }} />}
            </Show>
            <div class="vault-change__when warden-manager-dim">{formatWhen(c().at)}</div>
            <Show when={c().reason}>
                <p class="vault-change__reason">
                    <q>{c().reason}</q>
                </p>
            </Show>
            <div class="vault-change__actions">
                <Show
                    when={proposal()}
                    fallback={
                        <>
                            <Show when={c().undo && !confirming()}>
                                <Button density="compact" disabled={props.busy} onClick={() => (c().undo === "remove" ? setConfirming(true) : props.run(() => undoChange(c().seq)))}>
                                    {t("vault.changes.undo")}
                                </Button>
                            </Show>
                            <Show when={!confirming()}>
                                <Button density="compact" disabled={props.busy} onClick={() => props.run(() => markChangeSeen(c().seq))}>
                                    {t("vault.changes.seen")}
                                </Button>
                            </Show>
                        </>
                    }
                >
                    <Button density="compact" tone="accent" disabled={props.busy} onClick={() => props.run(() => acceptProposal(c().entry_id, c().proposal!.field, c().proposal!.at))}>
                        {t("vault.changes.accept")}
                    </Button>
                    <Button density="compact" disabled={props.busy} onClick={() => props.run(() => dismissProposal(c().entry_id, c().proposal!.field, c().proposal!.at))}>
                        {t("vault.changes.dismiss")}
                    </Button>
                </Show>
                <Show when={props.onShowEntry && !confirming() && c().kind !== "archived"}>
                    <Button density="compact" tone="quiet" icon="arrow-right" aria-label={t("vault.changes.showEntryLabel", { label: c().entry_label })} onClick={() => props.onShowEntry?.(c().entry_id)}>
                        {t("vault.changes.showEntry")}
                    </Button>
                </Show>
            </div>
            <Show when={confirming()}>
                <div class="vault-change__confirm" role="group" aria-label={t("vault.changes.removeAsk", { label: c().entry_label })}>
                    <span>{t("vault.changes.removeAsk", { label: c().entry_label })}</span>
                    <Button density="compact" disabled={props.busy} onClick={() => props.run(() => undoChange(c().seq))}>
                        {t("vault.changes.remove")}
                    </Button>
                    <Button density="compact" onClick={() => setConfirming(false)}>
                        {t("vault.changes.keep")}
                    </Button>
                </div>
            </Show>
        </li>
    );
}

/** The strip at the top of the entries list: nothing while there is nothing to look at. Proposals waiting for the person
 *  come first, open, each with Accept and Dismiss, in a warning band; the other changes are one count, with Review and
 *  Seen all on the bar (docs/specs/SPEC_VAULT_PANE_READABILITY_COLOUR_ESSENTIALS_AND_INSTANT_DETAILS_2026_12_05.md §4.4).
 *  `onShowEntry` takes the person to an entry's row. */
export function VaultChangesStrip(props: { onShowEntry?: (entryId: string) => void }): JSX.Element {
    const [open, setOpen] = createSignal(false);
    const [allProposals, setAllProposals] = createSignal(false);
    const action = createAsyncAction();
    const { busy, error } = action;
    // Answers nothing: a button here waits through `busy`, and a promise handed back would give it a spinner too.
    const run = (what: () => Promise<unknown>) => void action.run(what);
    const proposals = createMemo(() => proposalsOf(vaultChanges()));
    const others = createMemo(() => othersOf(vaultChanges()));
    const shownProposals = () => (allProposals() ? proposals() : proposals().slice(0, PROPOSALS_SHOWN));
    const hidden = () => proposals().length - PROPOSALS_SHOWN;
    return (
        <Show when={proposals().length + others().length > 0}>
            <section class="vault-changes" data-tone={proposals().length > 0 ? "needs" : "info"} aria-label={t("vault.changes.label")}>
                <div class="vault-changes__bar" role="status">
                    <Show when={proposals().length > 0}>
                        <span class="vault-changes__group" data-tone="needs">
                            <span class="vault-changes__count">{proposals().length}</span> {needsWords(proposals().length)}
                        </span>
                    </Show>
                    <Show when={others().length > 0}>
                        <span class="vault-changes__group" data-tone="info">
                            <span class="vault-changes__count">{others().length}</span> {changesWords(others().length)}
                        </span>
                        <Button density="compact" pressed={open()} aria-expanded={open()} onClick={() => setOpen(!open())}>
                            {t("vault.changes.review")}
                        </Button>
                        <Button density="compact" disabled={busy()} onClick={() => run(() => markAllChangesSeen())}>
                            {t("vault.changes.seenAll")}
                        </Button>
                    </Show>
                </div>
                <Show when={error()}>
                    {(message) => (
                        <div class="warden-manager-error" role="alert">
                            ⚠ {message()}
                        </div>
                    )}
                </Show>
                <Show when={proposals().length > 0}>
                    <ul class="vault-changes__list vault-changes__proposals" aria-label={t("vault.changes.proposalsLabel")}>
                        <For each={shownProposals()}>{(c) => <ChangeRow change={c} busy={busy()} run={run} onShowEntry={props.onShowEntry} />}</For>
                    </ul>
                    <Show when={hidden() > 0}>
                        <Button density="compact" tone="quiet" class="vault-changes__more" aria-expanded={allProposals()} onClick={() => setAllProposals(!allProposals())}>
                            {allProposals() ? t("vault.changes.showFewer") : t("vault.changes.showMore", { count: hidden() })}
                        </Button>
                    </Show>
                </Show>
                <Show when={open() && others().length > 0}>
                    <ul class="vault-changes__list">
                        <For each={others()}>{(c) => <ChangeRow change={c} busy={busy()} run={run} onShowEntry={props.onShowEntry} />}</For>
                    </ul>
                </Show>
            </section>
        </Show>
    );
}
