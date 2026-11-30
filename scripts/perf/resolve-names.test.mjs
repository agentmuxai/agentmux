// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
import { describe, expect, it } from "vitest";
import sourceMap from "source-map-js";
import { mkdirSync, mkdtempSync, readFileSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { createResolver, lineColumn, tidySource } from "./resolve-names.mjs";
import { summarize } from "./host-log-summary.mjs";

const CODE = "function a(){return 1}\nfunction f(n){let t=0;for(let i=0;i<n;i++)t+=i*2;return t}\n";

/** A two-line bundle with a hand-made source map, in an `assets/` folder like the real build's. */
function buildFixture() {
    const dist = mkdtempSync(join(tmpdir(), "resolve-names-"));
    mkdirSync(join(dist, "assets"));
    const gen = new sourceMap.SourceMapGenerator({ file: "index-TEST.js" });
    const at = (line, column, source, srcLine, srcColumn, name) =>
        gen.addMapping({ generated: { line, column }, original: { line: srcLine, column: srcColumn }, source, name });
    at(1, 0, "../../src/entry.ts", 1, 0, "a");
    at(2, 0, "../../src/stream.ts", 1, 0, "flushStream");
    at(2, CODE.split("\n")[1].indexOf("t+="), "../../src/stream.ts", 3, 4, "total");
    writeFileSync(join(dist, "assets", "index-TEST.js"), CODE);
    writeFileSync(join(dist, "assets", "index-TEST.js.map"), gen.toString());
    return dist;
}
const TOTAL_AT = CODE.indexOf("+=");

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

    it("names a minified position by its source file, line and function", () => {
        const r = createResolver(buildFixture()).resolve("index-TEST.js", TOTAL_AT);
        expect(r).toEqual({ source: "src/stream.ts", line: 3, name: "total" });
    });

    it("rewrites the positions in a line, leaves a bundle it has no map for as it was", () => {
        const line = `long-frame 300ms: scripts 280ms; 280ms user-callback FrameRequestCallback f @ index-TEST.js:${TOTAL_AT} (forced layout 90ms); 5ms event-listener onclick g @ other-ZZZ.js:12`;
        const out = createResolver(buildFixture()).rewrite(line);
        expect(out).toContain("FrameRequestCallback f @ src/stream.ts:3 [total] (forced layout 90ms)");
        expect(out).toContain("onclick g @ other-ZZZ.js:12");
        expect(out).not.toContain(`index-TEST.js:${TOTAL_AT}`);
    });

    it("leaves an offset past the end of the bundle alone", () => {
        const line = "1ms x f @ index-TEST.js:99999999";
        expect(createResolver(buildFixture()).rewrite(line)).toBe(line);
    });

    it("lets the summary group a log's scripts by source name with --dist", async () => {
        const dist = buildFixture();
        const logDir = mkdtempSync(join(tmpdir(), "resolve-log-"));
        const log = join(logDir, "v0.60.47.log");
        writeFileSync(log, `[perf] long-frame 300ms: scripts 280ms; 280ms user-callback FrameRequestCallback f @ index-TEST.js:${TOTAL_AT}\n`);
        const plain = await summarize([log]);
        const named = await summarize([log], { dists: new Map([["*", dist]]) });
        const keyOf = (v) => [...v.get("0.60.47").scripts.keys()][0];
        expect(keyOf(plain)).toBe("user-callback FrameRequestCallback f @ index-TEST.js");
        expect(keyOf(named)).toBe("user-callback FrameRequestCallback f @ src/stream.ts:3 [total]");
        expect(readFileSync(log, "utf8")).toContain("index-TEST.js:");
    });
});
