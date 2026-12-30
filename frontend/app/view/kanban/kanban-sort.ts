// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Sorting one Kanban section (docs/specs/SPEC_KANBAN_SECTION_SORT_2026_12_20.md): the keys, their
// default directions, the stable comparator (ties by task number, then id), the label words, and the
// per-board, per-stage shape the pane's `kanban:sort` meta holds. Pure: the board and its tests share it.

import { t as tr } from "@/app/i18n/i18n";

import type { KanbanTask } from "./kanban-types";

export type SortKey = "updated" | "created" | "agent" | "number" | "state";
export type SortDir = "asc" | "desc";

export interface SortChoice {
    key: SortKey;
    dir: SortDir;
}

/** The pane's `kanban:sort` meta: `{ "<board slug>": { "<stage id>": "<key>:<asc|desc>" } }`. */
export type SortStore = Record<string, unknown>;

/** The menu's keys, in the order it lists them after Manual order. */
export const SORT_KEYS: readonly SortKey[] = ["updated", "created", "agent", "number", "state"];

/** The direction a key starts at when chosen (D4). */
export const DEFAULT_SORT_DIR: Readonly<Record<SortKey, SortDir>> = {
    updated: "desc",
    created: "desc",
    agent: "asc",
    number: "asc",
    state: "asc",
};

/** The states in "most in need of a person first" order (D5). */
export const SORT_STATE_ORDER: readonly KanbanTask["state"][] = [
    "failed",
    "blocked",
    "held",
    "open",
    "claimed",
    "review",
    "done",
    "cancelled",
];

const isRecord = (value: unknown): value is Record<string, unknown> =>
    typeof value === "object" && value !== null && !Array.isArray(value);

export function isSortKey(value: unknown): value is SortKey {
    return typeof value === "string" && (SORT_KEYS as readonly string[]).includes(value);
}

export function isSortDir(value: unknown): value is SortDir {
    return value === "asc" || value === "desc";
}

export function flipSortDir(dir: SortDir): SortDir {
    return dir === "asc" ? "desc" : "asc";
}

/** One choice as the pane meta stores it: `<key>:<asc|desc>`. */
export function formatSort(choice: SortChoice): string {
    return `${choice.key}:${choice.dir}`;
}

/** A stored choice, or null when it is damaged or an unknown key (D9). */
export function parseSortChoice(value: unknown): SortChoice | null {
    if (typeof value !== "string") return null;
    const parts = value.split(":");
    if (parts.length !== 2) return null;
    const [key, dir] = parts;
    if (!isSortKey(key) || !isSortDir(dir)) return null;
    return { key, dir };
}

/** The agent a task sorts under: its holder when it has one, else the agent it is for, else "". */
function sortAgent(t: KanbanTask): string {
    const holding = t.claimed_by ? t.claimed_by_name || t.claimed_by : "";
    const target = t.target_agent_name || t.target_agent || "";
    return holding || target || "";
}

/** A task's number, or null when it has none (sorts last in both directions). */
function sortNumber(t: KanbanTask): number | null {
    const n = t.card?.num;
    return typeof n === "number" && Number.isFinite(n) ? n : null;
}

function stateRank(state: KanbanTask["state"] | undefined): number {
    const i = SORT_STATE_ORDER.indexOf(state as KanbanTask["state"]);
    return i < 0 ? SORT_STATE_ORDER.length : i;
}

function compareAgent(a: KanbanTask, b: KanbanTask, dir: SortDir): number {
    const an = sortAgent(a);
    const bn = sortAgent(b);
    if (!an !== !bn) return an ? -1 : 1;
    if (!an && !bn) return 0;
    const cmp = an.toLowerCase().localeCompare(bn.toLowerCase());
    return dir === "asc" ? cmp : -cmp;
}

function compareNumber(a: KanbanTask, b: KanbanTask, dir: SortDir): number {
    const an = sortNumber(a);
    const bn = sortNumber(b);
    if (an === null && bn === null) return 0;
    if (an === null) return 1;
    if (bn === null) return -1;
    return dir === "asc" ? an - bn : bn - an;
}

function compareState(a: KanbanTask, b: KanbanTask, dir: SortDir): number {
    const ra = stateRank(a.state);
    const rb = stateRank(b.state);
    const ua = ra === SORT_STATE_ORDER.length;
    const ub = rb === SORT_STATE_ORDER.length;
    if (ua !== ub) return ua ? 1 : -1;
    if (ua) return 0;
    return dir === "asc" ? ra - rb : rb - ra;
}

