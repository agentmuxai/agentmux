// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The tasks panel's list: each row is one button that opens its task's card, with a way to the whole Kanban under them.
 * The tasks are asked for only while this is mounted, which is while the panel is open.
 */

import { Button } from "@/app/element/ui";
import { useAccountEpisodes } from "@/app/store/account-availability";
import { useKanbanNeedRows } from "@/app/view/kanban/kanban-held";
import { createMemo, For, Show, type JSX } from "solid-js";
import type { SummaryRow } from "./summary";
import { SUMMARY_TEXT } from "./summary-text";
import { taskPanelRows } from "./task-rows";
import { waitedFor } from "./waited-for";

interface TaskRowsProps {
    now: number;
    go: (row: SummaryRow) => void;
    /** What to show while there are no rows to list. */
    fallback: JSX.Element;
}

const KANBAN_ROW: SummaryRow = { key: "kanban", part: "tasks", name: "Kanban", what: "", since: 0, click: { to: "kanban" } };

export function TaskRows(props: TaskRowsProps): JSX.Element {
    const tasks = useKanbanNeedRows();
    const episodes = useAccountEpisodes();
    const rows = createMemo(() => taskPanelRows(tasks(), episodes(), props.now));
    // Keyed by name of row, so a row keeps the focus while its age and words move on.
    const keys = createMemo(() => rows()?.map((row) => row.key) ?? []);
    const byKey = createMemo(() => new Map(rows()?.map((row) => [row.key, row])));
    return (
        <Show when={keys().length > 0} fallback={props.fallback}>
            <ul class="attention-list-rows">
                <For each={keys()}>
                    {(key) => (
                        <Show when={byKey().get(key)}>
                            {(row) => (
                                <li class="attention-list-row attention-list-row--whole" data-part="tasks" data-row={key}>
                                    <Button variant="row" opens title={`${row().name}\n${row().what}`} onClick={() => props.go(row())}>
                                        <span class="attention-list-text">
                                            <span class="attention-list-name">{row().name}</span>
                                            <span class="attention-list-what attention-list-why">{row().what}</span>
                                        </span>
                                        <span class="attention-list-age">{waitedFor(row().since, props.now)}</span>
                                    </Button>
                                </li>
                            )}
                        </Show>
                    )}
                </For>
            </ul>
            <div class="attention-list-footer attention-list-footer--pinned">
                <Button density="compact" onClick={() => props.go(KANBAN_ROW)}>
                    {SUMMARY_TEXT.openKanban}
                </Button>
            </div>
        </Show>
    );
}
