// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Which processes belong to a product. The whole tree it starts is measured: descendants of its launch, anything that started
// after the launch and runs from its install folder, and the detached daemons the adapter names. A process that was running
// before the launch (the baseline) never belongs.
// Spec: docs/specs/SPEC_COMPETITIVE_BENCHMARK_MEMORY_AND_LOAD_TIME_2026_12_07.md section 4.2.

const norm = (p) => String(p ?? "").replace(/\\/g, "/").toLowerCase();
const stem = (name) => String(name ?? "").toLowerCase().replace(/\.exe$/, "");

/** A process's identity across snapshots: a pid can be reused, so the start time is part of it. */
export const keyOf = (p) => `${p.pid}@${p.startedAt}`;

/**
 * The members of the product's tree in `snapshot`.
 * `rule`: `{ roots: [pid], installPath?: string | [string], daemons?: [name], rootKeys?: Set }`; `launchedAt`: when the product was started
 * (the driver's clock), `baseline`: the keys of the processes that were already running. Returns `[process]` in pid order.
 * A root is known by its key (pid and start time), recorded in `rule.rootKeys` the first time it is seen, so a process that
 * later reuses a root's pid is not taken for the root. A caller that samples more than once passes a `rootKeys` set to keep.
 */
export function members(snapshot, rule, launchedAt, baseline = new Set()) {
    const byPid = new Map(snapshot.map((p) => [p.pid, p]));
    // the install folder, or several (a packaged app and the runtime it unpacks elsewhere)
    const installs = [rule.installPath ?? []].flat().filter(Boolean).map((d) => norm(d).replace(/\/?$/, "/"));
    const daemons = new Set((rule.daemons ?? []).map(stem));
    const rootKeys = rule.rootKeys ?? new Set();
    for (const pid of rule.roots) {
        const root = byPid.get(pid);
        if (root && !baseline.has(keyOf(root)) && ![...rootKeys].some((k) => k.startsWith(`${pid}@`))) rootKeys.add(keyOf(root));
    }
    const isMember = new Map();

    const viaParent = (p, seen = new Set()) => {
        if (rootKeys.has(keyOf(p))) return true;
        if (seen.has(p.pid)) return false;
        seen.add(p.pid);
        const parent = byPid.get(p.ppid);
        // A parent that started after its child is a reused pid, not the parent.
        if (!parent || parent.startedAt > p.startedAt) return false;
        return viaParent(parent, seen);
    };

    for (const p of snapshot) {
        if (baseline.has(keyOf(p))) continue;
        const started = p.startedAt >= launchedAt;
        const ok = viaParent(p) || (started && installs.some((dir) => norm(p.exe).startsWith(dir))) || (started && daemons.has(stem(p.name)));
        isMember.set(p.pid, ok);
    }
    return snapshot.filter((p) => isMember.get(p.pid)).sort((a, b) => a.pid - b.pid);
}

/** The keys of every process in `snapshot`, taken before the launch so they are never counted. */
export const baselineOf = (snapshot) => new Set(snapshot.map(keyOf));
