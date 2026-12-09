// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// GlobalMemoryTokenStrip — above Memory → Global's tiles: what every agent of
// one kind starts with, in tokens, split into Operator Config and Workspace,
// with the Host / Container toggle and the tile order, the largest entries'
// share, and which startup files carry it (SPEC_MEMORY_PANE_TOKENS_2026_10_15.md
// §5.2, §5.5).

import { For, Show, type JSX } from "solid-js";
import { t } from "@/app/i18n/i18n";
import { Rich } from "@/app/i18n/rich";
import { SegmentedControl } from "@/app/element/ui";
import { topContributors, topContributorsLabel } from "@/app/view/native-memory/memory-aggregates";
import { shareLabel, tokensLabel, tokensTitle, TOKEN_ESTIMATE_NOTE } from "@/app/view/native-memory/memory-tokens";
import { agentKindLabel, type AgentKind, type GlobalBundleViewModel } from "./global-bundle-model";
import { tip } from "@/app/element/tip";

const kinds = (): { value: AgentKind; label: string }[] => [
    { value: "host", label: t("globalMemory.strip.native") },
    { value: "container", label: t("globalMemory.strip.container") },
];

type Order = "injection" | "largest";
const orders = (): { value: Order; label: string }[] => [
    { value: "injection", label: t("globalMemory.strip.injection") },
    { value: "largest", label: t("globalMemory.strip.largest") },
];

export function GlobalMemoryTokenStrip(props: { model: GlobalBundleViewModel }): JSX.Element {
    const m = props.model;
    const parts = () => {
        const totals = m.deliveredTotalsAtom();
        if (!totals) return [];
        return [
            { key: "system", label: t("globalMemory.strip.operatorConfig"), tokens: totals.system },
            { key: "workspace", label: t("globalMemory.strip.workspace"), tokens: totals.workspace },
        ].filter((p) => p.tokens > 0);
    };
    const top = () => topContributors((m.deliveredAtom() ?? []).map((s) => s.tokens_est));
    const files = () => m.filenameGroupsAtom();
    const filesTitle = () =>
        [
            ...files().map((g) => `${g.filename}: ${g.providerNames.join(", ")}`),
            ...(m.noFileProvidersAtom().length ? [t("globalMemory.strip.noStartupFile", { providers: m.noFileProvidersAtom().join(", ") })] : []),
        ].join("\n");

    return (
        <div class="global-memory-token-strip" data-testid="global-memory-token-strip">
            <div class="global-memory-token-strip-head">
                <Show
                    when={m.deliveredTotalsAtom()}
                    fallback={<span class="global-memory-token-strip-total">{t("globalMemory.strip.counting")}</span>}
                >
                    {(totals) => (
                        <span class="global-memory-token-strip-total" {...tip(tokensTitle(totals().total))}>
                            <Rich
                                k="globalMemory.strip.startsWith"
                                params={{ kind: agentKindLabel(m.agentKindAtom()), tokens: tokensLabel(totals().total) }}
                            />
                        </span>
                    )}
                </Show>
                <span class="global-memory-token-strip-toggles">
                    <SegmentedControl
                        density="compact"
                        ariaLabel={t("globalMemory.strip.kindAria")}
                        options={kinds()}
                        value={m.agentKindAtom()}
                        onChange={(kind) => m.setAgentKind(kind)}
                    />
                    <SegmentedControl
                        density="compact"
                        ariaLabel={t("globalMemory.strip.orderAria")}
                        options={orders()}
                        value={m.largestFirstAtom() ? "largest" : "injection"}
                        onChange={(order) => m.setLargestFirst(order === "largest")}
                    />
                </span>
            </div>
            <Show when={parts().length > 0}>
                <div class="global-memory-token-strip-bar" aria-hidden="true">
                    <For each={parts()}>
                        {(p) => (
                            <span
                                class={`global-memory-token-strip-segment global-memory-token-strip-segment--${p.key}`}
                                style={{ "flex-grow": p.tokens }}
                            />
                        )}
                    </For>
                </div>
                <div class="global-memory-token-strip-legend" {...tip(TOKEN_ESTIMATE_NOTE)}>
                    <For each={parts()}>
                        {(p) => (
                            <span class={`global-memory-token-strip-key global-memory-token-strip-key--${p.key}`}>
                                {p.label} {tokensLabel(p.tokens)} ({shareLabel(p.tokens, m.deliveredTotalsAtom()?.total ?? 0)})
                            </span>
                        )}
                    </For>
                    <Show when={top()}>
                        {(contrib) => (
                            <span class="global-memory-token-strip-top" data-testid="global-memory-token-strip-top">
                                {topContributorsLabel(contrib(), t("globalMemory.strip.entries"), t("globalMemory.strip.of"))}
                            </span>
                        )}
                    </Show>
                </div>
            </Show>
            {/* Only once srv says something is delivered: the file names come from
                the provider catalog, which says nothing about delivery. */}
            <Show when={files().length > 0 && (m.deliveredTotalsAtom()?.count ?? 0) > 0}>
                <div class="global-memory-token-strip-files" {...tip(filesTitle())} data-testid="global-memory-token-strip-files">
                    {t("globalMemory.strip.sentIn", { files: files().map((g) => g.filename).join(", ") })}
                    <Show when={m.noFileProvidersAtom().length > 0}>
                        {" "}{t("globalMemory.strip.notSent", { providers: m.noFileProvidersAtom().join(", ") })}
                    </Show>
                </div>
            </Show>
        </div>
    );
}
