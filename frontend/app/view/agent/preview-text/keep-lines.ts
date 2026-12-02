// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * A streamed preview is rebuilt as a whole on every flush: the same lines come out as new objects, and once the cap
 * starts cutting the head every line moves up by what was added. Drawn by position, each flush then rewrote every
 * row (its class, its text, its colour spans), thousands of writes for a few new lines. `keepLines` hands back the
 * previous flush's object for every line that did not change, found where the head moved to, so a row that did not
 * change is not touched and a head that moved is a row removed, not every row rewritten.
 */

import type { PreviewLine } from "./types";

/** The two lines draw the same: text, number, marker, stream and colour spans. */
export function sameLine(a: PreviewLine, b: PreviewLine): boolean {
    if (a === b) return true;
    if (a.text !== b.text || a.number !== b.number || a.marker !== b.marker || a.stream !== b.stream) return false;
    const sa = a.spans;
    const sb = b.spans;
    if (sa === sb) return true;
    if (!sa || !sb || sa.length !== sb.length) return false;
    for (let i = 0; i < sa.length; i++) if (sa[i].text !== sb[i].text || sa[i].classes !== sb[i].classes) return false;
    return true;
}

/**
 * `next`, with each line that is the same as the one of `prev` at its place (or at its place shifted by what the cap
 * cut from the head) replaced by that line's object. Only equal lines are ever reused, so a wrong guess of the shift
 * costs the reuse, never the content. Returns `next` itself when nothing was kept.
 */
export function keepLines(prev: readonly PreviewLine[], next: PreviewLine[]): PreviewLine[] {
    if (prev.length === 0 || next.length === 0) return next;
    let shift = 0;
    for (let k = 0; k < prev.length; k++) {
        if (!sameLine(prev[k], next[0])) continue;
        if (next.length > 1 && k + 1 < prev.length && !sameLine(prev[k + 1], next[1])) continue;
        shift = k;
        break;
    }
    let kept = 0;
    const out = next.map((line, j) => {
        const old = prev[shift + j];
        if (old && old !== line && sameLine(old, line)) {
            kept++;
            return old;
        }
        return line;
    });
    return kept === 0 ? next : out;
}
