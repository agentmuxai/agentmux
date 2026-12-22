// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// DreamMetricsManager: Memory → Metrics (docs/specs/SPEC_POLLINATION_BETWEEN_AGENTS_AND_RETIRING_LOST_ONES_2026_12_14.md §7a.2):
// what each agent's memory holds, how much of it repeats, and what the Dreams passes did, as a swarm row and a sortable
// row per agent with a 7, 30 or 90 day trend. The counts are srv's daily snapshots; opening this calls no model.
// reactive-coverage: one-shot the snapshots are taken at most every few hours, so the view reads them when it opens, when the window changes and on Refresh

import { createMemo, createSignal, For, onMount, Show, type JSX } from "solid-js";
import { Button, EmptyState, Notice, PaneBody, PaneScroll, Pill, SectionHeader, SegmentedControl } from "@/app/element/ui";
import { tip } from "@/app/element/tip";
import { formatLocale, t } from "@/app/i18n/i18n";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import { openMemory } from "@/app/store/section-panes";
import { errorText, find, STATES } from "./dreams-model";
import {
    bytesText,
    countText,
    isWindow,
    parseMetrics,
    rowsOf,
    sortRows,
    sparkPath,
    type MetricsAnswer,
    type MetricsRow,
    type SeriesKey,
    type SortDir,
    type SortKey,
    type Window,
    WINDOWS,
} from "./dream-metrics-model";
import "./dream-metrics-manager.scss";

const SPARK_W = 56;
const SPARK_H = 14;

const COLUMNS: { key: SortKey; labelKey: string }[] = [
    { key: "name", labelKey: "memory.metrics.col.agent" },
    { key: "notes", labelKey: "memory.metrics.col.notes" },
    { key: "estTokens", labelKey: "memory.metrics.col.size" },
    { key: "duplicates", labelKey: "memory.metrics.col.duplicates" },
    { key: "stale", labelKey: "memory.metrics.col.stale" },
    { key: "refusedOps", labelKey: "memory.metrics.col.refusedOps" },
    { key: "passes", labelKey: "memory.metrics.col.passes" },
    { key: "tokens", labelKey: "memory.metrics.col.tokens" },
];

/** How the passes ended, as the Dreams list names them; only the kinds there were. */
const PASS_KINDS: { part: "applied" | "partly" | "refused" | "held" | "failed"; state: string }[] = [
    { part: "applied", state: "applied" },
    { part: "partly", state: "partly_applied" },
    { part: "refused", state: "refused" },
    { part: "held", state: "held" },
    { part: "failed", state: "failed" },
];

function Spark(props: { series: (number | null)[]; what: string }): JSX.Element {
    return (
        <svg
            class="metrics-spark"
            viewBox={`0 0 ${SPARK_W} ${SPARK_H}`}
            width={SPARK_W}
            height={SPARK_H}
            role="img"
            aria-label={t("memory.metrics.spark", { what: props.what, days: props.series.length })}
        >
            <path d={sparkPath(props.series, SPARK_W, SPARK_H)} />
        </svg>
    );
}

function Passes(props: { row: MetricsRow }): JSX.Element {
    return (
        <span class="metrics-passes">
            <Show when={props.row.passes.total > 0} fallback={<span class="metrics-none">{t("memory.metrics.noPasses")}</span>}>
                <For each={PASS_KINDS.filter((k) => props.row.passes[k.part] > 0)}>
                    {(k) => {
                        const state = find(STATES, k.state);
                        return (
                            <Pill tone={state?.tone ?? "neutral"}>
                                {props.row.passes[k.part]} {state ? t(state.labelKey) : k.state}
                            </Pill>
                        );
                    }}
                </For>
            </Show>
        </span>
    );
}

/** One row of the table: the swarm's or an agent's. */
function MetricsLine(props: { row: MetricsRow; swarm?: boolean }): JSX.Element {
    const r = () => props.row;
    const l = () => r().latest;
    const spark = (key: SeriesKey, what: string) => <Spark series={r().series[key]} what={what} />;
    return (
        <li class="metrics-row" classList={{ "is-swarm": props.swarm }}>
            <span class="metrics-name">{props.swarm ? t("memory.metrics.swarm") : r().name}</span>
            <span class="metrics-cell">
                <span class="metrics-main">
                    {l()?.notes ?? 0}
                    {spark("notes", t("memory.metrics.col.notes"))}
                </span>
            </span>
            <span class="metrics-cell">
                {t("memory.metrics.size", { bytes: bytesText(l()?.bytes ?? 0), tokens: countText(l()?.est_tokens ?? 0) })}
            </span>
            <span class="metrics-cell metrics-stack">
                <span class="metrics-main">
                    {(l()?.dup_within ?? 0) + (l()?.dup_across ?? 0)}
                    {spark("duplicates", t("memory.metrics.col.duplicates"))}
                </span>
                <span class="metrics-sub">{t("memory.metrics.duplicatesSplit", { within: l()?.dup_within ?? 0, across: l()?.dup_across ?? 0 })}</span>
            </span>
            <span class="metrics-cell">
                <span class="metrics-main">
                    {l()?.stale ?? 0}
                    {spark("stale", t("memory.metrics.col.stale"))}
                </span>
            </span>
            <span class="metrics-cell" {...tip(t("memory.metrics.refusedOpsTip"))}>
                {r().refusedOps}
            </span>
            <Passes row={r()} />
            <span class="metrics-cell">{t("memory.dreams.tokens", { input: countText(r().tokensIn), output: countText(r().tokensOut) })}</span>
            <span class="metrics-links">
                <Show when={!props.swarm}>
                    <Button density="compact" title={t("memory.metrics.openMemoryTip")} onClick={() => openMemory("personal", { agentId: r().id })}>
                        {t("memory.metrics.openMemory")}
                    </Button>
                </Show>
                <Button density="compact" title={t("memory.metrics.openDreamsTip")} onClick={() => openMemory("dreams")}>
                    {t("memory.metrics.openDreams")}
                </Button>
            </span>
        </li>
    );
}

