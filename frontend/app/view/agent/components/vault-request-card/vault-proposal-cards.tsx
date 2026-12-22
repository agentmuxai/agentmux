// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * An agent's proposal to change where a login is offered (its site, realm or proxy), as a card in that agent's own pane, above
 * the composer, like its Vault requests (docs/specs/SPEC_VAULT_PANE_READABILITY_COLOUR_ESSENTIALS_AND_INSTANT_DETAILS_2026_12_05.md
 * §4.5). The card is drawn from srv's own record of the proposal, which names the pane that asked, never from the transcript, and
 * goes when srv's list no longer has it: accepted, dismissed, replaced by a newer proposal for the same field, or timed out. The
 * agent's words (its name, the login's label, the place it asks for, its reason) are cut (`CLIP`) and marked as the agent's. The
 * card is also the pane's "waiting for you": its tone, tab badge, Swarm chip and notification, as srv raises none for a proposal.
 * Where the pane is not on screen the strip in the Vault pane is where it is answered, with the same two buttons.
 * Nothing here is a value: a proposal is a place, shown as text.
 */

import { createEffect, createRoot, on, Show, type JSX } from "solid-js";
import { promptClassOf } from "@/app/element/ui/prompt-class";
import { PromptHeader } from "@/app/element/ui/PromptFrame";

import { Button } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import { onMuxEvent } from "@/app/store/mps";
import { WpsEvent } from "@/app/store/mps-events";
import { paneRequests, type PaneRequestHandle, type PaneRequestProps } from "@/app/store/pane-requests";
import { CLIP, clip } from "@/app/view/vault/vault-clip";
import { OriginText, OriginWarnings } from "@/app/view/vault/vault-origin";
import { acceptProposal, dismissProposal, followVault, refreshChanges, vaultAvailable, vaultChanges } from "@/app/view/vault/vault-store";
import { Clipped } from "@/app/view/vault/vault-use-question";
import type { AgentChange } from "@/types/rpc/AgentChange";
import { createCardAnswer } from "../ask-feed";
import "./vault-request-card.scss";

export interface ProposalCardProps extends PaneRequestProps {
    change: AgentChange;
}

/** The proposals that name the pane they were asked in, one card each. */
export function paneProposals(changes: AgentChange[] | null | undefined): AgentChange[] {
    return (changes ?? []).filter((c) => c.kind === "proposal" && !!c.proposal?.pane);
}

/** What makes a proposal the same one: a newer proposal for the same field has a new time, and so a new card. */
export const proposalKey = (c: AgentChange): string => `${c.entry_id}:${c.proposal?.field}:${c.proposal?.at}`;

/** A place: a site is shown whole, as an address that wraps; the other fields are the agent's words, cut like any. */
function Place(props: { text: string; whole: boolean }): JSX.Element {
    return (
        <Show when={props.whole} fallback={<Clipped text={props.text} max={CLIP.label} />}>
            <OriginText value={props.text} />
        </Show>
    );
}

/** The question: who asks to change what, what the place is now and what it would be, and the two answers. */
export function ProposalCard(props: ProposalCardProps): JSX.Element {
    const { busy, error, answer } = createCardAnswer(() => props.close());
    const c = () => props.change;
    const p = () => c().proposal!;
    const nothing = () => t("vault.changes.nothing");
    const isSite = () => p().field === "site" || p().field === "also_sites";
    const title = () => t("vault.proposalCard.title", { agent: clip(c().agent, CLIP.name), field: p().field, label: clip(c().entry_label, CLIP.label) });
    return (
        <section class="vault-request-card" data-prompt-class={promptClassOf("vault.proposal")} aria-label={title()} data-testid="vault-proposal-card">
            <PromptHeader class={promptClassOf("vault.proposal")} />
            <h3 class="vault-request-card-title">{title()}</h3>
            <div class="vault-request-card-body">
                <p data-testid="vault-proposal-now">
                    <strong>{t("vault.proposalCard.now")}:</strong> <Place text={p().current || nothing()} whole={isSite() && !!p().current} />
                </p>
                <p data-testid="vault-proposal-after">
                    <strong>{t("vault.proposalCard.after")}:</strong> <Place text={p().value || nothing()} whole={isSite() && !!p().value} />
                </p>
                <Show when={isSite()}>
                    <OriginWarnings value={p().value} context={{ current: p().current, label: c().entry_label }} />
                </Show>
                <Show when={c().reason}>
                    <p data-testid="vault-proposal-reason">
                        {t("vault.proposalCard.reason", { agent: clip(c().agent, CLIP.name) })} <Clipped text={c().reason} max={CLIP.agent_reason} />
                    </p>
                </Show>
                <p class="warden-manager-dim">{t("vault.proposalCard.note")}</p>
                <Show when={error()}>
                    <p role="alert">{error()}</p>
                </Show>
            </div>
            <div class="vault-request-card-actions">
                <Button tone="quiet" disabled={busy()} onClick={() => answer(() => dismissProposal(c().entry_id, p().field, p().at))} data-testid="vault-proposal-dismiss">
                    {t("vault.changes.dismiss")}
                </Button>
                <Button tone="accent" busy={busy()} onClick={() => answer(() => acceptProposal(c().entry_id, p().field, p().at))} data-testid="vault-proposal-accept">
                    {t("vault.changes.accept")}
                </Button>
            </div>
        </section>
    );
}

function showCard(c: AgentChange): PaneRequestHandle {
    return paneRequests.push(c.proposal!.pane, {
        source: "vault-proposal",
        operatorOnly: true,
        Component: ProposalCard,
        props: { change: c },
        text: t("vault.proposalCard.title", { agent: clip(c.agent, CLIP.name), field: c.proposal!.field, label: clip(c.entry_label, CLIP.label) }),
        what: "asks to change where a login is offered",
        summary: clip(c.entry_label, CLIP.label),
    });
}

/** One card per proposal of srv's list that names a pane, for as long as the list has it. */
function follow(): void {
    const shown = new Map<string, { pane: string; card: PaneRequestHandle }>();
    createEffect(
        on(
            () => paneProposals(vaultChanges()),
            (items) => {
                const live = new Set(items.map(proposalKey));
                for (const [key, was] of shown) {
                    if (live.has(key)) continue;
                    was.card.close();
                    shown.delete(key);
                }
                for (const c of items) {
                    const key = proposalKey(c);
                    const was = shown.get(key);
                    if (was?.pane === c.proposal!.pane) continue;
                    was?.card.close();
                    shown.set(key, { pane: c.proposal!.pane, card: showCard(c) });
                }
            }
        )
    );
}

let started = false;

/** Shows every waiting proposal that names a pane as a card there. Call once per window. */
export function startVaultProposalCards(): void {
    if (started || !vaultAvailable()) return;
    started = true;
    followVault();
    createRoot(follow);
    // The list of changes needs no Vault key, so it is read when srv says the Vault changed and once at start, with no Vault view open.
    onMuxEvent(WpsEvent.Vault, () => void refreshChanges());
    void refreshChanges();
}

/** Tests only. */
export function __resetVaultProposalCards(): void {
    started = false;
}
