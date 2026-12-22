// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Which agents have used the Vault lately, and the person's switch for each
// (docs/specs/SPEC_VAULT_AGENTS_USE_SECRETS_WITHOUT_APPROVAL_RECORDED_2026_12_14.md §5.4). A quiet strip under the changes
// strip: a count, and behind Review one row per agent with Turn off or Turn back on. An agent that is off has its next use
// refused; nothing here asks the person anything. The rows hold no secret: the agent's id, how many lines it wrote, and when.

import { createMemo, createResource, createSignal, For, Show, type JSX } from "solid-js";

import { Button } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import { createAsyncAction } from "./vault-action";
import { formatWhen } from "./vault-format";
import { loadAgentUse, turnAgentOff, turnAgentOn, type AgentUse } from "./vault-store";

/** The agents the person turned off, for every entry or for some. */
export function offCount(agents: AgentUse[] | null | undefined): number {
    return (agents ?? []).filter((a) => a.off || a.off_entries.length > 0).length;
}

/** What an agent did lately, in words: "12 lines about 3 entries, 5 min ago", or that it wrote none. */
export function usedSentence(a: AgentUse): string {
    if (a.lines === 0) return t("vault.agentUse.noLines");
    return t(a.lines === 1 ? "vault.agentUse.linesOne" : "vault.agentUse.linesMany", { lines: a.lines, entries: a.entries, when: formatWhen(a.last_at) });
}

function AgentRow(props: { agent: AgentUse; busy: boolean; run: (what: () => Promise<unknown>) => void }): JSX.Element {
    const a = () => props.agent;
    return (
        <li class="vault-change" data-agent={a().agent} data-off={a().off ? "" : undefined}>
            <div class="vault-change__what">
                {a().off ? t("vault.agentUse.isOff", { agent: a().agent }) : a().agent}
                <span class="warden-manager-dim"> · {usedSentence(a())}</span>
            </div>
            <div class="vault-change__actions">
                <Show
                    when={a().off}
                    fallback={
                        <Button density="compact" disabled={props.busy} onClick={() => props.run(() => turnAgentOff(a().agent))}>
                            {t("vault.agentUse.turnOff")}
                        </Button>
                    }
                >
                    <Button density="compact" tone="accent" disabled={props.busy} onClick={() => props.run(() => turnAgentOn(a().agent))}>
                        {t("vault.agentUse.turnOn")}
                    </Button>
                </Show>
            </div>
            <For each={a().off_entries}>
                {(e) => (
                    <div class="vault-change__reason">
                        {t("vault.agentUse.offForEntry", { label: e.label || e.id })}{" "}
                        <Button density="compact" disabled={props.busy} onClick={() => props.run(() => turnAgentOn(a().agent, e.id))}>
                            {t("vault.agentUse.turnOn")}
                        </Button>
                    </div>
                )}
            </For>
        </li>
    );
}

/** The strip: hidden while no agent has used the Vault in the last week and none is off. */
export function VaultAgentUse(): JSX.Element {
    const [agents, { refetch }] = createResource(() => loadAgentUse().catch((): AgentUse[] => []));
    const [open, setOpen] = createSignal(false);
    const action = createAsyncAction();
    const { busy, error } = action;
    const run = (what: () => Promise<unknown>) =>
        void action.run(async () => {
            await what();
            await refetch();
        });
    const list = createMemo(() => agents() ?? []);
    return (
        <Show when={list().length > 0}>
            <section class="vault-changes" data-tone="info" aria-label={t("vault.agentUse.label")}>
                <div class="vault-changes__bar" role="status">
                    <span class="vault-changes__group" data-tone="info">
                        <span class="vault-changes__count">{list().length}</span> {list().length === 1 ? t("vault.agentUse.agentOne") : t("vault.agentUse.agentMany")}
                    </span>
                    <Show when={offCount(list()) > 0}>
                        <span class="vault-changes__group" data-tone="needs">
                            <span class="vault-changes__count">{offCount(list())}</span> {t("vault.agentUse.offWord")}
                        </span>
                    </Show>
                    <Button density="compact" pressed={open()} aria-expanded={open()} onClick={() => setOpen(!open())}>
                        {t("vault.agentUse.review")}
                    </Button>
                </div>
                <Show when={error()}>
                    {(message) => (
                        <div class="warden-manager-error" role="alert">
                            ⚠ {message()}
                        </div>
                    )}
                </Show>
                <Show when={open()}>
                    <div class="vault-change__reason warden-manager-dim">{t("vault.agentUse.routeKey")}</div>
                    <ul class="vault-changes__list">
                        <For each={list()}>{(a) => <AgentRow agent={a} busy={busy()} run={run} />}</For>
                    </ul>
                </Show>
            </section>
        </Show>
    );
}
