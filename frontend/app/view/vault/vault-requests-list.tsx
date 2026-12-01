// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The Vault pane's Requests list: every request waiting on the person, from
// every agent, with the same questions, answers and countdowns as the card in
// the asking agent's pane. The one place to answer a request whose agent has no
// pane on screen (docs/specs/SPEC_VAULT_REQUESTS_AS_CARDS_IN_THE_AGENT_PANE_2026_11_01.md §6, §7).

import { createEffect, createMemo, createSignal, For, Show, type Accessor, type JSX } from "solid-js";

import { tip } from "@/app/element/tip";
import { Button } from "@/app/element/ui";
import type { UseRequest } from "@/types/rpc/UseRequest";
import type { VaultRequest } from "@/types/rpc/VaultRequest";
import { errorText } from "./vault-action";
import { vaultKind } from "./vault-kinds";
import { declineRequest, denyAllFrom, pendingFrom, vaultRequests, vaultUses } from "./vault-store";
import { CLIP } from "./vault-clip";
import { Clipped, createUseAnswer, promptTitle, UseQuestion } from "./vault-use-question";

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
        >
            <h4 class="vault-use-item-title" {...tip(shown === title ? undefined : title)}>
                {shown}
            </h4>
            <UseQuestion use={props.use} answer={answer} Body={ItemBody} Actions={ItemActions} focus={false} />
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
    return (
        <div class="vault-request" classList={{ "is-focused": props.focused }} ref={scrollWhen(() => props.focused)} data-request={r.id}>
            <div class="vault-request-text">
                <strong>
                    <Clipped text={r.agent} max={CLIP.name} />
                </strong>{" "}
                asks for a {vaultKind(r.kind)?.label.toLowerCase() ?? r.kind}:{" "}
                <strong>
                    <Clipped text={r.label} max={CLIP.label} />
                </strong>
                <Show when={r.why}>
                    <div class="warden-manager-dim">
                        <Clipped text={r.why} max={CLIP.reason} />
                    </div>
                </Show>
            </div>
            <Button tone="attention" density="compact" onClick={() => props.onFill(r)}>
                Fill in
            </Button>
            <Button tone="quiet" density="compact" onClick={() => dismiss()}>
                Dismiss
            </Button>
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
    const several = createMemo(() => {
        const agents = new Map<string, string>();
        for (const a of [...vaultUses().map((u) => u.agent), ...vaultRequests().map((r) => r.agent)]) {
            if (!agents.has(a.toLowerCase())) agents.set(a.toLowerCase(), a);
        }
        return [...agents.values()].filter((a) => pendingFrom(a) > 1);
    });
    return (
        <Show when={vaultUses().length + vaultRequests().length > 0}>
            <div class="vault-requests" role="region" aria-label="Agents' requests">
                <For each={uses()}>{(u) => <VaultUseItem use={u} focused={isFocused(u.id)} />}</For>
                <For each={requests()}>
                    {(r) => <VaultRequestItem request={r} onFill={props.onFill} onError={setError} focused={isFocused(r.id)} />}
                </For>
                <Show when={several().length > 0}>
                    <div class="vault-requests-deny-all">
                        <For each={several()}>
                            {(agent) => (
                                <Button tone="danger" density="compact" onClick={() => denyAllFrom(agent)}>
                                    Deny all from <Clipped text={agent} max={CLIP.name} />
                                </Button>
                            )}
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
