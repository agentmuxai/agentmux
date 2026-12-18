// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The agent pane's find index (SPEC_AGENT_PANE_SEARCH_AND_DIM_MODE_2026_11_06 §4.2): the searchable text of every
 * row of the document, folded to lower case once per row and kept while the bar is open. The search reads this,
 * never the DOM, so rows the virtualiser has not mounted are found as well as the ones on screen.
 *
 * A pass walks the rows in slices, yielding between them, so a long transcript never holds the main thread for
 * more than a slice; the next query or the bar closing cancels it.
 */

import { sessionOutcomeDetail, sessionOutcomeLabel } from "../../../agent-model/session-outcome-text";
import type { DocumentNode } from "../../../agent-model/types";
import { toolResultText } from "./tool-result-text";

/** The most characters of one row that are folded and searched. */
export const FOLD_CAP = 64 * 1024;
/** How long a pass may run before it yields to the page. */
export const SLICE_MS = 8;
/** Rows between clock reads inside a slice. */
const CLOCK_EVERY = 32;

/** Tool names with a custom renderer that draws result strings as prose/JSON/markdown, not through the terminal preview. */
const NON_TERMINAL_TOOL_NAMES = new Set(["WebSearch", "web_search", "WebFetch", "web_fetch", "ToolSearch"]);

/** Whether the tool's panel draws its result strings as terminal text (so ANSI and controls must be decoded first). */
function resultIsTerminal(node: Extract<DocumentNode, { type: "tool" }>): boolean {
    const name = node.toolName ?? node.tool;
    if (NON_TERMINAL_TOOL_NAMES.has(name)) return false;
    const result = node.result;
    if (result && typeof result === "object" && !Array.isArray(result)) {
        const r = result as Record<string, unknown>;
        if (typeof r.stdout === "string" || typeof r.stderr === "string" || typeof r.output === "string") return true;
    }
    if (node.tool === "Read" || node.tool === "Write" || node.tool === "Edit" || node.tool === "Agent") {
        // Their structured results are drawn as code, diff or markdown; a bare string result falls back to the
        // terminal preview (except an Agent report, which is markdown).
        return typeof result === "string" && node.tool !== "Agent";
    }
    return true;
}

/** The text of a row the search reads: the one list that the index, the tests and the highlighter share. */
export function searchableText(node: DocumentNode): string {
    switch (node.type) {
        case "markdown":
            return node.content;
        case "user_message":
        case "agent_message":
            return node.message;
        case "tool": {
            const head = node.tool + " " + JSON.stringify(node.params ?? {});
            // A tool's output is searched too (bounded like the rest of the row): the words only its result has
            // would otherwise never match. Its room is what the row cap leaves after the name and parameters.
            const room = Math.max(0, FOLD_CAP - head.length - 1);
            const result = toolResultText(node.result, room, resultIsTerminal(node));
            return result ? `${head}\n${result}` : head;
        }
        case "shell":
            return node.cmd + " " + node.title;
        case "jekt_message":
            return node.from + " " + node.to + " " + node.message;
        case "system_note":
        case "ambient_narration":
            return node.text;
        case "agent_error":
            return node.message;
        case "day_divider":
            return node.dayLabel ?? "";
        case "session_outcome":
            return sessionOutcomeLabel(node) + " " + (sessionOutcomeDetail(node) ?? "");
        default:
            return "";
    }
}

/** What a pass needs from the page: a clock and a way to give the thread back. */
export interface PassClock {
    now: () => number;
    yieldNow: () => Promise<void>;
}

/** `scheduler.yield` where the engine has it, else a zero timeout. */
export const pageClock: PassClock = {
    now: () => performance.now(),
    yieldNow: () => {
        const scheduler = (globalThis as { scheduler?: { yield?: () => Promise<void> } }).scheduler;
        return scheduler?.yield ? scheduler.yield() : new Promise<void>((resolve) => setTimeout(resolve, 0));
    },
};

interface Folded {
    ref: DocumentNode;
    text: string;
    /** The last pass that read this row: a row no pass has read lately has left the document. */
    pass: number;
}

/** One row the query hits, with how many times its text holds the query (non-overlapping, as the highlighter paints). */
export interface SearchMatch {
    id: string;
    count: number;
}

/** What the index holds: rows in the cache, and the characters of their folded text. */
export interface IndexStats {
    rows: number;
    chars: number;
}

