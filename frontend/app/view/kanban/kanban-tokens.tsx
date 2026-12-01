// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// A card's token line: how many tokens the task used, in which kinds. srv counts them (`card.tokens`); nothing here
// adds, estimates or prices anything, and an older srv with no field shows the drawer as it always did.

import { createSignal, createUniqueId, For, Show, type JSX } from "solid-js";

import { t as tr } from "@/app/i18n/i18n";
import { tip } from "@/app/element/tip";
import { Tabs, tabId, tabPanelId } from "@/app/element/ui";
import { formatTokens } from "@/app/view/audit/audit-shared";

import { COLUMNS, type ColumnId } from "./kanban-columns";
import { stageOfSource, type KanbanStage } from "./kanban-stages";
import type { KanbanCardFields, KanbanCardTokens, KanbanTokenPart, KanbanTokensDetail } from "./kanban-types";
import "./kanban-tokens.scss";

export interface TokenLineView {
    /** "No tokens counted yet" when srv counts for the task and has seen nothing; else the total in words. */
    total: string;
    /** The kinds, largest meaning first, only those with a count: "fresh input 80k". */
    kinds: string[];
    /** "cache hit 94%", empty when there was no input at all. */
    cacheHit: string;
    /** Notes under the line, each one named so nothing is hidden. */
    notes: string[];
    empty: boolean;
    final: boolean;
}

/** The token line of a card; null for an older srv, which sends no `tokens`. */
export function tokenLine(card: KanbanCardFields): TokenLineView | null {
    const k: KanbanCardTokens | undefined = card.tokens;
    if (!k) return null;
    const notes: string[] = [];
    if (k.after_release) {
        const after = k.closed_as === "cancelled" ? "kanban.tokens.afterCancelled" : k.closed_as === "failed" ? "kanban.tokens.afterFailed" : "kanban.tokens.afterRelease";
        notes.push(tr(after, { n: formatTokens(k.after_release) }));
    }
    if (k.not_measured?.length) notes.push(tr("kanban.tokens.notMeasured", { who: k.not_measured.join(", ") }));
    if (k.lower_bound) notes.push(tr("kanban.tokens.lowerBound"));
    // A task with no spend says only that: the lines about what is left out are for a figure that exists.
    if (k.calls > 0) notes.push(tr("kanban.tokens.overhead"));
    if (k.outside_review_rounds) notes.push(tr("kanban.tokens.outsideReview", { count: k.outside_review_rounds }));
    if (k.calls === 0) {
        return { total: tr("kanban.tokens.none"), kinds: [], cacheHit: "", notes, empty: true, final: k.final };
    }
    const kinds = (
        [
            ["kanban.tokens.freshInput", k.fresh_input],
            ["kanban.tokens.cacheRead", k.cache_read],
            ["kanban.tokens.cacheWrite", k.cache_write],
            ["kanban.tokens.output", k.output],
            ["kanban.tokens.thinking", k.thinking ?? 0],
        ] as const
    )
        .filter(([, n]) => n > 0)
        .map(([key, n]) => `${tr(key)} ${formatTokens(n)}`);
    const hit = k.cache_hit == null ? "" : tr("kanban.tokens.cacheHit", { pct: String(Math.round(k.cache_hit * 100)) });
    return {
        total: tr(k.lower_bound ? "kanban.tokens.totalAtLeast" : "kanban.tokens.total", { n: formatTokens(k.total) }),
        kinds,
        cacheHit: hit,
        notes,
        empty: false,
        final: k.final,
    };
}

/** A row of a breakdown: a name in words, its count and its share of the list. */
export interface TokenRow {
    key: string;
    label: string;
    total: number;
    pct: number;
}

const percentOf = (n: number, whole: number): number => (whole > 0 ? Math.round((n / whole) * 100) : 0);

/** The rows of `parts`, each with its share of the list's own sum (so the shares add up); the nameless ones are dropped. */
export function rowsOf(parts: readonly KanbanTokenPart[], label: (name: string) => string): TokenRow[] {
    const live = parts.filter((p) => p.total > 0);
    const whole = live.reduce((sum, p) => sum + p.total, 0);
    return live.map((p) => ({ key: p.name, label: label(p.name), total: p.total, pct: percentOf(p.total, whole) }));
}

