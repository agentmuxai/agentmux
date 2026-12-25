// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Tower's Tokens view (docs/specs/SPEC_TOKEN_ANALYSIS_PER_KANBAN_TASK_2026_11_22.md section 5.3): this computer only. This
// first part is "Tasks", the per-board roll-up of the task token analysis; the account quotas and the spend
// statistics are the spec's other parts and come in their own PRs. Token counts only; nothing here asks a provider
// anything or spends a model token, and the read is srv's own arithmetic over the ledger.

import { createEffect, createSignal, on, onCleanup, onMount, type JSX } from "solid-js";

import { Select, type SelectOption } from "@/app/element/ui";
import { t as tr } from "@/app/i18n/i18n";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import type { KanbanBoardInfo, KanbanTokensRollup } from "@/app/view/kanban/kanban-types";
import { stagesOfBoard } from "@/app/view/kanban/kanban-stages";
import { TokenRollupView, type RollupRange } from "./tower-token-rollup";

/** How often the open view reads the roll-up again: the figures move only as agents work. */
const ROLLUP_REFRESH_MS = 60_000;

/** The board picker's options: every board, then each live board by name. */
export function boardOptions(boards: readonly KanbanBoardInfo[]): SelectOption[] {
    return [{ value: "all", label: tr("tower.tokens.allBoards") }, ...boards.map((b) => ({ value: b.slug, label: b.name }))];
}

export function TokensView(): JSX.Element {
    const [range, setRange] = createSignal<RollupRange>("30d");
    const [board, setBoard] = createSignal("all");
    const [boards, setBoards] = createSignal<KanbanBoardInfo[]>([]);
    const [rollup, setRollup] = createSignal<KanbanTokensRollup | null>(null);
    const [error, setError] = createSignal("");
    let turn = 0;
    let disposed = false;

    const load = async () => {
        const mine = ++turn;
        try {
            const answer = await RpcApi.KanbanTokensCommand(TabRpcClient, { board: board(), range: range() });
            if (!disposed && mine === turn) {
                setRollup(answer);
                setError("");
            }
        } catch (e) {
            if (!disposed && mine === turn) setError(String((e as Error)?.message ?? e));
        }
    };

    onMount(() => {
        void RpcApi.KanbanListCommand(TabRpcClient, { board: "all", boards_only: true })
            .then((all) => !disposed && setBoards((all.boards ?? []).filter((b) => !b.archived)))
            .catch(() => undefined);
        const timer = setInterval(() => void load(), ROLLUP_REFRESH_MS);
        onCleanup(() => {
            disposed = true;
            clearInterval(timer);
        });
    });
    // The picks re-read at once; the last answer stays on screen until the new one arrives.
    createEffect(on([board, range], () => void load()));

    return (
        <div class="tower-tokens" data-testid="tower-tokens">
            <div class="tower-tokens__head">
                <h2 class="tower-tokens__title">{tr("tower.tokens.tasks")}</h2>
                <Select
                    density="compact"
                    ariaLabel={tr("tower.tokens.board")}
                    value={board()}
                    onChange={setBoard}
                    options={boardOptions(boards())}
                />
            </div>
            {error() ? <div class="tower-tokens__error">{tr("tower.tokens.error", { message: error() })}</div> : null}
            <TokenRollupView rollup={rollup()} range={range()} onRange={setRange} stages={stagesOfBoard(boards().find((b) => b.slug === board()))} />
        </div>
    );
}
