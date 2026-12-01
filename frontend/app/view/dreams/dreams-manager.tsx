// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// DreamsManager: Memory → Dreams, the record of the passes that tidy what agents remember
// (docs/specs/SPEC_DREAMS_BACKGROUND_MEMORY_ORGANIZING_2026_11_27.md §9). Read-only: it lists the dreams, newest
// first, and opens one to show what it read and what it proposes per file. The record is the person's, so srv hands
// it to the AgentMux window only.
// reactive-coverage: one-shot nothing in srv changes the record until the runner exists (build step 2); the list is read each time the section is opened, and Load more continues it

import { createSignal, For, onMount, Show, type JSX } from "solid-js";
import { Button, EmptyState, Notice, PaneBody, PaneScroll, Pill, SectionHeader } from "@/app/element/ui";
import { formatLocale, t } from "@/app/i18n/i18n";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import type { DreamGetResult } from "@/types/rpc/DreamGetResult";
import type { DreamOpView } from "@/types/rpc/DreamOpView";
import type { DreamView } from "@/types/rpc/DreamView";
import { useAgentDefinitions } from "@/app/view/agent/components/AgentPicker";
import { diffLineClass, diffLines, lineDiff } from "@/app/view/memory-editor/line-diff";
import {
    appendPage,
    costOf,
    DREAMS_PAGE,
    filesTouched,
    find,
    HOLD_REASONS,
    listOf,
    nextCursor,
    OPS,
    sizeChange,
    STATES,
    TRIGGERS,
    usdText,
} from "./dreams-model";
import "./dreams-manager.scss";

const errorText = (e: unknown): string => (e instanceof Error ? e.message : String(e));

function CostText(props: { dream: DreamView }): JSX.Element {
    const cost = () => costOf(props.dream);
    return (
        <>
            <Show when={cost().kind !== "none"}>
                <span>
                    {t("memory.dreams.tokens", { input: props.dream.input_tokens, output: props.dream.output_tokens })}
                </span>
            </Show>
            <Show when={cost().kind === "usd"}>
                <span>{usdText(props.dream.cost_usd)}</span>
            </Show>
            <Show when={cost().kind === "quota"}>
                <span>{t("memory.dreams.costQuota")}</span>
            </Show>
        </>
    );
}

function OpView(props: { op: DreamOpView }): JSX.Element {
    const flags = () => listOf(props.op.flags);
    const merged = () => listOf(props.op.merged_from);
    const change = () => sizeChange(props.op);
    const opName = () => {
        const known = find(OPS, props.op.op);
        return known ? t(known.labelKey) : props.op.op;
    };
    return (
        <li class="dreams-op">
            <div class="dreams-op-head">
                <span class="dreams-op-kind">{opName()}</span>
                <span class="dreams-op-file">{props.op.filename}</span>
                <span class="dreams-op-size">{t("memory.dreams.sizeChange", { chars: change() > 0 ? `+${change()}` : String(change()) })}</span>
                <For each={flags()}>{(flag) => <Pill tone="warn">{flag}</Pill>}</For>
            </div>
            <Show when={merged().length > 0}>
                <div class="dreams-op-merged">{t("memory.dreams.mergedFrom", { files: merged().join(", ") })}</div>
            </Show>
            <Show when={props.op.reason}>
                <p class="dreams-op-reason">{props.op.reason}</p>
            </Show>
            <pre class="dreams-op-diff">
                <For each={diffLines(lineDiff(props.op.base_text, props.op.new_text))}>
                    {(line) => <div class={diffLineClass(line)}>{line || " "}</div>}
                </For>
            </pre>
        </li>
    );
}

function DreamDetail(props: { id: string }): JSX.Element {
    const [got, setGot] = createSignal<DreamGetResult | null>(null);
    const [error, setError] = createSignal<string | null>(null);
    onMount(() => {
        RpcApi.DreamGetCommand(TabRpcClient, { id: props.id }).then(setGot, (e) => setError(errorText(e)));
    });
    return (
        <div class="dreams-detail">
            <Show when={error()}>
                <Notice tone="danger">{t("memory.dreams.loadError", { error: error() })}</Notice>
            </Show>
            <Show when={got()}>
                {(g) => (
                    <>
                        <Show when={g().dream.error}>
                            <Notice tone="danger">{g().dream.error}</Notice>
                        </Show>
                        <Show when={g().ops.length === 0 && !g().dream.error}>
                            <p class="dreams-detail-none">{t("memory.dreams.noProposals")}</p>
                        </Show>
                        <Show when={g().ops.length > 0}>
                            <p class="dreams-detail-files">
                                {t("memory.dreams.files", { count: filesTouched(g().ops).length })}
                            </p>
                            <ul class="dreams-ops">
                                <For each={g().ops}>{(op) => <OpView op={op} />}</For>
                            </ul>
                        </Show>
                    </>
                )}
            </Show>
        </div>
    );
}

