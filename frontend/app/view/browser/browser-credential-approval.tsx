// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// The saved-sign-in question, drawn inside the browser pane that asked.
// An agent's query skips anything marked data-operator-only, so Approve
// stays the person's. The password is never in this payload.

import { createSignal, For, onCleanup, onMount, Show, type JSX } from "solid-js";
import { ConfirmPanel } from "@/app/element/ui";
import { approvalWords } from "@/app/view/credential-approval/credential-approval-words";
import { getApi } from "@/util/app-api";

type Ask = {
    approval_id: string;
    block_id: string;
    origin: string;
    realm: string;
    is_proxy: boolean;
    masked_username: string;
    first_use: boolean;
    extra_site: boolean;
    saved_site: string;
};

function readAsk(value: unknown): Ask | null {
    if (!value || typeof value !== "object") return null;
    const v = value as Record<string, unknown>;
    if (typeof v.approval_id !== "string" || typeof v.block_id !== "string") return null;
    return {
        approval_id: v.approval_id,
        block_id: v.block_id,
        origin: typeof v.origin === "string" ? v.origin : "",
        realm: typeof v.realm === "string" ? v.realm : "",
        is_proxy: v.is_proxy === true,
        masked_username: typeof v.masked_username === "string" ? v.masked_username : "",
        first_use: v.first_use === true,
        extra_site: v.extra_site === true,
        saved_site: typeof v.saved_site === "string" ? v.saved_site : "",
    };
}

/** The question a clear takes off `blockId`: one naming another pane is not about this one. */
function clearedIn(value: unknown, blockId: string): string {
    if (!value || typeof value !== "object") return "";
    const v = value as { approval_id?: unknown; block_id?: unknown };
    if (typeof v.block_id === "string" && v.block_id !== blockId) return "";
    return typeof v.approval_id === "string" ? v.approval_id : "";
}

function watchAsks(blockId: string, add: (raw: unknown) => void, drop: (id: string) => void): void {
    let gone = false;
    const offs: Array<() => void> = [];
    onCleanup(() => {
        gone = true;
        for (const off of offs) off();
    });
    const arm = (p: Promise<() => void>) => {
        void p.then((off) => (gone ? off() : offs.push(off))).catch(() => {});
    };
    const pending = getApi().approvals.pendingCredential;
    if (typeof pending === "function") {
        void pending(blockId)
            .then((rows) => {
                if (Array.isArray(rows)) for (const row of rows) add(row);
            })
            .catch(() => {});
    }
    arm(getApi().listen("browser-pane-credential-approval", add));
    arm(getApi().listen("browser-pane-credential-approval-clear", (payload) => drop(clearedIn(payload, blockId))));
}

/** Saved-sign-in approval inside the pane that asked. Nothing, until one is open. */
export function BrowserCredentialApproval(props: { blockId: string }): JSX.Element {
    const [asks, setAsks] = createSignal<Ask[]>([]);
    const add = (raw: unknown) => {
        const ask = readAsk(raw);
        if (!ask || ask.block_id !== props.blockId) return;
        setAsks((cur) => (cur.some((a) => a.approval_id === ask.approval_id) ? cur : [...cur, ask]));
    };
    const drop = (id: string) => setAsks((cur) => cur.filter((a) => a.approval_id !== id));
    const decide = (id: string, approve: boolean) => {
        drop(id);
        void getApi().approvals.decideCredential(id, approve).catch(() => {});
    };
    onMount(() => watchAsks(props.blockId, add, drop));
    return (
        <Show when={asks().length > 0}>
            <div class="browser-credential-approval" data-operator-only="">
                <For each={asks()}>
                    {(ask) => {
                        const words = approvalWords({
                            origin: ask.origin,
                            realm: ask.realm,
                            isProxy: ask.is_proxy,
                            maskedUsername: ask.masked_username,
                            firstUse: ask.first_use,
                            extraSite: ask.extra_site,
                            savedSite: ask.saved_site,
                        });
                        return (
                            <ConfirmPanel
                                title={words.title}
                                confirmLabel={words.allow}
                                cancelLabel={words.deny}
                                onConfirm={() => decide(ask.approval_id, true)}
                                onCancel={() => decide(ask.approval_id, false)}
                            >
                                <p>{words.siteLine}</p>
                                <p>{words.body}</p>
                                <Show when={words.note}>
                                    <p>{words.note}</p>
                                </Show>
                            </ConfirmPanel>
                        );
                    }}
                </For>
            </div>
        </Show>
    );
}
