// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Keep a growing preview's highlighted lines as they are.
 *
 * A streamed code or diff preview is a new doc on every flush, and nearly all of its lines are the lines of the last
 * flush. Dropping every line's tokens and rebuilding them destroys and recreates every coloured span in the preview
 * (two style writes each), so the work grows with the whole preview while only its tail changed. These helpers let
 * `PreviewLines` hand Solid the very same token array for a line that did not change, and Solid then does nothing.
 */

import type { PreviewDoc, PreviewLine } from "./types";
import type { CodeToken } from "./highlight";

type LineTokens = (CodeToken[] | null)[];

/** What a highlight produced, kept to seed the next one. */
export interface KeptTokens {
    kind: PreviewDoc["kind"];
    lang: string | undefined;
    lines: readonly PreviewLine[];
    tokens: LineTokens;
}

function sameVars(a: Record<string, string> | undefined, b: Record<string, string> | undefined): boolean {
    if (a === b) return true;
    if (!a || !b) return false;
    const ka = Object.keys(a);
    if (ka.length !== Object.keys(b).length) return false;
    return ka.every((k) => a[k] === b[k]);
}

/** Same text and the same colours, run for run. */
export function sameTokens(a: CodeToken[], b: CodeToken[]): boolean {
    if (a === b) return true;
    if (a.length !== b.length) return false;
    return a.every((t, i) => t.content === b[i].content && sameVars(t.vars, b[i].vars));
}

/** A line is the same line when its text and marker match: the gutter number is not drawn from the tokens. */
function sameLine(a: PreviewLine, b: PreviewLine): boolean {
    return a.text === b.text && a.marker === b.marker;
}

/**
 * The tokens to show for `doc` before its own highlight resolves: the last highlight's tokens for every line at the
 * same position whose text did not change, null for the rest. Nothing carries over to another kind or language.
 */
export function carryTokens(kept: KeptTokens | null, doc: PreviewDoc): LineTokens | null {
    if (!kept || kept.kind !== doc.kind || kept.lang !== doc.lang) return null;
    let any = false;
    const out = doc.lines.map((line, i) => {
        const old = kept.lines[i];
        const t = old && sameLine(old, line) ? (kept.tokens[i] ?? null) : null;
        if (t) any = true;
        return t;
    });
    return any ? out : null;
}

/**
 * The resolved tokens, with the array shown for a line reused wherever it came out the same: the identity is what
 * keeps Solid from rebuilding that line's spans.
 */
export function reuseTokens(shown: LineTokens | null, next: LineTokens | null): LineTokens | null {
    if (!next || !shown) return next;
    return next.map((t, i) => {
        const was = shown[i];
        return t && was && sameTokens(was, t) ? was : t;
    });
}
