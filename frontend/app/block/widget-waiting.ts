// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * What waits on the person, as a sandboxed widget granted `waiting:read` sees it
 * (docs/specs/SPEC_USER_WIDGETS_AND_WIDGET_API_2026_10_09.md §6.3, `waiting.list`): the status bar summary's rows with
 * their words left out. A row says its kind, which agent, and since when. What is asked can name a site, a Vault entry or
 * a file, so it is read where it is answered: `waiting.open` takes the person there, and nothing here answers anything.
 *
 * A row's id is made up for this pane: the summary's own keys hold pane, agent and Vault request ids.
 */

import { isKnownName, type Summary, type SummaryClick, type SummaryPart, type SummaryRow } from "@/app/statusbar/summary";

/** One per part of the summary but the agents'; `Record` makes a part added later fail the type check until it has a kind. */
const KINDS: Record<SummaryRow["part"], string> = {
    asks: "ask",
    browser: "browser",
    vault: "vault",
    signedout: "sign_in",
    quota: "quota",
    held: "messages",
    tasks: "tasks",
};

export interface WidgetWaitingRow {
    id: string;
    kind: string;
    /** The agent; null for AgentMux itself, the Kanban, or a pane that is not an agent's (its label can be a page's title). */
    agent: string | null;
    /** Unix ms; null when nobody knows since when. */
    since: number | null;
    /** How many things the row stands for: the Kanban's row is one row for all its tasks. */
    count: number;
}

/** The ids one widget pane has been given, by the summary's own keys. */
export class WaitingIds {
    private readonly ids = new Map<string, string>();
    private next = 1;

    of(key: string): string {
        let id = this.ids.get(key);
        if (!id) this.ids.set(key, (id = `w${this.next++}`));
        return id;
    }

    /** Forgets the rows that ended, so a long-lived pane doesn't keep every request there ever was. */
    keep(keys: Set<string>): void {
        for (const key of this.ids.keys()) if (!keys.has(key)) this.ids.delete(key);
    }
}

function agentOf(row: SummaryRow): string | null {
    if (!isKnownName(row.name)) return null;
    if (row.click.to === "pane" && row.click.item.pane && (row.part === "asks" || row.part === "browser")) return null;
    return row.name;
}

const waitingParts = (s: Summary): SummaryPart[] => s.parts.filter((p) => p.id !== "agents");

/** The rows, each under the id `idOf` gives its key: oldest first, those with no time last. */
function listed(summary: Summary, idOf: (key: string) => string): WidgetWaitingRow[] {
    return waitingParts(summary)
        .flatMap((p) => p.rows.map((r) => ({ row: r, count: r.part === "tasks" ? p.count : 1 })))
        .map(({ row, count }) => ({ id: idOf(row.key), kind: KINDS[row.part], agent: agentOf(row), since: row.since || null, count }))
        .sort((a, b) => (a.since ?? Infinity) - (b.since ?? Infinity) || 0);
}

export function waitingRows(summary: Summary, ids: WaitingIds): WidgetWaitingRow[] {
    ids.keep(new Set(waitingParts(summary).flatMap((p) => p.rows.map((r) => r.key))));
    return listed(summary, (key) => ids.of(key));
}

/** The same for two summaries exactly when a widget would read the same rows from both. Not for a widget: it holds the summary's keys. */
export const waitingShape = (summary: Summary): string => JSON.stringify(listed(summary, (key) => key));

/** Where the row `id` is answered, while it still waits. */
export function waitingClick(summary: Summary, ids: WaitingIds, id: string): SummaryClick | null {
    for (const p of waitingParts(summary)) for (const r of p.rows) if (ids.of(r.key) === id) return r.click;
    return null;
}
