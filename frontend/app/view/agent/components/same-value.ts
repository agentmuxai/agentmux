// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Whether two values are the same data: the same primitive, or arrays and plain objects whose members are, to a depth
 * of `depth`. A tool's result is parsed again when it is read back or replayed, so a new object with the same content is
 * common, and the body drawn from it (every row of a file) is rebuilt for nothing unless it is told apart from a change.
 * Anything it cannot judge (a class instance, a function, past the depth) is a change.
 */
export function sameValue(a: unknown, b: unknown, depth = 6): boolean {
    if (a === b) return true;
    if (typeof a !== "object" || typeof b !== "object" || a === null || b === null || depth <= 0) return false;
    if (Array.isArray(a) || Array.isArray(b)) {
        if (!Array.isArray(a) || !Array.isArray(b) || a.length !== b.length) return false;
        for (let i = 0; i < a.length; i++) if (!sameValue(a[i], b[i], depth - 1)) return false;
        return true;
    }
    const proto = Object.getPrototypeOf(a);
    if (proto !== Object.prototype && proto !== null) return false;
    if (Object.getPrototypeOf(b) !== proto) return false;
    const ka = Object.keys(a);
    if (ka.length !== Object.keys(b).length) return false;
    for (const k of ka) {
        if (!Object.prototype.hasOwnProperty.call(b, k)) return false;
        if (!sameValue((a as Record<string, unknown>)[k], (b as Record<string, unknown>)[k], depth - 1)) return false;
    }
    return true;
}
