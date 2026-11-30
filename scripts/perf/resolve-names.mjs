// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
/*
 * Readable names for the page's `[perf]` lines.
 *
 * A released build is minified, so a long-frame line names its slowest scripts as `bpe @ index-B5vmZxQ5.js:482391`:
 * the bundle and a character offset into it. The bundle's source map says which source file and line that offset is,
 * and the function's own name. This reads the build's `.js` and `.js.map` (the build always emits both, so an
 * installed app has them) and rewrites the position into `@ frontend/app/view/agent/stream-scheduler.ts:412 [flush]`.
 *
 * Read only, offline, and applied by the reader (host-log-summary.mjs `--dist`), never in the page: the page keeps
 * logging the cheap `file:offset`. A position it cannot resolve (no map for that bundle, an offset past the end) is
 * left exactly as it was, so a line is never made worse.
 */
import { existsSync, readFileSync } from "node:fs";
import { join } from "node:path";
import sourceMap from "source-map-js";

const { SourceMapConsumer } = sourceMap;

/** `@ <bundle>.js:<offset>`, the form `describeScript` (frontend/perf/long-frames.ts) writes. */
const POSITION = /@ ([\w.-]+\.js):(\d+)/g;

/** The source path as a person reads it: no `../` climbing out of the bundle's folder, no leading `./`. */
export function tidySource(source) {
    return source
        .replace(/\\/g, "/")
        .replace(/^webpack:\/\/[^/]*\//, "")
        .replace(/^(\.\.\/|\.\/)+/, "");
}

/** The 1-based line and 0-based column of a character offset, given the offsets of the text's newlines. */
export function lineColumn(breaks, offset) {
    let lo = 0;
    let hi = breaks.length;
    while (lo < hi) {
        const mid = (lo + hi) >> 1;
        if (breaks[mid] < offset) lo = mid + 1;
        else hi = mid;
    }
    return { line: lo + 1, column: offset - (lo > 0 ? breaks[lo - 1] + 1 : 0) };
}

/** A resolver for the bundles in `dir` (the build's `dist/frontend`, with the bundles in it or in `assets/`). */
export function createResolver(dir) {
    const chunks = new Map();
    const load = (file) => {
        if (chunks.has(file)) return chunks.get(file);
        let chunk = null;
        for (const base of [dir, join(dir, "assets")]) {
            const js = join(base, file);
            if (!existsSync(js) || !existsSync(`${js}.map`)) continue;
            try {
                const text = readFileSync(js, "utf8");
                const breaks = [];
                for (let i = text.indexOf("\n"); i >= 0; i = text.indexOf("\n", i + 1)) breaks.push(i);
                chunk = { breaks, consumer: new SourceMapConsumer(JSON.parse(readFileSync(`${js}.map`, "utf8"))) };
            } catch {
                chunk = null;
            }
            break;
        }
        chunks.set(file, chunk);
        return chunk;
    };
    /** `{ source, line, name }` for an offset in a bundle, or null when it cannot be told. */
    const resolve = (file, offset) => {
        const chunk = load(file);
        if (!chunk) return null;
        const { line, column } = lineColumn(chunk.breaks, offset);
        const at = chunk.consumer.originalPositionFor({ line, column });
        if (!at || !at.source) return null;
        return { source: tidySource(at.source), line: at.line, name: at.name ?? null };
    };
    /** `text` with each `@ bundle.js:offset` replaced by `@ source:line [name]`; unresolved ones are kept. */
    const rewrite = (text) =>
        text.replace(POSITION, (whole, file, offset) => {
            const r = resolve(file, Number(offset));
            return r ? `@ ${r.source}:${r.line}${r.name ? ` [${r.name}]` : ""}` : whole;
        });
    return { resolve, rewrite };
}
