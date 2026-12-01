// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Tower's Tokens section, third part, "Tasks": what the tasks of a board used over a range, as srv counted it
// (`kanban.tokens`, docs/specs/SPEC_TOKEN_ANALYSIS_PER_KANBAN_TASK_2026_11_22.md section 5.3). Token counts only:
// no dollar figure, nothing here adds or estimates a number, and nothing can show a prompt, a message or a value.

import { For, Show, type JSX } from "solid-js";


import { t as tr } from "@/app/i18n/i18n";
import { SegmentedControl } from "@/app/element/ui";
import { formatTokens } from "@/app/view/audit/audit-shared";
import type { KanbanTokensRollup } from "@/app/view/kanban/kanban-types";
import { stageWords } from "@/app/view/kanban/kanban-tokens";

import "./tower-token-rollup.scss";

export type RollupRange = KanbanTokensRollup["range"];
export const ROLLUP_RANGES: RollupRange[] = ["7d", "30d", "all"];

/** What srv answers to `kanban.tokens` for a board and a range (the generated type). */
export type TokenRollup = KanbanTokensRollup;

export interface RollupLine {
    key: string;
    label: string;
    value: string;
    pct?: number;
}

const percentOf = (n: number, whole: number): number => (whole > 0 ? Math.round((n / whole) * 100) : 0);

/** True when srv counted nothing for the board in the range: the view says so instead of showing zeros. */
export function rollupEmpty(r: TokenRollup): boolean {
    return r.merged.tasks === 0 && r.top.length === 0 && r.stages.length === 0 && r.apart.cancelled.tasks === 0 && r.apart.failed.tasks === 0;
}

/** The headline: tokens per merged task, as a median and the 90th percentile (a mean hides the heavy few). */
export function mergedLine(r: TokenRollup): string {
    if (r.merged.tasks === 0) return tr("tower.tokens.tasks.noneMerged");
    return tr("tower.tokens.tasks.merged", { count: r.merged.tasks, median: formatTokens(r.merged.median), p90: formatTokens(r.merged.p90) });
}

/** Per task kind, the median of its merged tasks. */
export function kindLines(r: TokenRollup, words: (kind: string) => string = (k) => k): RollupLine[] {
    return r.by_kind.map((k) => ({
        key: k.kind,
        label: words(k.kind),
        value: tr("tower.tokens.tasks.kindValue", { count: k.tasks, median: formatTokens(k.median), p90: formatTokens(k.p90) }),
    }));
}

/** The heaviest stages with their share of the range, in the board's own stage words when given its stages. */
export function stageLines(r: TokenRollup, stages?: Parameters<typeof stageWords>[1]): RollupLine[] {
    const live = r.stages.filter((s) => s.total > 0);
    const whole = live.reduce((n, s) => n + s.total, 0);
    return live.map((s) => ({ key: s.name, label: stageWords(s.name, stages), value: formatTokens(s.total), pct: percentOf(s.total, whole) }));
}

/** Tasks closed without merging, listed apart (their spend is real, but they are not a cost per merged task). */
export function apartLines(r: TokenRollup): string[] {
    const out: string[] = [];
    if (r.apart.cancelled.tasks > 0) out.push(tr("tower.tokens.tasks.cancelled", { count: r.apart.cancelled.tasks, total: formatTokens(r.apart.cancelled.total) }));
    if (r.apart.failed.tasks > 0) out.push(tr("tower.tokens.tasks.failed", { count: r.apart.failed.tasks, total: formatTokens(r.apart.failed.total) }));
    if (r.not_counted > 0) out.push(tr("tower.tokens.tasks.notCounted", { count: r.not_counted }));
    return out;
}

export interface TokenRollupProps {
    /** Null while the first answer is awaited; an older srv that has no `kanban.tokens` never fills it. */
    rollup: TokenRollup | null;
    range: RollupRange;
    onRange: (range: RollupRange) => void;
    stages?: Parameters<typeof stageWords>[1];
}

/** The "Tasks" part of the Tokens section. */
export function TokenRollupView(props: TokenRollupProps): JSX.Element {
    return (
        <div class="tower-token-rollup" data-testid="tower-token-rollup">
            <SegmentedControl<RollupRange>
                ariaLabel={tr("tower.tokens.tasks.range")}
                density="compact"
                value={props.range}
                onChange={props.onRange}
                options={ROLLUP_RANGES.map((value) => ({ value, label: tr(`tower.tokens.tasks.range.${value}`) }))}
            />
            <Show when={props.rollup} fallback={<div class="tower-token-rollup__note">{tr("tower.tokens.tasks.loading")}</div>}>
                {(r) => (
                    <Show
                        when={!rollupEmpty(r())}
                        fallback={
                            <>
                                <div class="tower-token-rollup__note">{tr("tower.tokens.tasks.empty")}</div>
                                <Show when={r().partial}>
                                    <div class="tower-token-rollup__note">{tr("tower.tokens.tasks.partial")}</div>
                                </Show>
                                <For each={apartLines(r())}>{(line) => <div class="tower-token-rollup__note">{line}</div>}</For>
                            </>
                        }
                    >
                        <div class="tower-token-rollup__head">{mergedLine(r())}</div>
                        <Show when={r().partial}>
                            <div class="tower-token-rollup__note">{tr("tower.tokens.tasks.partial")}</div>
                        </Show>
                        <Show when={r().cache_hit != null}>
                            <div class="tower-token-rollup__note">{tr("kanban.tokens.cacheHit", { pct: String(Math.round((r().cache_hit ?? 0) * 100)) })}</div>
                        </Show>
                        <Show when={kindLines(r()).length > 0}>
                            <div class="tower-token-rollup__title">{tr("tower.tokens.tasks.byKind")}</div>
                            <For each={kindLines(r())}>
                                {(l) => (
                                    <div class="tower-token-rollup__row tower-token-rollup__row--wrap">
                                        <span class="tower-token-rollup__name">{l.label}</span>
                                        <span>{l.value}</span>
                                    </div>
                                )}
                            </For>
                        </Show>
                        <Show when={stageLines(r(), props.stages).length > 0}>
                            <div class="tower-token-rollup__title">{tr("tower.tokens.tasks.heaviestStages")}</div>
                            <For each={stageLines(r(), props.stages)}>
                                {(l) => (
                                    <div class="tower-token-rollup__row">
                                        <span class="tower-token-rollup__name">{l.label}</span>
                                        <span>{l.value}</span>
                                        <span class="tower-token-rollup__pct">{l.pct}%</span>
                                    </div>
                                )}
                            </For>
                        </Show>
                        <Show when={r().top.length > 0}>
                            <div class="tower-token-rollup__title">{tr("tower.tokens.tasks.heaviestTasks")}</div>
                            <For each={r().top}>
                                {(task) => (
                                    <div class="tower-token-rollup__row">
                                        <span class="tower-token-rollup__name">
                                            {task.ref} {task.title}
                                        </span>
                                        <span>{formatTokens(task.total)}</span>
                                    </div>
                                )}
                            </For>
                        </Show>
                        <For each={apartLines(r())}>{(line) => <div class="tower-token-rollup__note">{line}</div>}</For>
                    </Show>
                )}
            </Show>
        </div>
    );
}
