// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * An agent's Vault requests as cards in its own pane, docked above the composer
 * (docs/specs/SPEC_VAULT_REQUESTS_AS_CARDS_IN_THE_AGENT_PANE_2026_11_01.md §4):
 * a use of an entry (a fill, a command, a capture, a sign-in, a rotation) and a
 * request for a new entry. Each card is drawn from srv's own record of the
 * request, which names the pane that asked (`block_id`), never from anything in
 * the transcript, and goes when srv's list no longer has it. The tone, badges
 * and notification come from srv's attention event for the same pane, so a card
 * adds no wait of its own. A request with no pane on screen (a parked agent, a
 * closed window) is answered in the Vault pane's Requests list
 * (`vault/vault-requests-list.tsx`), which lists every request.
 */

import { createEffect, createRoot, on, Show, type JSX } from "solid-js";
import { promptClassOf } from "@/app/element/ui/prompt-class";
import { PromptHeader } from "@/app/element/ui/PromptFrame";

import { t } from "@/app/i18n/i18n";
import { tip } from "@/app/element/tip";
import { Button } from "@/app/element/ui";
import { openPaneModal, paneRequests, type PaneRequestHandle, type PaneRequestProps } from "@/app/store/pane-requests";
import { VaultEntryForm } from "@/app/view/vault/vault-entry-form";
import { vaultKind } from "@/app/view/vault/vault-kinds";
import { RequestDetails } from "@/app/view/vault/vault-request-details";
import { deepSeekKeyRequestIds, declineRequest, denyAllFrom, followVault, pendingFrom, refreshVaultRequests, vaultAvailable, vaultRequestAnswerable, vaultRequests, vaultUses } from "@/app/view/vault/vault-store";
import { CLIP, clip } from "@/app/view/vault/vault-clip";
import { Clipped, createUseAnswer, promptTitle, UseQuestion } from "@/app/view/vault/vault-use-question";
import type { UseRequest } from "@/types/rpc/UseRequest";
import type { VaultRequest } from "@/types/rpc/VaultRequest";
import { Slotted } from "./slotted";
import { startVaultProposalCards } from "./vault-proposal-cards";
import "./vault-request-card.scss";

function CardBody(props: { children: JSX.Element }): JSX.Element {
    return <div class="vault-request-card-body">{props.children}</div>;
}

function CardActions(props: { children: JSX.Element }): JSX.Element {
    return <div class="vault-request-card-actions">{props.children}</div>;
}

/** "Deny all from <agent>", while that agent waits on more than one request (spec §7). */
function DenyAll(props: { agent: string }): JSX.Element {
    return (
        <Show when={pendingFrom(props.agent) > 1}>
            <Button tone="danger" density="compact" class="vault-request-card-deny-all" onClick={() => denyAllFrom(props.agent)}>
                <Slotted k="vaultRequestCards.denyAll" params={{ n: pendingFrom(props.agent) }} slots={{ agent: () => <Clipped text={props.agent} max={CLIP.name} /> }} />
            </Button>
        </Show>
    );
}

/** An agent's use of an entry: the same question as the window's prompt, never
 *  taking the focus from the composer (spec §4.4). */
export function VaultUseCard(props: { use: UseRequest } & PaneRequestProps): JSX.Element {
    const answer = createUseAnswer(props.use, props.close);
    const title = promptTitle(props.use);
    const shown = promptTitle(props.use, true);
    return (
        <section class="vault-request-card" data-prompt-class={promptClassOf("vault.use")} aria-label={title}>
            {/* Saving a password the agent already changed allows nothing: its buttons answer "Save?". */}
            <PromptHeader class={promptClassOf("vault.use")} label={props.use.agent_typed ? t("vault.use.typed.header") : undefined} />
            {/* What a no costs comes before the question: in a short, zoomed pane the question alone can fill the card. */}
            <Show when={props.use.agent_typed}>
                <p class="vault-request-card-warning">{t("vault.use.typed.warning")}</p>
            </Show>
            <h3 class="vault-request-card-title" {...tip(shown === title ? undefined : title)}>
                {shown}
            </h3>
            <UseQuestion use={props.use} answer={answer} Body={CardBody} Actions={CardActions} warnedAbove />
            <DenyAll agent={props.use.agent} />
        </section>
    );
}

/** The entry's form for a request, covering only the agent's pane. */
function RequestForm(props: { request: VaultRequest } & PaneRequestProps): JSX.Element {
    const section = vaultKind(props.request.kind)?.section ?? "api-keys";
    return <VaultEntryForm target={{ mode: "new", section, request: props.request }} onClose={() => props.close()} />;
}

/** An agent's request for a new entry: what it asks for and why, in its words.
 *  "Add it" opens the form in the pane; the value is typed there, never here. */