/** A stage's source id in the board's own words: the name of the stage that shows it ("progress" is "In progress" on
 *  the default board, "Doing" on a board that renamed it); without the board's stages, the built-in column names. An
 *  unknown id stays as srv sent it. */
export function stageWords(id: string, stages?: readonly KanbanStage[]): string {
    const column = COLUMNS.find((c) => c.id === id);
    if (!column) return id;
    return stages?.length ? stageOfSource(stages, column.id as ColumnId).name : column.label;
}

const CAUSES: Record<string, string> = {
    user: "kanban.tokens.cause.user",
    broadcast: "kanban.tokens.cause.broadcast",
    agent: "kanban.tokens.cause.agent",
    service: "kanban.tokens.cause.service",
    schedule: "kanban.tokens.cause.schedule",
    task: "kanban.tokens.cause.task",
    supervisor: "kanban.tokens.cause.supervisor",
    system: "kanban.tokens.cause.system",
    tool: "kanban.tokens.cause.tool",
    rebuilt: "kanban.tokens.cause.rebuilt",
    compaction: "kanban.tokens.cause.compaction",
    subagent: "kanban.tokens.cause.subagent",
    unknown: "kanban.tokens.cause.unknown",
};

/** What made a call, in words: "tool:Read" is "a Read answer". */
export function causeWords(name: string): string {
    if (name.startsWith("tool:")) return tr("kanban.tokens.cause.toolNamed", { tool: name.slice(5) });
    const key = CAUSES[name];
    return key ? tr(key) : name;
}

/** The stacked bar's segments, one per stage that took tokens, in the board's stage order. */
export function stageBar(detail: KanbanTokensDetail, stages?: readonly KanbanStage[]): TokenRow[] {
    const order = COLUMNS.map((c) => c.id as string);
    const rank = (n: string) => {
        const i = order.indexOf(n);
        return i < 0 ? order.length : i;
    };
    return rowsOf([...detail.stages].sort((a, b) => rank(a.name) - rank(b.name)), (id) => stageWords(id, stages));
}

/** The "by kind" rows, from the card's own buckets. */
export function kindRows(k: KanbanCardTokens): TokenRow[] {
    return rowsOf(
        [
            { name: tr("kanban.tokens.freshInput"), total: k.fresh_input, calls: 0 },
            { name: tr("kanban.tokens.cacheRead"), total: k.cache_read, calls: 0 },
            { name: tr("kanban.tokens.cacheWrite"), total: k.cache_write, calls: 0 },
            { name: tr("kanban.tokens.output"), total: k.output, calls: 0 },
            { name: tr("kanban.tokens.thinking"), total: k.thinking ?? 0, calls: 0 },
        ],
        (n) => n
    );
}

/** The short "worth a look" list: only what srv counted above zero, each a sentence with its number. */
export function worthALook(detail: KanbanTokensDetail): string[] {
    const w = detail.waste;
    const out: string[] = [];
    if (w.rework_rounds > 0) out.push(tr("kanban.tokens.look.rework", { count: w.rework_rounds }));
    if (w.ci_rounds > 0) out.push(tr("kanban.tokens.look.ci", { count: w.ci_rounds }));
    if (w.repeated_reads > 0) out.push(tr("kanban.tokens.look.repeated", { count: w.repeated_reads }));
    if (w.compactions > 0) {
        out.push(tr("kanban.tokens.look.compactions", { count: w.compactions, pct: String(percentOf(w.rebuilt_tokens, w.total_tokens)) }));
    }
    const big = [...w.tools].filter((t) => t.largest > 0).sort((a, b) => b.largest - a.largest).slice(0, 3);
    if (big.length) out.push(tr("kanban.tokens.look.tools", { list: big.map((t) => `${t.tool} ${formatTokens(t.largest)}`).join(", ") }));
    return out;
}

export type TokenTab = "agents" | "kinds" | "causes";
const TAB_IDS: TokenTab[] = ["agents", "kinds", "causes"];

