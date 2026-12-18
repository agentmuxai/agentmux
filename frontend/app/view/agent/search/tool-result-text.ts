// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The searchable text of a tool result (SPEC_AGENT_PANE_SEARCH_AND_DIM_MODE_2026_11_06 §4.2, revised): the words
 * its open panel draws, pulled out of whatever shape the provider gave the result (a raw string, Bash's
 * `stdout`/`stderr`, `{content}`/`{output}`, content-block arrays, Glob's `files`, Grep's `matches`, ...).
 *
 * Bounded: at most `limit` characters are collected, and payload fields that carry no readable output (image data, a
 * PDF's base64, the whole old file beside an edit's patch) are skipped so they cannot fill the budget ahead of the
 * text a person sees. A result unloaded from memory has no result to read and is not indexed (it is not in the
 * DOM either until it is read back).
 */

/** Fields that are payload or metadata rather than the output a person can read in the panel. */
const SKIP_KEYS = new Set([
    "data", // image / PDF base64 (ResultImage, a raw content block's source)
    "base64", // a structured file result's copy of the file
    "images",
    "originalFile", // an edit's whole old file
    "source", // a raw content block's source (`{type: "base64", data}`)
    "structuredPatch", // CLI hunks: DiffViewer draws `result.diff` or the edit's params, never this
    "type",
    "mediaType",
    "media_type",
]);

/** The longest JSON nesting searched inside a result (real results are two or three levels deep). */
const MAX_DEPTH = 6;

/**
 * The words of `result`, at most `limit` characters, joined in field order and separated by a newline so a query
 * never matches across two unrelated fields. Numbers, booleans and null carry no output text. Pure.
 */
export function toolResultText(result: unknown, limit: number): string {
    if (result == null || limit <= 0) return "";
    const parts: string[] = [];
    let used = 0;
    const append = (value: string): void => {
        if (!value || used >= limit) return;
        const sep = parts.length > 0 ? "\n" : "";
        const room = limit - used - sep.length;
        if (room <= 0) return;
        const text = value.length > room ? value.slice(0, room) : value;
        parts.push(sep + text);
        used += sep.length + text.length;
    };
    const walk = (value: unknown, depth: number): void => {
        if (used >= limit || value == null || depth > MAX_DEPTH) return;
        if (typeof value === "string") {
            append(value);
            return;
        }
        if (Array.isArray(value)) {
            for (const item of value) {
                if (used >= limit) break;
                walk(item, depth + 1);
            }
            return;
        }
        if (typeof value !== "object") return;
        for (const [key, item] of Object.entries(value as Record<string, unknown>)) {
            if (SKIP_KEYS.has(key)) continue;
            walk(item, depth + 1);
            if (used >= limit) break;
        }
    };
    walk(result, 0);
    return parts.join("");
}
