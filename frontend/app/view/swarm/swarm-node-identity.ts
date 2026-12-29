// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Keeps a Swarm row's node object when nothing it shows changed.
 *
 * `buildTree()` builds a new node for every agent on each pass, and a streaming pane makes it run
 * once a frame. The rows then saw a new `node` object every frame and re-ran their memos, effects
 * and `Show` conditions — the typing census's per-frame rows in `swarm-view.tsx` and
 * `swarm-agent-card.tsx` (#49720). Here a row that is the same data as before keeps the object it
 * had, so only the rows an event really changed re-run.
 *
 * The node is plain data (`buildTree` puts nothing else in it): strings, numbers, arrays, plain
 * objects, and the background task `Map`. `sameValue` walks exactly those, and a value it does not
 * know is compared by identity, which is the safe answer (the row rebuilds).
 */

import type { AgentTreeNode } from "./swarm-model";

/** True when two rows show the same thing: every field, however deep, is equal. */
export function sameAgentNode(a: AgentTreeNode, b: AgentTreeNode): boolean {
    return sameValue(a, b);
}

/** Deep equality of plain data; anything it does not know is compared by identity. */
export function sameValue(a: unknown, b: unknown): boolean {
    if (Object.is(a, b)) return true;
    if (a instanceof Date || b instanceof Date) {
        return a instanceof Date && b instanceof Date && a.getTime() === b.getTime();
    }
    if (a instanceof Map || b instanceof Map) {
        if (!(a instanceof Map) || !(b instanceof Map) || a.size !== b.size) return false;
        for (const [key, value] of a) {
            if (!b.has(key) || !sameValue(value, b.get(key))) return false;
        }
        return true;
    }
    if (Array.isArray(a) || Array.isArray(b)) {
        if (!Array.isArray(a) || !Array.isArray(b) || a.length !== b.length) return false;
        for (let i = 0; i < a.length; i++) {
            if (!sameValue(a[i], b[i])) return false;
        }
        return true;
    }
    if (a !== null && b !== null && typeof a === "object" && typeof b === "object") {
        // Only a plain object's own keys describe it. Anything else (a Set, a class instance) could
        // hold state this walk cannot see, so it compares unequal and the row rebuilds.
        if (!isPlainObject(a) || !isPlainObject(b)) return false;
        const keys = Object.keys(a);
        if (keys.length !== Object.keys(b).length) return false;
        for (const key of keys) {
            if (!sameValue((a as Record<string, unknown>)[key], (b as Record<string, unknown>)[key])) return false;
        }
        return true;
    }
    return false;
}

function isPlainObject(value: object): boolean {
    const proto = Object.getPrototypeOf(value);
    return proto === Object.prototype || proto === null;
}

/** The identity `agentRowKey` (swarm-view.tsx) uses, kept local so this module does not import the view. */
function rowKey(node: AgentTreeNode): string {
    return node.blockId ?? `name:${node.agentName}`;
}

/**
 * `next`, with each row replaced by the object `previous` had for it when its data is unchanged.
 * An agent joining or leaving keeps its row as it is; a rebuild for one agent's event leaves every
 * other row's object alone.
 */
export function stableAgentTree(previous: readonly AgentTreeNode[], next: AgentTreeNode[]): AgentTreeNode[] {
    if (previous.length === 0) return next;
    const before = new Map<string, AgentTreeNode>();
    for (const node of previous) before.set(rowKey(node), node);
    return next.map((node) => {
        const old = before.get(rowKey(node));
        return old !== undefined && old !== node && sameAgentNode(old, node) ? old : node;
    });
}