/** The tie rule (D6): task number lowest first, then id. */
export function sortTie(a: KanbanTask, b: KanbanTask): number {
    const byNumber = compareNumber(a, b, "asc");
    if (byNumber !== 0) return byNumber;
    return a.id < b.id ? -1 : a.id > b.id ? 1 : 0;
}

/** The order one sort key puts two tasks in, with the tie rule. */
export function compareTasks(a: KanbanTask, b: KanbanTask, sort: SortChoice): number {
    let cmp = 0;
    switch (sort.key) {
        case "updated":
            cmp = sort.dir === "asc" ? a.updated_at - b.updated_at : b.updated_at - a.updated_at;
            break;
        case "created":
            cmp = sort.dir === "asc" ? a.created_at - b.created_at : b.created_at - a.created_at;
            break;
        case "agent":
            cmp = compareAgent(a, b, sort.dir);
            break;
        case "number":
            cmp = compareNumber(a, b, sort.dir);
            break;
        case "state":
            cmp = compareState(a, b, sort.dir);
            break;
    }
    if (cmp !== 0) return cmp;
    return sortTie(a, b);
}

/** A key's name in the menu and the tooltip. */
export function sortKeyLabel(key: SortKey): string {
    switch (key) {
        case "updated":
            return tr("kanbanBoard.sort.updated");
        case "created":
            return tr("kanbanBoard.sort.created");
        case "agent":
            return tr("kanbanBoard.sort.agent");
        case "number":
            return tr("kanbanBoard.sort.number");
        case "state":
            return tr("kanbanBoard.sort.state");
    }
}

/** A direction in words, for the tooltip and the accessible name (D3, D14). */
export function sortDirectionWord(choice: SortChoice): string {
    switch (choice.key) {
        case "updated":
        case "created":
            return choice.dir === "asc" ? tr("kanbanBoard.sort.dir.oldest") : tr("kanbanBoard.sort.dir.newest");
        case "agent":
            return choice.dir === "asc" ? tr("kanbanBoard.sort.dir.az") : tr("kanbanBoard.sort.dir.za");
        case "number":
            return choice.dir === "asc" ? tr("kanbanBoard.sort.dir.lowest") : tr("kanbanBoard.sort.dir.highest");
        case "state":
            return choice.dir === "asc" ? tr("kanbanBoard.sort.dir.mostNeeded") : tr("kanbanBoard.sort.dir.leastNeeded");
    }
}

/** The button's tooltip and accessible name: "Sort Review: manual order" or "Sort Review: Date updated, newest first". */
export function sortTip(stageName: string, choice: SortChoice | null): string {
    if (!choice) return tr("kanbanBoard.sort.tipManual", { name: stageName });
    return tr("kanbanBoard.sort.tip", {
        name: stageName,
        sort: `${sortKeyLabel(choice.key)}, ${sortDirectionWord(choice)}`,
    });
}

/**
 * The sorts of `board` from the pane's `kanban:sort` meta, by stage id. A damaged entry or one with an
 * unknown key is ignored, never thrown on. Entries of other boards are not returned (and stay stored).
 */
export function parseSort(value: unknown, board: string): Record<string, SortChoice> {
    const out: Record<string, SortChoice> = {};
    if (!isRecord(value)) return out;
    const mine = value[board];
    if (!isRecord(mine)) return out;
    for (const [stage, entry] of Object.entries(mine)) {
        const choice = parseSortChoice(entry);
        if (choice) out[stage] = choice;
    }
    return out;
}

/**
 * `value` (the pane's `kanban:sort` meta) with `board`'s `stage` set to `choice`, or removed for Manual
 * (null). Every other board and stage entry is kept as it was, damaged ones included.
 */
export function withSort(value: unknown, board: string, stage: string, choice: SortChoice | null): SortStore {
    const all: SortStore = isRecord(value) ? { ...value } : {};
    const mine: Record<string, unknown> = isRecord(all[board]) ? { ...(all[board] as Record<string, unknown>) } : {};
    if (choice) mine[stage] = formatSort(choice);
    else delete mine[stage];
    if (Object.keys(mine).length === 0) delete all[board];
    else all[board] = mine;
    return all;
}

function canonical(value: unknown): string {
    if (Array.isArray(value)) return `[${value.map(canonical).join(",")}]`;
    if (isRecord(value)) {
        return `{${Object.keys(value)
            .sort()
            .map((k) => `${JSON.stringify(k)}:${canonical(value[k])}`)
            .join(",")}}`;
    }
    return JSON.stringify(value) ?? "undefined";
}

/** Whether two `kanban:sort` values hold the same boards and entries (key order aside). */
export function sameSortStore(a: unknown, b: unknown): boolean {
    if (a === b) return true;
    return canonical(a) === canonical(b);
}