export function VaultRequestCard(props: { request: VaultRequest } & PaneRequestProps): JSX.Element {
    const r = props.request;
    const kind = vaultKind(r.kind);
    return (
        <section class="vault-request-card" data-prompt-class={promptClassOf("vault.request")} aria-label={t("vaultRequestCards.askAria", { agent: r.agent, label: r.label })}>
            <PromptHeader class={promptClassOf("vault.request")} />
            <h3 class="vault-request-card-title">
                <Slotted
                    k="vaultRequestCards.askTitle"
                    params={{ kind: kind?.label ?? r.kind }}
                    slots={{
                        agent: () => <Clipped text={r.agent} max={CLIP.name} />,
                        label: () => (
                            <strong>
                                <Clipped text={r.label} max={CLIP.label} />
                            </strong>
                        ),
                    }}
                />
            </h3>
            <div class="vault-request-card-body">
                <RequestDetails request={r} />
                {r.why && (
                    <p>
                        <Slotted k="vaultRequestCards.reason" slots={{ agent: () => <Clipped text={r.agent} max={CLIP.name} /> }} />{" "}
                        <q class="vault-request-card-why">
                            <Clipped text={r.why} max={CLIP.reason} />
                        </q>
                    </p>
                )}
                <p class="warden-manager-dim">{t("vault.requestCard.newEntry")}</p>
            </div>
            <div class="vault-request-card-actions">
                <Button tone="quiet" onClick={() => declineRequest(r.id).catch(() => {})}>
                    {t("vaultRequestCards.notNow")}
                </Button>
                {/* A page with no host (a Headless instance) can answer the DeepSeek key's request and no other: its route
                    creates that one entry. Anything else waits for the desktop app rather than sending a value nowhere. */}
                {vaultAvailable() || deepSeekKeyRequestIds().includes(r.id) ? (
                    <Button tone="attention" onClick={() => openPaneModal(r.block_id || r.pane, RequestForm, { request: r }, { source: "vault-request-form", waits: false, operatorOnly: true })}>
                        {t("vaultRequestCards.addIt")}
                    </Button>
                ) : (
                    <span class="warden-manager-dim">{t("vaultRequestCards.needsDesktop")}</span>
                )}
            </div>
            <DenyAll agent={r.agent} />
        </section>
    );
}

/** Keeps one card per item of `list()` that names a pane, for as long as srv's
 *  list has it. A request from an agent no window shows names its pane too (`pane`): the card is there the moment the pane
 *  opens, and the Vault pane's list has the same request. An agent that starts again runs in a new pane: its card moves there. */
function follow<T extends { id: string; block_id: string; pane: string }>(list: () => T[], push: (item: T) => PaneRequestHandle): void {
    const shown = new Map<string, { pane: string; card: PaneRequestHandle }>();
    createEffect(
        on(list, (items) => {
            const live = new Set(items.map((x) => x.id));
            for (const [id, was] of shown) {
                if (live.has(id)) continue;
                was.card.close();
                shown.delete(id);
            }
            for (const item of items) {
                const pane = item.block_id || item.pane;
                const was = shown.get(item.id);
                if (!pane || was?.pane === pane) continue;
                was?.card.close();
                shown.set(item.id, { pane, card: push(item) });
            }
        })
    );
}

let started = false;

/** Shows every Vault request that names a pane as a card there. Call once per window. */
export function startVaultRequestCards(): void {
    if (started || !vaultRequestAnswerable()) return;
    started = true;
    followVault();
    createRoot(() => {
        // An agent's use of a secret (a fill, a capture, a sign-in) is answered through the host, so a page with no host
        // shows its card nowhere: only the requests are drawn there, and only the one its own route can answer.
        if (vaultAvailable()) {
            follow(vaultUses, (u) =>
                paneRequests.push(u.block_id || u.pane, { source: "vault-use", operatorOnly: true, what: "asks to use a secret", Component: VaultUseCard, props: { use: u }, summary: clip(u.entry_label, CLIP.label), deadlineMs: u.goes_ahead ? u.deadline_ms : undefined, waits: false })
            );
        }
        follow(vaultRequests, (r) => paneRequests.push(r.block_id || r.pane, { source: "vault-request", operatorOnly: true, Component: VaultRequestCard, props: { request: r }, summary: clip(r.label, CLIP.label), waits: false }));
    });
    // Requests made before this window started. Only the requests: reading the
    // entries could make the keychain ask the person at startup.
    void refreshVaultRequests();
    // An agent's proposal to change where a login is offered is a card in its pane too.
    startVaultProposalCards();
}

/** Tests only. */
export function __resetVaultRequestCards(): void {
    started = false;
}
