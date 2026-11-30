// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// A card's token line: how many tokens the task used, in which kinds. srv counts them (`card.tokens`); nothing here
// adds, estimates or prices anything, and an older srv with no field shows the drawer as it always did.

import { For, Show, type JSX } from "solid-js";

import { t as tr } from "@/app/i18n/i18n";
import { formatTokens } from "@/app/view/audit/audit-shared";

import type { KanbanCardFields, KanbanCardTokens } from "./kanban-types";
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
    if (k.after_release) notes.push(tr("kanban.tokens.afterRelease", { n: formatTokens(k.after_release) }));
    if (k.not_measured?.length) notes.push(tr("kanban.tokens.notMeasured", { who: k.not_measured.join(", ") }));
    if (k.lower_bound) notes.push(tr("kanban.tokens.lowerBound"));
    notes.push(tr("kanban.tokens.overhead"));
    if (k.outside_review_rounds) notes.push(tr("kanban.tokens.outsideReview", { n: String(k.outside_review_rounds) }));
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

/** The drawer's Tokens section: the total, the kinds and the named notes. */
export function DrawerTokens(props: { card: KanbanCardFields }): JSX.Element {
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
                    <For each={v().notes}>{(note) => <div class="kanban-tokens__note">{note}</div>}</For>
                </div>
            )}
        </Show>
    );
}