/** The metrics table's state, load, sorting and row rendering helpers. */
function createMetricsState() {
    const [days, setDays] = createSignal<Window>(30);
    const [answer, setAnswer] = createSignal<MetricsAnswer | null>(null);
    const [loading, setLoading] = createSignal(true);
    const [error, setError] = createSignal<string | null>(null);
    const [sort, setSort] = createSignal<{ key: SortKey; dir: SortDir }>({ key: "name", dir: "asc" });
    // Only the newest request's answer is kept: a window changed twice quickly must not end on the first one's.
    let latest = 0;

    const load = (window: Window, refresh: boolean): Promise<void> => {
        const mine = ++latest;
        setLoading(true);
        setError(null);
        return RpcApi.DreamsMetricsCommand(TabRpcClient, { days: window, refresh })
            .then(
                (r) => {
                    if (mine === latest) setAnswer(parseMetrics(r.answer));
                },
                (e) => {
                    if (mine === latest) setError(errorText(e));
                }
            )
            .finally(() => {
                if (mine === latest) setLoading(false);
            });
    };
    onMount(() => void load(days(), false));

    const rows = createMemo(() => {
        const a = answer();
        if (!a) return null;
        const { swarm, agents } = rowsOf(a);
        return { swarm, agents: sortRows(agents, sort().key, sort().dir) };
    });
    const sortBy = (key: SortKey) =>
        // A new column starts with the biggest first (the name, A to Z); the same column again turns it round.
        setSort((s) => ({ key, dir: s.key === key ? (s.dir === "asc" ? "desc" : "asc") : key === "name" ? "asc" : "desc" }));
    const arrow = (key: SortKey) => (sort().key === key ? (sort().dir === "asc" ? " ▲" : " ▼") : "");
    const counted = () => {
        const at = answer()?.taken_at_ms;
        return at ? t("memory.metrics.counted", { when: new Date(at).toLocaleString(formatLocale()) }) : "";
    };
    return { days, setDays, loading, error, load, rows, sortBy, arrow, counted };
}

export function DreamMetricsManager(props: { embedded?: boolean } = {}): JSX.Element {
    const { days, setDays, loading, error, load, rows, sortBy, arrow, counted } = createMetricsState();

    const controls = (
        <>
            <SegmentedControl
                density="compact"
                ariaLabel={t("memory.metrics.window")}
                value={String(days())}
                options={WINDOWS.map((w) => ({ value: String(w), label: t(`memory.metrics.window${w}`) }))}
                onChange={(v) => {
                    const w = Number(v);
                    if (!isWindow(w)) return;
                    setDays(w);
                    void load(w, false);
                }}
            />
            <Button density="compact" busy={loading()} title={t("memory.metrics.refreshTip")} onClick={() => load(days(), true)}>
                {t("memory.metrics.refresh")}
            </Button>
        </>
    );
    const content = (embedded: boolean) => (
        <>
            <Show when={!embedded}>
                <p class="metrics-explainer">{t("memory.metrics.explainer")}</p>
            </Show>
            <Show when={counted()}>
                <p class="metrics-counted">{counted()}</p>
            </Show>
            <Show when={error()}>
                <Notice tone="danger">{t("memory.metrics.loadError", { error: error() })}</Notice>
            </Show>
            <div class="metrics-scroll">
                <Show when={!loading() && !error() && rows()?.agents.length === 0}>
                    <EmptyState icon="chart-line">{t("memory.metrics.empty")}</EmptyState>
                </Show>
                <Show when={rows()?.agents.length}>
                    <ul class="metrics-table">
                        <li class="metrics-row metrics-head">
                            <For each={COLUMNS}>
                                {(c) => (
                                    <Button
                                        variant="row"
                                        class="metrics-sort"
                                        title={t("memory.metrics.sortBy", { column: t(c.labelKey) })}
                                        onClick={() => sortBy(c.key)}
                                    >
                                        {t(c.labelKey)}
                                        {arrow(c.key)}
                                    </Button>
                                )}
                            </For>
                            <span />
                        </li>
                        <MetricsLine row={rows()!.swarm} swarm />
                        <For each={rows()!.agents}>{(row) => <MetricsLine row={row} />}</For>
                    </ul>
                </Show>
            </div>
        </>
    );

    if (props.embedded) {
        return (
            <div class="metrics-manager metrics-manager--embedded">
                <div class="metrics-toolbar">{controls}</div>
                {content(true)}
            </div>
        );
    }
    return (
        <PaneBody class="metrics-manager">
            <SectionHeader title={t("memory.metrics.title")} count={rows()?.agents.length}>
                {controls}
            </SectionHeader>
            <PaneScroll>{content(false)}</PaneScroll>
        </PaneBody>
    );
}

DreamMetricsManager.displayName = "DreamMetricsManager";
