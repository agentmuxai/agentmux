// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The rows of the status bar's tasks panel: one for each task the Kanban's Needs you counts, and one for each account
 * episode, which that count takes once however many tasks its agents hold. The rule and the words are the Kanban's own.
 */

import { t } from "@/app/i18n/i18n";
import { episodeReason } from "@/app/store/account-availability";
import { isOffDefault, refOf } from "@/app/view/kanban/kanban-boards";
import { countsAsNeed, needsReason } from "@/app/view/kanban/kanban-columns";
import type { KanbanTask } from "@/app/view/kanban/kanban-types";
import type { AccountAvailability } from "@/types/rpc/AccountAvailability";
import type { SummaryRow } from "./summary";

function taskRow(task: KanbanTask, now: number): SummaryRow {
    const board = isOffDefault(task) ? task.card.board : undefined;
    return {
        key: `task:${task.id}`,
        part: "tasks",
        name: `${refOf(task)} ${task.title}`,
        what: needsReason(task, now) ?? "",
        since: task.updated_at,
        click: { to: "kanban", task: { number: task.card.num, ...(board ? { board } : {}) } },
    };
}

/** An account is moved or signed in again in Fleet, so its row goes there. */
function episodeRow(episode: AccountAvailability, now: number): SummaryRow {
    const holding = episode.tasks.map((task) => task.task_ref).join(", ");
    return {
        key: `episode:${episode.account_id}`,
        part: "tasks",
        name: t("summaryText.account", { account: episode.account_label }),
        what: [episodeReason(episode, now), holding && t("summaryText.holding", { tasks: holding })].filter(Boolean).join(" · "),
        since: episode.since_ms,
        click: { to: "swarm" },
    };
}

/**
 * The panel's rows, longest wait first. Null when there are none to show, because srv sent no tasks (it has not
 * answered yet, is older, or the read failed): the panel then keeps the one row that opens the Kanban.
 */
export function taskPanelRows(tasks: KanbanTask[] | null, episodes: readonly AccountAvailability[], now: number): SummaryRow[] | null {
    if (!tasks) return null;
    const rows = [
        ...tasks.filter((task) => countsAsNeed(task, episodes)).map((task) => taskRow(task, now)),
        ...episodes.map((episode) => episodeRow(episode, now)),
    ].sort((a, b) => a.since - b.since);
    return rows.length > 0 ? rows : null;
}
