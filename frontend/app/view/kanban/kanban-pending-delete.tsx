// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// A board counting down to deletion, said on the board itself with its veto, so it is seen without opening
// "Manage boards…" (SPEC_SHARED_KANBAN_ACROSS_MACHINES_2026_11_01.md §9.2).

import { createMemo, For, Show, type JSX } from "solid-js";

import { Button } from "@/app/element/ui";
import { useTick } from "@/app/hook/useTick";
import { t } from "@/app/i18n/i18n";

import { secondsLeft } from "./kanban-boards";
import type { KanbanSectionState } from "./kanban-section-state";
import { useShownNow } from "./kanban-shown-clock";
import type { KanbanBoardInfo } from "./kanban-types";

function Rows(props: { s: KanbanSectionState; boards: KanbanBoardInfo[] }): JSX.Element {
    const now = createMemo(useShownNow(useTick(1000), props.s.visible));
    return (
        <For each={props.boards}>
            {(b) => (
                <div class="kanban-pending-delete" role="alert">
                    <span>{t("kanbanBoard.boards.deleting", { name: b.name, n: String(b.total) })}</span>
                    <Button
                        density="compact"
                        tone="accent"
                        icon="rotate-left"
                        onClick={() => props.s.model.act({ action: "board_cancel_delete", board: b.slug })}
                    >
                        {t("kanbanBoard.boards.keepIt", { s: secondsLeft(b.pending_delete_at, now()) })}
                    </Button>
                </div>
            )}
        </For>
    );
}

/** One line for each board whose delete is counting down; nothing otherwise. */
export function KanbanPendingDeletes(props: { s: KanbanSectionState }): JSX.Element {
    const pending = createMemo(() => props.s.boards().filter((b) => b.pending_delete_at));
    return (
        <Show when={pending().length > 0}>
            <Rows s={props.s} boards={pending()} />
        </Show>
    );
}
