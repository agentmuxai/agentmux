// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The Vault pane's Requests list: every request waiting on the person, from
// every agent, with the same questions, answers and countdowns as the card in
// the asking agent's pane. The one place to answer a request whose agent has no
// pane on screen (docs/specs/SPEC_VAULT_REQUESTS_AS_CARDS_IN_THE_AGENT_PANE_2026_11_01.md §6, §7).
//
// Each card's answer is the person's own, so it is marked `data-operator-only`; `data-operator-item` beside it keeps the
// mark from holding the rest of the pane's keys.

import { createEffect, createMemo, createSignal, For, Show, type Accessor, type JSX } from "solid-js";

import { tip } from "@/app/element/tip";
import { Button, CloseButton } from "@/app/element/ui";
import type { UseRequest } from "@/types/rpc/UseRequest";
import type { VaultRequest } from "@/types/rpc/VaultRequest";
import { errorText } from "./vault-action";
import { vaultKind } from "./vault-kinds";
import { RequestDetails } from "./vault-request-details";
import { askerKey, declineRequest, denyAllFrom, pendingFrom, vaultRequests, vaultUses } from "./vault-store";
import { CLIP, clip } from "./vault-clip";
import { Clipped, createUseAnswer, promptTitle, UseQuestion } from "./vault-use-question";
import { t } from "@/app/i18n/i18n";
import { Rich } from "@/app/i18n/rich";

function ItemBody(props: { children: JSX.Element }): JSX.Element {
    return <div class="vault-use-item-body">{props.children}</div>;
}

function ItemActions(props: { children: JSX.Element }): JSX.Element {
    return <div class="vault-use-item-actions">{props.children}</div>;
}

/** A ref that scrolls its element into view while `when` holds (opened by openVaultAt). */
function scrollWhen(when: () => boolean): (el: HTMLElement) => void {
    return (el) => createEffect(() => when() && el.scrollIntoView?.({ block: "nearest" }));
}

/** An agent's use of an entry, asked here as in its pane. `close` runs once it
 *  is answered; the item itself goes when srv's list drops it. */
export function VaultUseItem(props: { use: UseRequest; close?: () => void; focused?: boolean }): JSX.Element {
    const answer = createUseAnswer(props.use, () => props.close?.());
    const title = promptTitle(props.use);
    const shown = promptTitle(props.use, true);
    return (
        <section
            class="vault-use-item"
            classList={{ "is-focused": !!props.focused }}
            ref={scrollWhen(() => !!props.focused)}
            role="group"
            aria-label={title}
            data-use={props.use.id}
            data-operator-only=""
            data-operator-item=""
        >
            <h4 class="vault-use-item-title" {...tip(shown === title ? undefined : title)}>
                {shown}
            </h4>
            <UseQuestion use={props.use} answer={answer} Body={ItemBody} Actions={ItemActions} />
        </section>
    );
}

/** An agent's ask for a new entry: Fill in opens the form, Dismiss declines it. */
function VaultRequestItem(props: {
    request: VaultRequest;
    onFill: (r: VaultRequest) => void;
    onError: (e: string | null) => void;
    focused: boolean;
}): JSX.Element {
    const r = props.request;
    const dismiss = async () => {
        try {
            await declineRequest(r.id);
            props.onError(null);
        } catch (e) {
            props.onError(errorText(e));
        }
    };
    const kind = () => vaultKind(r.kind)?.label ?? r.kind;
    const asked = (short: boolean) => ({ agent: short ? clip(r.agent, CLIP.name) : r.agent, kind: kind(), label: short ? clip(r.label, CLIP.label) : r.label });
    const cut = () => clip(r.agent, CLIP.name) !== r.agent || clip(r.label, CLIP.label) !== r.label;
    return (
        <div class="vault-request" classList={{ "is-focused": props.focused }} ref={scrollWhen(() => props.focused)} data-request={r.id} data-operator-only="" data-operator-item="">
            <div class="vault-request-text" {...tip(cut() ? t("vaultRequests.askedPlain", asked(false)) : undefined)}>
                <Rich k="vaultRequests.asked" params={asked(true)} />
                <RequestDetails request={r} />
                <Show when={r.why}>
                    <div class="warden-manager-dim">
                        <Clipped text={r.why} max={CLIP.reason} />
                    </div>
                </Show>
            </div>
            <Button tone="attention" density="compact" onClick={() => props.onFill(r)}>
                {t("vaultRequests.fillIn")}
            </Button>
            <CloseButton size="sm" text={t("vaultRequests.dismiss")} onClick={() => dismiss()} />
        </div>
    );
}

/** `list` keyed by id: each item keeps its first object, so its component (and what the
 *  person typed into it) lives across srv's refreshes, which send fresh objects. */
function byId<T extends { id: string }>(list: () => T[]): () => T[] {
    const kept = new Map<string, T>();
    return createMemo(() => {
        const items = list();
        const live = new Set(items.map((x) => x.id));
        for (const id of [...kept.keys()]) if (!live.has(id)) kept.delete(id);
        return items.map((x) => kept.get(x.id) ?? (kept.set(x.id, x), x));
    });
}

/** Every pending request, with "Deny all from <agent>" for an agent waiting on more than one.
 *  `focused` is the one the person was sent to (a parked agent's row, the status bar). */
export function VaultRequestsList(props: { onFill: (r: VaultRequest) => void; focused?: Accessor<string> }): JSX.Element {
    const [error, setError] = createSignal<string | null>(null);
    const isFocused = (id: string) => !!id && props.focused?.() === id;
    const uses = byId(vaultUses);
    const requests = byId(vaultRequests);
    const asked = (key: string) => [...vaultUses(), ...vaultRequests()].find((r) => askerKey(r) === key);
    /** The agents waiting on more than one, by [`askerKey`]. */
    const several = createMemo(() => {
        const keys = new Set([...vaultUses(), ...vaultRequests()].map(askerKey));
        return [...keys].filter((key) => pendingFrom(asked(key)!) > 1);
    });
    return (
        <Show when={vaultUses().length + vaultRequests().length > 0}>
            <div class="vault-requests" role="region" aria-label={t("vaultRequests.label")}>
                <For each={uses()}>{(u) => <VaultUseItem use={u} focused={isFocused(u.id)} />}</For>
                <For each={requests()}>
                    {(r) => <VaultRequestItem request={r} onFill={props.onFill} onError={setError} focused={isFocused(r.id)} />}
                </For>
                <Show when={several().length > 0}>
                    <div class="vault-requests-deny-all" data-operator-only="" data-operator-item="">
                        <For each={several()}>
                            {(key) => {
                                const of = asked(key)!;
                                return (
                                    <Button
                                        tone="danger"
                                        density="compact"
                                        onClick={() => denyAllFrom(of)}
                                        {...tip(clip(of.agent, CLIP.name) === of.agent ? undefined : of.agent)}
                                    >
                                        {t("vaultRequests.denyAll", { agent: clip(of.agent, CLIP.name) })}
                                    </Button>
                                );
                            }}
                        </For>
                    </div>
                </Show>
                <Show when={error()}>
                    <div class="warden-manager-error">⚠ {error()}</div>
                </Show>
            </div>
        </Show>
    );
}