/** The drawer's Tokens section: the total, the kinds and the named notes; with the task's detail, the stage bar, the
 *  three breakdowns and the short list worth a look. */

export function DrawerTokens(props: { card: KanbanCardFields; detail?: KanbanTokensDetail | null; stages?: readonly KanbanStage[] }): JSX.Element {
    const [tab, setTab] = createSignal<TokenTab>("agents");
    const tabsId = `kanban-tokens-${createUniqueId()}`;
    const rows = (): TokenRow[] => {
        const d = props.detail;
        if (tab() === "kinds") return props.card.tokens ? kindRows(props.card.tokens) : [];
        if (!d) return [];
        return tab() === "agents" ? rowsOf(d.agents, (n) => n) : rowsOf(d.causes, causeWords);
    };
    return (
        <Show when={tokenLine(props.card)}>
            {(v) => (
                <div class="kanban-tokens" data-testid="kanban-tokens">
                    <div class="kanban-tokens__head">
                        <span class="kanban-tokens__total">{v().total}</span>
                        <Show when={v().final}>
                            <span class="kanban-tokens__final">{tr("kanban.tokens.final")}</span>
                        </Show>
                        <Show when={v().cacheHit}>
                            <span class="kanban-tokens__hit">{v().cacheHit}</span>
                        </Show>
                    </div>
                    <Show when={v().kinds.length > 0}>
                        <div class="kanban-tokens__kinds">
                            <For each={v().kinds}>{(kind) => <span>{kind}</span>}</For>
                        </div>
                    </Show>
                    <Show when={props.detail && !v().empty ? props.detail : null}>
                        {(d) => (
                            <>
                                <Show when={stageBar(d(), props.stages).length > 0}>
                                    <div class="kanban-tokens__bar" role="img" aria-label={tr("kanban.tokens.byStage")}>
                                        <For each={stageBar(d(), props.stages)}>
                                            {(seg) => (
                                                <span
                                                    class={`kanban-tokens__seg kanban-tokens__seg--${seg.key}`}
                                                    style={{ "flex-grow": String(seg.total) }}
                                                    {...tip(`${seg.label}: ${formatTokens(seg.total)} (${seg.pct}%)`)}
                                                />
                                            )}
                                        </For>
                                    </div>
                                    <div class="kanban-tokens__legend">
                                        <For each={stageBar(d(), props.stages)}>
                                            {(seg) => (
                                                <span>
                                                    <span class={`kanban-tokens__dot kanban-tokens__seg--${seg.key}`} /> {seg.label} {seg.pct}%
                                                </span>
                                            )}
                                        </For>
                                    </div>
                                </Show>
                                <Tabs<TokenTab>
                                    class="kanban-tokens__tabs"
                                    idPrefix={tabsId}
                                    ariaLabel={tr("kanban.tokens.byWhat")}
                                    density="compact"
                                    items={TAB_IDS.map((id) => ({ id, label: tr(`kanban.tokens.tab.${id}`) }))}
                                    value={tab()}
                                    onChange={setTab}
                                />
                                <div class="kanban-tokens__rows" role="tabpanel" id={tabPanelId(tabsId)} aria-labelledby={tabId(tabsId, tab())}>
                                    <For each={rows()}>
                                        {(r) => (
                                            <div class="kanban-tokens__row">
                                                <span class="kanban-tokens__rowname">{r.label}</span>
                                                <span>{formatTokens(r.total)}</span>
                                                <span class="kanban-tokens__rowpct">{r.pct}%</span>
                                            </div>
                                        )}
                                    </For>
                                </div>
                                <Show when={worthALook(d()).length > 0}>
                                    <div class="kanban-tokens__look">
                                        <span class="kanban-tokens__lookhead">{tr("kanban.tokens.look.head")}</span>
                                        <For each={worthALook(d())}>{(line) => <div>{line}</div>}</For>
                                    </div>
                                </Show>
                            </>
                        )}
                    </Show>
                    <For each={v().notes}>{(note) => <div class="kanban-tokens__note">{note}</div>}</For>
                </div>
            )}
        </Show>
    );
}
