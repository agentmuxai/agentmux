// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
import { describe, expect, it } from "vitest";
import { buildSync } from "esbuild";
import { mkdirSync, mkdtempSync, readFileSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { createResolver, lineColumn, tidySource } from "./resolve-names.mjs";
import { summarize } from "./host-log-summary.mjs";

/** A minified bundle with a source map, built from two small sources, in an `assets/` folder like the real build's. */
function buildFixture() {
    const root = mkdtempSync(join(tmpdir(), "resolve-names-"));
    const src = join(root, "src");
    mkdirSync(src);
    writeFileSync(join(src, "entry.ts"), 'import { flushStream } from "./stream";\nexport const out = flushStream(3);\n');
    writeFileSync(
        join(src, "stream.ts"),
        "export function flushStream(n: number): number {\n    let total = 0;\n    for (let i = 0; i < n; i++) total += i * 2;\n    return total;\n}\n"
    );
    const dist = join(root, "dist");
    mkdirSync(join(dist, "assets"), { recursive: true });
    buildSync({
        entryPoints: [join(src, "entry.ts")],
        bundle: true,
        minify: true,
        sourcemap: "external",
        outfile: join(dist, "assets", "index-TEST.js"),
        logLevel: "silent",
    });
    return dist;
}

describe("resolve-names", () => {
    it("turns a character offset into a line and column", () => {
        const breaks = [4, 9]; // "abcd\nefgh\nij"
        expect(lineColumn(breaks, 0)).toEqual({ line: 1, column: 0 });
        expect(lineColumn(breaks, 3)).toEqual({ line: 1, column: 3 });
        expect(lineColumn(breaks, 5)).toEqual({ line: 2, column: 0 });
        expect(lineColumn(breaks, 10)).toEqual({ line: 3, column: 0 });
        expect(lineColumn([], 7)).toEqual({ line: 1, column: 7 });
    });

    it("tidies source paths", () => {
        expect(tidySource("../../src/stream.ts")).toBe("src/stream.ts");
        expect(tidySource("./a/b.ts")).toBe("a/b.ts");
        expect(tidySource(".." + String.fromCharCode(92) + "x" + String.fromCharCode(92) + "y.ts")).toBe("x/y.ts");
    });

    it("names a minified position by its source file and line", () => {
        const dist = buildFixture();
        const text = readFileSync(join(dist, "assets", "index-TEST.js"), "utf8");
        const offset = text.indexOf("i*2") >= 0 ? text.indexOf("i*2") : text.indexOf("+=");
        const r = createResolver(dist).resolve("index-TEST.js", offset);
        expect(r).not.toBeNull();
        expect(r.source).toMatch(/stream\.ts$/);
        expect(r.line).toBe(3);
    });

    it("rewrites the positions in a line, leaves a bundle it has no map for as it was", () => {
        const dist = buildFixture();
        const text = readFileSync(join(dist, "assets", "index-TEST.js"), "utf8");
        const offset = text.indexOf("+=");
        const line = `long-frame 300ms: scripts 280ms; 280ms user-callback FrameRequestCallback f @ index-TEST.js:${offset} (forced layout 90ms); 5ms event-listener onclick g @ other-ZZZ.js:12`;
        const out = createResolver(dist).rewrite(line);
        expect(out).toMatch(/FrameRequestCallback f @ .*stream\.ts:3/);
        expect(out).toContain("(forced layout 90ms)");
        expect(out).toContain("onclick g @ other-ZZZ.js:12");
        expect(out).not.toContain(`index-TEST.js:${offset}`);
    });

    it("leaves an offset past the end of the bundle alone", () => {
        const dist = buildFixture();
        const line = "1ms x f @ index-TEST.js:99999999";
        expect(createResolver(dist).rewrite(line)).toBe(line);
    });

    it("lets the summary group a log's scripts by source name with --dist", async () => {
        const dist = buildFixture();
        const text = readFileSync(join(dist, "assets", "index-TEST.js"), "utf8");
        const offset = text.indexOf("+=");
        const logDir = mkdtempSync(join(tmpdir(), "resolve-log-"));
        const log = join(logDir, "v0.60.47.log");
        writeFileSync(log, `[perf] long-frame 300ms: scripts 280ms; 280ms user-callback FrameRequestCallback f @ index-TEST.js:${offset}\n`);
        const plain = await summarize([log]);
        const named = await summarize([log], { dists: new Map([["*", dist]]) });
        const keyOf = (v) => [...v.get("0.60.47").scripts.keys()][0];
        expect(keyOf(plain)).toBe("user-callback FrameRequestCallback f @ index-TEST.js");
        expect(keyOf(named)).toMatch(/FrameRequestCallback f @ .*stream\.ts:3 \[total\]$/);
    });
});
