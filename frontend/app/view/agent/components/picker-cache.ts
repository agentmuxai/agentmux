// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// What the agent picker last showed, kept for the life of this window. A picker that opens draws these at once and
// asks srv again behind them (stale-while-revalidate), so a slow srv call (a locked transcript store, a busy start)
// never holds the first frame back. Only results that were healthy are kept: a failed or degraded one would put a
// wrong "no agents" on screen. Nothing here is persisted: a new window starts empty and waits for srv as before.

import type { AgentDefinition } from "@/app/store/rpc-api";
import type { RecentSessionRow } from "@/types/rpc/RecentSessionRow";

let definitions: AgentDefinition[] | null = null;
const sessionRows = new Map<string, RecentSessionRow[]>();

/** The agent definitions the last picker loaded, or null before any has. */
export function cachedDefinitions(): AgentDefinition[] | null {
    return definitions;
}

export function rememberDefinitions(list: AgentDefinition[]): void {
    definitions = list;
}

/** The My agents rows last loaded for this identity filter and search state, or undefined before any were. */
export function cachedSessionRows(key: string): RecentSessionRow[] | undefined {
    return sessionRows.get(key);
}

/** The option `createResource` takes to start from those rows. With none it is undefined: even `initialValue:
 *  undefined` would count as a resolved value. */
export function initialRowsOption(key: string): { initialValue: RecentSessionRow[] } | undefined {
    const rows = sessionRows.get(key);
    return rows === undefined ? undefined : { initialValue: rows };
}

export function rememberSessionRows(key: string, rows: RecentSessionRow[]): void {
    sessionRows.set(key, rows);
}

export function resetPickerCacheForTests(): void {
    definitions = null;
    sessionRows.clear();
}
