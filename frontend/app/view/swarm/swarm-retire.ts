// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** `retired` with `rowKey` retired at `lastEventAt`: the same Map when it already is, so a
 *  repeated retire notifies nobody and rebuilds nothing. */
export function withRetiredEntry(retired: Map<string, number>, rowKey: string, lastEventAt: number): Map<string, number> {
    if (retired.get(rowKey) === lastEventAt) return retired;
    const next = new Map(retired);
    next.set(rowKey, lastEventAt);
    return next;
}

/** The terminal rows an auto-linger countdown should run for: not the ones already retired at
 *  this very `lastEventAt`. A countdown armed for a retired row fired again a minute later, retired
 *  it again, and so rebuilt the Swarm list once a minute per retired row. */
export function countdownCandidates(liveTerminal: Map<string, number>, retired: Map<string, number>): Map<string, number> {
    const out = new Map<string, number>();
    for (const [rowKey, lastEventAt] of liveTerminal) {
        if (retired.get(rowKey) !== lastEventAt) out.set(rowKey, lastEventAt);
    }
    return out;
}

/**
 * Drop any row whose key is in `retired` and whose `lastEventAt` still matches the snapshot taken
 * at retire time; newer activity for the same key shows the row again with no separate un-retire
 * action (SPEC_SUBAGENT_LIVE_RECONCILIATION_AND_RETIRE_2026_07_20 §6). Shared by both
 * `AgentTreeNode` buckets in `buildTree()`, generic over `T`.
 */
export function filterRetired<T>(
    rows: T[],
    retired: Map<string, number>,
    rowKey: (row: T) => string,
    lastEventAt: (row: T) => number
): T[] {
    return rows.filter((row) => retired.get(rowKey(row)) !== lastEventAt(row));
}

/**
 * Drop `retired` entries whose key is no longer in `liveKeys` at all: a row gone from live state
 * (block closed, dispatch pruned, #2233) can never un-retire itself, so its entry would only grow
 * for the life of the session (#2235). A row still live keeps its entry. Returns `retired`
 * unchanged (same reference) when nothing was dropped, so a signal setter doesn't fire a no-op
 * update.
 */
export function pruneRetiredEntries(retired: Map<string, number>, liveKeys: Set<string>): Map<string, number> {
    let changed = false;
    const next = new Map<string, number>();
    for (const [key, lastEventAt] of retired) {
        if (liveKeys.has(key)) {
            next.set(key, lastEventAt);
        } else {
            changed = true;
        }
    }
    return changed ? next : retired;
}
