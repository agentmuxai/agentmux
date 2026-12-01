// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
import { describe, expect, it } from "vitest";
import { mkdtempSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { delta, formatCompare, formatRun, readRun, summarizeRun } from "./perf-report.mjs";
import { censusTop, newRun, addCensus, parseCensus, parseStallRecord, parseTyping } from "./perf-report-parse.mjs";

const typing = (keys, median, p99, stalls250, causes = "forced-layout:3,ws-message:1") =>
    `[perf] typing key-to-paint window=60s surface=composer keys=${keys} median=${median}ms p95=${p99 - 50}ms p99=${p99}ms worst=${p99 + 100}ms stalls100=${stalls250 * 2} stalls250=${stalls250} causes=${causes} probe=0.020ms/key OVER-BUDGET`;
const census = (keys, panes, rows, sample = "") =>
    `[perf] census window=60s keys=${keys} panes=${panes}${sample}: ${rows}`;
const frame = (ms) => `[perf] long-frame ${ms}ms: scripts ${ms - 10}ms; ${ms - 10}ms user-callback FrameRequestCallback f @ index-A.js:100`;

const stall = (side, host, reason = "key-to-paint") =>
    `[perf] stall-record ${JSON.stringify({ reason, windowS: 15, keys: { n: 40, p50: 10, p99: 300, worst: 420 }, counts: {}, side, ...(host ? { host } : {}), entries: [] })}`;

function logOf(...lines) {
    const dir = mkdtempSync(join(tmpdir(), "perf-report-"));
    const path = join(dir, "v0.60.47.log");
    writeFileSync(path, lines.join("\n") + "\n");
    return path;
}

describe("the typing and census lines", () => {
    it("reads a typing window", () => {
        const w = parseTyping(typing(500, 20, 300, 4));
        expect(w).toMatchObject({ surface: "composer", keys: 500, median: 20, p99: 300, stalls250: 4, causes: { "forced-layout": 3, "ws-message": 1 } });
        expect(parseTyping("[perf] long-frame 90ms: x")).toBeNull();
    });

    it("reads a census window, with names that hold spaces and the sample note", () => {
        const w = parseCensus(
            census(600, 10, "SUSPECT ro div.agent-document-row 2500 (4.17/key) | mut childList div.x 50 (2.00/key) | ws message 30 (0.05/key)", " mut-sample=5s keys-in-sample=25")
        );
        expect(w.keys).toBe(600);
        expect(w.sampledKeys).toBe(25);
        expect(w.rows).toEqual([
            { group: "ro", name: "div.agent-document-row", n: 2500, suspect: true },
            { group: "mut", name: "childList div.x", n: 50, suspect: false },
            { group: "ws", name: "message", n: 30, suspect: false },
        ]);
    });

    it("adds windows up and ranks the rows by count per key, using each row's own keys", () => {
        const run = newRun();
        addCensus(run, parseCensus(census(100, 2, "ro div.a 300 (3.00/key) | ro div.b 40 (0.40/key)")));
        addCensus(run, parseCensus(census(300, 2, "ro div.a 300 (1.00/key)")));
        const top = censusTop(run);
        expect(top[0]).toMatchObject({ name: "div.a", n: 600, windows: 2 });
        expect(top[0].perKey).toBeCloseTo(1.5);
        expect(top[0].suspect).toBe(false);
        expect(top[1].name).toBe("div.b");
    });
});

describe("a run", () => {
    it("reports weighted percentiles, stalls per 1000 keys, causes, long frames and the census", async () => {
        const path = logOf(
            typing(1000, 10, 100, 2),
            typing(3000, 30, 300, 10, "forced-layout:9"),
            frame(300),
            frame(120),
            census(4000, 10, "ro div.agent-document-row 80000 (20.00/key)"),
            "[perf] some other line"
        );
        const sum = summarizeRun(await readRun([path]));
        const t = sum.typing.composer;
        expect(t).toMatchObject({ windows: 2, keys: 4000, median: 25, p99: 250, worstP99: 300, stalls250: 12, stalls250Per1000: 3 });
        expect(t.causes).toEqual({ "forced-layout": 12, "ws-message": 1 });
        expect(sum.frames).toMatchObject({ n: 2, max: 300 });
        expect(sum.census.top[0]).toMatchObject({ name: "div.agent-document-row", suspect: true });
        const text = formatRun(sum);
        expect(text).toContain("typing composer: 2 windows, 4000 keys");
        expect(text).toContain("over 250 ms 12 (3 per 1000 keys)");
        expect(text).toContain("SUSPECT ro div.agent-document-row");
    });

    it("says what it found when there are no lines", async () => {
        const text = formatRun(summarizeRun(await readRun([logOf("nothing here")])));
        expect(text).toContain("typing: no key-to-paint lines");
        expect(text).toContain("census: no lines");
    });
});

describe("before and after", () => {
    it("marks a metric that moved by a fifth or more", () => {
        expect(delta(1000, 600)).toBe("1000 -> 600 (-40%) better");
        expect(delta(100, 110)).toBe("100 -> 110 (+10%)");
        expect(delta(100, 150)).toBe("100 -> 150 (+50%) worse");
        expect(delta(0, 0)).toBe("0 -> 0");
    });

    it("compares two runs on p99, stalls and the census rows", async () => {
        const before = summarizeRun(await readRun([logOf(typing(2000, 20, 900, 40), census(2000, 1, "ro div.x 3000 (1.50/key)"), frame(400))]));
        const after = summarizeRun(await readRun([logOf(typing(2000, 18, 500, 10), census(2000, 1, "ro div.x 400 (0.20/key)"), frame(150))]));
        const text = formatCompare(before, after);
        expect(text).toContain("p99 ms: 900 -> 500 (-44%) better");
        expect(text).toContain("stalls over 250 ms per 1000 keys: 20 -> 5 (-75%) better");
        expect(text).toContain("census ro div.x: 1.50 -> 0.20 per key");
    });

    it("tallies the stall records by side, and the highest host load seen around one", async () => {
        const path = logOf(
            stall("page", { n: 14, avg: 20, peak: 41, srvPeak: 12, cefPeak: 5 }),
            stall("host-busy", { n: 14, avg: 80, peak: 97, srvPeak: 60, cefPeak: 22 }),
            stall("ipc-wait", undefined, "long-task"),
            stall("page", { n: 14, avg: 25, peak: 50 })
        );
        const sum = summarizeRun(await readRun([path]));
        expect(sum.stalls).toEqual({
            n: 4,
            bySide: { page: 2, "host-busy": 1, "ipc-wait": 1 },
            byReason: { "key-to-paint": 3, "long-task": 1 },
            hostPeak: 97,
            srvPeak: 60,
            cefPeak: 22,
            withHost: 3,
        });
        const text = formatRun(sum);
        expect(text).toContain("stall records: 4 by side page:2");
        expect(text).toContain("host CPU peak 97% (srv 60%, desktop host 22%) in 3 of them");
    });

    it("reads a stall record and skips a damaged one", () => {
        expect(parseStallRecord(stall("page", null))).toMatchObject({ reason: "key-to-paint", side: "page", host: null, worstKey: 420 });
        expect(parseStallRecord("[perf] stall-record {not json")).toBeNull();
        expect(parseStallRecord("[perf] long-frame 90ms")).toBeNull();
        expect(parseStallRecord('[perf] stall-record {"reason":"x"}')).toMatchObject({ side: "unknown" });
    });

    it("compares the stall records of two runs, and how many were on the host's side", async () => {
        const before = summarizeRun(await readRun([logOf(stall("host-busy", { n: 1, avg: 90, peak: 95 }), stall("ipc-wait"), stall("page"), stall("page"))]));
        const after = summarizeRun(await readRun([logOf(stall("page"))]));
        const text = formatCompare(before, after);
        expect(text).toContain("stall records: 4 -> 1 (-75%) better");
        expect(text).toContain("host's side (ipc-wait or host-busy): 2 -> 0 (-100%) better");
    });
});