export interface TranscriptIndex {
    /**
     * The rows whose text holds `query` (already lower case), in document order, each with its occurrence count;
     * null when `cancelled()` turned true during the pass. Rows unchanged since they were folded are not folded again.
     */
    search(nodes: readonly DocumentNode[], query: string, cancelled: () => boolean): Promise<SearchMatch[] | null>;
    /** How many rows have been folded so far (a row folded again counts again). */
    folds(): number;
    /** The cached rows and the size of their folded text, for tests and diagnostics. */
    stats(): IndexStats;
    /** Forget every row. */
    clear(): void;
}

/** Non-overlapping occurrences of `query` in `text`, the same count `findRanges` paints. */
export function countOccurrences(text: string, query: string): number {
    if (!query) return 0;
    let count = 0;
    for (let at = text.indexOf(query); at >= 0; at = text.indexOf(query, at + query.length)) count++;
    return count;
}

export function createTranscriptIndex(clock: PassClock = pageClock, sliceMs: number = SLICE_MS): TranscriptIndex {
    const cache = new Map<string, Folded>();
    let folds = 0;
    let passes = 0;
    let chars = 0;

    const folded = (node: DocumentNode, pass: number): string => {
        const hit = cache.get(node.id);
        if (hit && hit.ref === node) {
            hit.pass = pass;
            return hit.text;
        }
        folds++;
        const text = searchableText(node).slice(0, FOLD_CAP).toLowerCase();
        chars += text.length - (hit?.text.length ?? 0);
        cache.set(node.id, { ref: node, text, pass });
        return text;
    };

    return {
        async search(nodes, query, cancelled) {
            const out: SearchMatch[] = [];
            // Rows are marked as they are read, so a pass allocates nothing per row (a Set of every id, five times a
            // second while a streaming pane's bar is open, was megabytes of garbage a second on a long transcript).
            const pass = ++passes;
            let sliceStart = clock.now();
            for (let i = 0; i < nodes.length; i++) {
                if (i % CLOCK_EVERY === 0 && i > 0 && clock.now() - sliceStart >= sliceMs) {
                    await clock.yieldNow();
                    if (cancelled()) return null;
                    sliceStart = clock.now();
                }
                const node = nodes[i];
                const count = countOccurrences(folded(node, pass), query);
                if (count > 0) out.push({ id: node.id, count });
            }
            if (cancelled()) return null;
            // Rows that left the document (a different slice loaded) stop costing memory.
            // Only when the cache holds more rows than the document has: otherwise nothing has left, and the scan
            // (and its entry arrays) is skipped on the passes of a steadily growing transcript.
            if (cache.size > nodes.length) {
                cache.forEach((row, id) => {
                    if (row.pass === pass) return;
                    chars -= row.text.length;
                    cache.delete(id);
                });
            }
            return out;
        },
        folds: () => folds,
        stats: () => ({ rows: cache.size, chars }),
        clear: () => {
            cache.clear();
            chars = 0;
        },
    };
}

/**
 * Where stepping starts: the first match at or after the row at the top of the screen (the way an editor starts
 * from the cursor), or the first match when none is below it. `order` is the document's ids in order.
 */
export function firstMatchFrom(matches: readonly string[], order: readonly string[], topId: string | null): number {
    if (matches.length === 0) return -1;
    const top = topId == null ? -1 : order.indexOf(topId);
    if (top < 0) return 0;
    const position = new Map<string, number>();
    for (let i = top; i < order.length; i++) position.set(order[i], i);
    const at = matches.findIndex((id) => position.has(id));
    return at < 0 ? 0 : at;
}

/**
 * The document row to start from for the shown row `topId`: the screen shows hidden-run lines and day dividers that
 * the document does not hold under their own ids, so a run stands for its first hidden row and a divider for the
 * next row that is in the document. Null when `topId` is not shown or nothing at or after it is in the document.
 */
export function rawIdAtOrAfter(
    shown: readonly DocumentNode[],
    topId: string | null,
    raw: ReadonlySet<string>
): string | null {
    const start = topId === null ? -1 : shown.findIndex((n) => n.id === topId);
    if (start < 0) return null;
    for (let i = start; i < shown.length; i++) {
        const node = shown[i];
        if (node.type === "hidden_run") {
            const held = node.hiddenIds.find((id) => raw.has(id));
            if (held !== undefined) return held;
        } else if (raw.has(node.id)) return node.id;
    }
    return null;
}

/** The id of the row at the top of the screen: the first whose bottom edge is below `scrollTop`. */
export function topRowId(rows: readonly { nodeId: string; end: number }[], scrollTop: number): string | null {
    for (const row of rows) if (row.end > scrollTop) return row.nodeId;
    return null;
}
