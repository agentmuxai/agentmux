// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// DreamsManager: Memory → Dreams, the record of the passes that tidy what agents remember
// (docs/specs/SPEC_DREAMS_BACKGROUND_MEMORY_ORGANIZING_2026_11_27.md §9). It lists the dreams, newest first, and opens
// one to show what it read and what it proposes per file; a ready dream is applied or rejected there, and an applied
// one reverted. The record is the person's, so srv hands it to the AgentMux window only.
// reactive-coverage: one-shot nothing in srv announces a change of the record yet (the runner is not built); the list is read each time the section is opened, Load more continues it, and a decision made here updates its own row

import { createSignal, For, onCleanup, onMount, Show, type JSX } from "solid-js";
import { Button, EmptyState, Notice, PaneBody, PaneScroll, Pill, SectionHeader } from "@/app/element/ui";
import { formatLocale, t } from "@/app/i18n/i18n";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import type { DreamDecisionResult } from "@/types/rpc/DreamDecisionResult";
import type { DreamGetResult } from "@/types/rpc/DreamGetResult";
import type { DreamOpView } from "@/types/rpc/DreamOpView";
import type { DreamView } from "@/types/rpc/DreamView";
import { useAgentDefinitions } from "@/app/view/agent/components/AgentPicker";
import { diffLineClass, diffLines, lineDiff } from "@/app/view/memory-editor/line-diff";
import {
    appendPage,
    costOf,
    decisionsFor,
    dreamableAgents,
    errorText,
    type Decision,
    DREAMS_PAGE,
    filesTouched,
    find,
    HOLD_REASONS,
    hasOpenDream,
    listOf,
    mergeFresh,
    nextCursor,
    OPS,
    REFRESH_MS,
    sizeChange,
    skippedWhy,
    STATES,
    TRIGGERS,
    usdText,
} from "./dreams-model";
import { DreamControls } from "./dreams-controls";
import "./dreams-manager.scss";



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

const DECISION_LABELS: Record<Decision, string> = {
    apply: "memory.dreams.decision.apply",
    reject: "memory.dreams.decision.reject",
    revert: "memory.dreams.decision.revert",
};

/** Asks srv to carry out what the person decided; the answer says the dream's new state, or the files that stopped it. */
function decide(kind: Decision, id: string): Promise<DreamDecisionResult> {
    const cmd = { id };
    if (kind === "apply") return RpcApi.DreamApplyCommand(TabRpcClient, cmd);
    if (kind === "reject") return RpcApi.DreamRejectCommand(TabRpcClient, cmd);
    return RpcApi.DreamRevertCommand(TabRpcClient, cmd);
}

