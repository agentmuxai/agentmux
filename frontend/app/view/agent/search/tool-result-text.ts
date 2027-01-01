// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The searchable text of a tool result (SPEC_AGENT_PANE_SEARCH_AND_DIM_MODE_2026_11_06 §4.2, revised): the words
 * its open panel draws, pulled out of whatever shape the provider gave the result (a raw string, Bash's
 * `stdout`/`stderr`, `{content}`/`{output}`, content-block arrays, Glob's `files`, Grep's `matches`, ...).
 * Terminal-preview text is decoded the same way the panel decodes it (`decodeTerminal`: ANSI colour/control
 * sequences removed, CR/backspace applied, tabs expanded) so a phrase the person can read is searchable too.
 *
 * Bounded: at most `limit` characters are collected, and payload fields that carry no readable output (image data, a
 * PDF's base64, the whole old file beside an edit's patch) are skipped so they cannot fill the budget ahead of the
 * text a person sees. A result unloaded from memory has no result to read and is not indexed (it is not in the
 * DOM either until it is read back).
 */

import { decodeTerminal } from "../preview-text/terminal";
import { OUTPUT_TAB_WIDTH } from "../preview-text/tabs";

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

/** Scalars that are metadata only when numeric/boolean (match positions, terminal status); a string under one of these
 *  names is still visible text, for example `{line: "error: foo"}` in a record table. */
const METADATA_SCALAR_KEYS = new Set(["exitCode", "interrupted", "line"]);

/** The longest JSON nesting searched inside a result (real results are two or three levels deep). */
const MAX_DEPTH = 6;

/** Characters that need the terminal decoder (same set as preview-text/terminal.ts), plus a leading echoed cursor reply. */
const NEEDS_TERMINAL_DECODE = /[\x00-\x08\x0b-\x1f\x7f\t]/;
const ECHOED_CURSOR_REPLY = /^\^\[\[\d+;\d+R/;

/**
 * The visible text of one terminal-rendered string, bounded: at most a small multiple of `room` raw characters are
 * decoded (ANSI codes can make raw text longer than what is shown), and plain text that needs no decoding is cut
 * straight to `room`.
 */
function terminalDisplayText(value: string, room: number): string {
    const capped = value.length > room * 4 + 1024 ? value.slice(0, room * 4 + 1024) : value;
    if (!NEEDS_TERMINAL_DECODE.test(capped) && !ECHOED_CURSOR_REPLY.test(capped)) {
        return capped.length > room ? capped.slice(0, room) : capped;
    }
    return decodeTerminal(capped, OUTPUT_TAB_WIDTH, room)
        .map((line) => line.text)
        .join("\n");
}

/**
 * The words of `result`, at most `limit` characters, joined in field order and separated by a newline so a query
 * never matches across two unrelated fields. Strings carry their text; numbers and booleans render as their text
 * the way RecordTable's cells and CompactResult's JSON show them. Null and undefined carry no output text. With
 * `terminal` (default true for a direct call; `searchableText` turns it off for panels that draw their text raw),
 * every string is decoded as the terminal preview shows it. Pure.
 */
export function toolResultText(result: unknown, limit: number, terminal: boolean = true): string {
    if (result == null || limit <= 0) return "";
    const parts: string[] = [];
    let used = 0;
    const append = (value: string): void => {
        if (!value || used >= limit) return;
        const sep = parts.length > 0 ? "\n" : "";
        const room = limit - used - sep.length;
        if (room <= 0) return;
        const shown = terminal ? terminalDisplayText(value, room) : value;
        const text = shown.length > room ? shown.slice(0, room) : shown;
        if (!text) return;
        parts.push(sep + text);
        used += sep.length + text.length;
    };
    const walk = (value: unknown, depth: number): void => {
        if (used >= limit || value == null || depth > MAX_DEPTH) return;
        if (typeof value === "string") {
            append(value);
            return;
        }
        if (typeof value === "number" || typeof value === "boolean") {
            append(String(value));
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
            if (METADATA_SCALAR_KEYS.has(key) && (typeof item === "number" || typeof item === "boolean")) continue;
            walk(item, depth + 1);
            if (used >= limit) break;
        }
    };
    walk(result, 0);
    return parts.join("");
}