export function DreamsManager(): JSX.Element {
    const [dreams, setDreams] = createSignal<DreamView[]>([]);
    const [more, setMore] = createSignal<{ before_ms: number; before_id: string } | undefined>();
    const [loading, setLoading] = createSignal(true);
    const [error, setError] = createSignal<string | null>(null);
    const [open, setOpen] = createSignal<string | null>(null);
    const [agents] = useAgentDefinitions();

    const load = (cursor?: { before_ms: number; before_id: string }) => {
        setLoading(true);
        setError(null);
        RpcApi.DreamsListCommand(TabRpcClient, { limit: DREAMS_PAGE, ...cursor })
            .then(
                (r) => {
                    setDreams((list) => (cursor ? appendPage(list, r.dreams) : r.dreams));
                    setMore(nextCursor(r.dreams));
                },
                (e) => setError(errorText(e))
            )
            .finally(() => setLoading(false));
    };
    onMount(() => load());

    const whose = (d: DreamView): string => {
        if (d.memory_kind === "global") return t("memory.dreams.memory.global");
        const a = agents().find((x) => x.id === d.agent_id);
        return a?.name || a?.slug || d.agent_id;
    };
    const when = (ms: number): string => new Date(ms).toLocaleString(formatLocale());

    return (
        <PaneBody class="dreams-manager">
            <SectionHeader title={t("memory.dreams.title")} count={dreams().length} />
            <p class="dreams-explainer">{t("memory.dreams.explainer")}</p>
            <Show when={error()}>
                <Notice tone="danger">{t("memory.dreams.loadError", { error: error() })}</Notice>
            </Show>
            <PaneScroll>
                <Show when={!loading() && dreams().length === 0 && !error()}>
                    <EmptyState icon="moon">{t("memory.dreams.empty")}</EmptyState>
                </Show>
                <ul class="dreams-list">
                    <For each={dreams()}>
                        {(d) => {
                            const state = () => find(STATES, d.state);
                            const trigger = () => find(TRIGGERS, d.trigger_kind);
                            const hold = () => find(HOLD_REASONS, d.hold_reason);
                            return (
                                <li class="dreams-row" classList={{ "is-open": open() === d.id }}>
                                    <Button
                                        variant="row"
                                        class="dreams-row-head"
                                        pressed={open() === d.id}
                                        aria-expanded={open() === d.id}
                                        onClick={() => setOpen(open() === d.id ? null : d.id)}
                                    >
                                        <span class="dreams-row-when">{when(d.created_at_ms)}</span>
                                        <span class="dreams-row-whose">{whose(d)}</span>
                                        <span class="dreams-row-trigger">
                                            {trigger() ? t(trigger()!.labelKey) : d.trigger_kind}
                                        </span>
                                        <Pill tone={state()?.tone ?? "neutral"}>
                                            {state() ? t(state()!.labelKey) : d.state}
                                        </Pill>
                                        <span class="dreams-row-cost">
                                            <CostText dream={d} />
                                        </span>
                                    </Button>
                                    <Show when={d.state === "held" && d.hold_reason}>
                                        <div class="dreams-row-hold">
                                            {hold() ? t(hold()!.labelKey) : d.hold_reason}
                                        </div>
                                    </Show>
                                    <Show when={open() === d.id}>
                                        <DreamDetail id={d.id} />
                                    </Show>
                                </li>
                            );
                        }}
                    </For>
                </ul>
                <Show when={more()}>
                    {(cursor) => (
                        <Button density="compact" disabled={loading()} onClick={() => load(cursor())}>
                            {t("memory.dreams.loadMore")}
                        </Button>
                    )}
                </Show>
            </PaneScroll>
        </PaneBody>
    );
}

DreamsManager.displayName = "DreamsManager";