function DreamDetail(props: { dream: DreamView; state: string; onState: (state: string) => void }): JSX.Element {
    const [got, setGot] = createSignal<DreamGetResult | null>(null);
    const [error, setError] = createSignal<string | null>(null);
    const [deciding, setDeciding] = createSignal<Decision | null>(null);
    const [stale, setStale] = createSignal<string[]>([]);
    const [failed, setFailed] = createSignal<string | null>(null);
    onMount(() => {
        RpcApi.DreamGetCommand(TabRpcClient, { id: props.dream.id }).then(setGot, (e) => setError(errorText(e)));
    });
    const choose = (kind: Decision) => {
        setDeciding(kind);
        setFailed(null);
        setStale([]);
        decide(kind, props.dream.id)
            .then(
                (r) => {
                    setStale(r.stale);
                    props.onState(r.state);
                    // The operations carry what each one wrote once it is applied: read the dream again.
                    // A re-read that fails is shown too: the row says the new state, and the operations are the old ones.
                    return RpcApi.DreamGetCommand(TabRpcClient, { id: props.dream.id }).then(setGot, (e) => setError(errorText(e)));
                },
                (e) => setFailed(t("memory.dreams.decision.failed", { what: t(DECISION_LABELS[kind]).toLowerCase(), error: errorText(e) }))
            )
            .finally(() => setDeciding(null));
    };
    return (
        <div class="dreams-detail">
            <Show when={error()}>
                <Notice tone="danger">{t("memory.dreams.loadError", { error: error() })}</Notice>
            </Show>
            <Show when={failed()}>
                <Notice tone="danger">{failed()}</Notice>
            </Show>
            <Show when={stale().length > 0}>
                <Notice tone="warning">{t("memory.dreams.decision.stale", { files: stale().join(", ") })}</Notice>
            </Show>
            <Show when={decisionsFor({ state: props.state, memory_kind: props.dream.memory_kind }).length > 0}>
                <div class="dreams-decisions">
                    <For each={decisionsFor({ state: props.state, memory_kind: props.dream.memory_kind })}>
                        {(kind) => (
                            <Button
                                density="compact"
                                tone={kind === "apply" ? "accent" : undefined}
                                busy={deciding() === kind}
                                disabled={deciding() !== null}
                                onClick={() => choose(kind)}
                            >
                                {t(DECISION_LABELS[kind])}
                            </Button>
                        )}
                    </For>
                </div>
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

/** One dream of the list: its head, why it is held, and the open detail. */
function DreamRow(props: {
    dream: DreamView;
    whose: string;
    when: string;
    state: string;
    open: boolean;
    onToggle: () => void;
    onState: (state: string) => void;
}): JSX.Element {
    const d = props.dream;
    const state = () => find(STATES, props.state);
    const trigger = () => find(TRIGGERS, d.trigger_kind);
    const hold = () => find(HOLD_REASONS, d.hold_reason);
    return (
        <li class="dreams-row" classList={{ "is-open": props.open }}>
            <Button
                variant="row"
                class="dreams-row-head"
                pressed={props.open}
                aria-expanded={props.open}
                onClick={props.onToggle}
            >
                <span class="dreams-row-when">{props.when}</span>
                <span class="dreams-row-whose">{props.whose}</span>
                <span class="dreams-row-trigger">{trigger() ? t(trigger()!.labelKey) : d.trigger_kind}</span>
                <Pill tone={state()?.tone ?? "neutral"}>{state() ? t(state()!.labelKey) : props.state}</Pill>
                <span class="dreams-row-cost">
                    <CostText dream={d} />
                </span>
            </Button>
            <Show when={props.state === "held" && d.hold_reason}>
                <div class="dreams-row-hold">
                    {hold()
                        ? t(hold()!.labelKey)
                        : skippedWhy(d.hold_reason) !== null
                          ? t("memory.dreams.hold.skipped", { why: skippedWhy(d.hold_reason) })
                          : d.hold_reason}
                </div>
            </Show>
            <Show when={props.open}>
                <DreamDetail dream={d} state={props.state} onState={props.onState} />
            </Show>
        </li>
    );
}

export function DreamsManager(): JSX.Element {
    const [dreams, setDreams] = createSignal<DreamView[]>([]);
    const [more, setMore] = createSignal<{ before_ms: number; before_id: string } | undefined>();
    const [loading, setLoading] = createSignal(true);
    const [error, setError] = createSignal<string | null>(null);
    const [open, setOpen] = createSignal<string | null>(null);
    // The state a decision made here left a dream in. The row keeps its object, so an open dream stays open.
    const [decided, setDecided] = createSignal<Record<string, string>>({});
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

    // A dream asked for runs on srv's own timer, a minute or so later: while one is queued or running, the first page
    // is read again quietly, so its row reaches Ready (and Apply appears) without the pane being opened again.
    const refreshOpen = () => {
        if (!hasOpenDream(dreams())) return;
        RpcApi.DreamsListCommand(TabRpcClient, { limit: DREAMS_PAGE }).then(
            (r) => setDreams((list) => mergeFresh(list, r.dreams)),
            () => {}
        );
    };
    const timer = setInterval(refreshOpen, REFRESH_MS);
    onCleanup(() => clearInterval(timer));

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
            <DreamControls agents={dreamableAgents(agents())} onQueued={() => load()} />
            <Show when={error()}>
                <Notice tone="danger">{t("memory.dreams.loadError", { error: error() })}</Notice>
            </Show>
            <PaneScroll>
                <Show when={!loading() && dreams().length === 0 && !error()}>
                    <EmptyState icon="moon">{t("memory.dreams.empty")}</EmptyState>
                </Show>
                <ul class="dreams-list">
                    <For each={dreams()}>
                        {(d) => (
                            <DreamRow
                                dream={d}
                                whose={whose(d)}
                                when={when(d.created_at_ms)}
                                state={decided()[d.id] ?? d.state}
                                open={open() === d.id}
                                onToggle={() => setOpen(open() === d.id ? null : d.id)}
                                onState={(state) => setDecided((m) => ({ ...m, [d.id]: state }))}
                            />
                        )}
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
