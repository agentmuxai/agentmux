// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Uses of the Vault that stand out (docs/specs/SPEC_VAULT_AGENTS_USE_SECRETS_WITHOUT_APPROVAL_RECORDED_2026_12_14.md §4.3): an
// agent's first use of an entry, a burst of uses, a use from another host. A quiet strip under the agents strip, never a card:
// nothing waits for an answer. Each row has "This is fine" and "Turn off for this agent". The rows hold no secret: an agent,
// an entry's label, a time and a host.

import { createMemo, createResource, createSignal, For, Show, type JSX } from "solid-js";

import { Button } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import { createAsyncAction } from "./vault-action";
import { formatWhen } from "./vault-format";
import { loadUseNotices, noticeIsFine, turnAgentOff, type UseNotice } from "./vault-store";

/** What stood out, in words. */
export function noticeSentence(n: UseNotice): string {
    const common = { agent: n.agent, label: n.label || n.entry_id, when: formatWhen(n.at) };
    if (n.kind === "burst") return t("vault.notices.burst", { ...common, count: n.detail });
    if (n.kind === "host") return t("vault.notices.host", { ...common, host: n.detail });
    return t("vault.notices.first", common);
}

/** The strip: hidden while nothing stands out. */
export function VaultNotices(): JSX.Element {
    const [notices, { refetch }] = createResource(loadUseNotices);
    const [open, setOpen] = createSignal(false);
    const action = createAsyncAction();
    const { busy, error } = action;
    const run = (what: () => Promise<unknown>) =>
        void action.run(async () => {
            await what();
            await refetch();
        });
    const list = createMemo(() => (notices.error ? [] : notices() ?? []));
    return (
        <Show when={list().length > 0 || notices.error}>
            <section class="vault-changes" data-tone="info" aria-label={t("vault.notices.label")}>
                <div class="vault-changes__bar" role="status">
                    <span class="vault-changes__group" data-tone="needs">
                        <span class="vault-changes__count">{list().length}</span> {list().length === 1 ? t("vault.notices.countOne") : t("vault.notices.countMany")}
                    </span>
                    <Button density="compact" pressed={open()} aria-expanded={open()} onClick={() => setOpen(!open())}>
                        {t("vault.notices.review")}
                    </Button>
                </div>
                <Show when={error()}>
                    {(message) => (
                        <div class="warden-manager-error" role="alert">
                            ⚠ {message()}
                        </div>
                    )}
                </Show>
                <Show when={notices.error}>
                    {(message) => (
                        <div class="warden-manager-error" role="alert">
                            ⚠ {message()?.message ?? String(message())}
                        </div>
                    )}
                </Show>
                <Show when={open()}>
                    <ul class="vault-changes__list">
                        <For each={list()}>
                            {(n) => (
                                <li class="vault-change" data-kind={n.kind} data-agent={n.agent}>
                                    <div class="vault-change__what">{noticeSentence(n)}</div>
                                    <div class="vault-change__actions">
                                        <Button density="compact" disabled={busy()} onClick={() => run(() => noticeIsFine(n))}>
                                            {t("vault.notices.fine")}
                                        </Button>
                                        <Button density="compact" disabled={busy()} onClick={() => run(() => turnAgentOff(n.agent))}>
                                            {t("vault.notices.turnOff")}
                                        </Button>
                                    </div>
                                </li>
                            )}
                        </For>
                    </ul>
                </Show>
            </section>
        </Show>
    );
}
