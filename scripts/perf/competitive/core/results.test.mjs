// @vitest-environment node
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { mkdtempSync, readFileSync, rmSync, existsSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { monthOf, readRuns, runPath, summarizeRuns, upgradeRun, writeRun, writeSummary } from "./results.mjs";
import { sampleRun } from "./testdata.mjs";

const MB = 1024 * 1024;
let root;
beforeEach(() => {
    root = mkdtempSync(join(tmpdir(), "bench-results-"));
});
afterEach(() => rmSync(root, { recursive: true, force: true }));

const launch = (n, kind, t4, over = {}) => sampleRun({ runId: `r-${kind}-${n}`, kind, markers: { t1Ms: 900, t2Ms: 1200, t3Ms: 1500, t4Ms: t4 }, ...over });

describe("the store", () => {
    it("lays a run out by month, host and product, in UTC", () => {
        expect(monthOf("2026-12-31T23:30:00-05:00")).toBe("2027-01");
        const p = runPath("/r", sampleRun());
        expect(p.replace(/\\/g, "/")).toBe("/r/2026-12/win-test/agentmux/20261207T100000Z-agentmux-cold-1.json");
    });
    it("refuses a name that is not a safe file name", () => {
        expect(() => runPath(root, sampleRun({ runId: "../escape" }))).toThrow(/cannot be a folder or file name/);
    });
    it("writes a valid run once and refuses to replace it", () => {
        const path = writeRun(root, sampleRun());
        expect(JSON.parse(readFileSync(path, "utf8")).runId).toBe(sampleRun().runId);
        expect(existsSync(`${path}.tmp`)).toBe(false);
        expect(() => writeRun(root, sampleRun())).toThrow(/already stored/);
    });
    it("refuses a run that does not conform", () => {
        expect(() => writeRun(root, { ...sampleRun(), host: undefined })).toThrow(/not valid/);
    });
    it("reads a run of the current schema as it is, and refuses one newer than the harness reads", () => {
        const run = sampleRun();
        expect(upgradeRun(run)).toBe(run);
        expect(() => upgradeRun({ ...run, schemaVersion: 99 })).toThrow(/newer than this harness reads/);
    });
    it("reads back a month in a stable order, one host or all", () => {
        writeRun(root, launch(2, "cold", 2700));
        writeRun(root, launch(1, "cold", 2600));
        writeRun(root, launch(1, "cold", 2500, { host: { ...sampleRun().host, id: "mac-test", os: "macos" } }));
        expect(readRuns(root, "2026-12").map((r) => `${r.host.id}/${r.runId}`)).toEqual(["mac-test/r-cold-1", "win-test/r-cold-1", "win-test/r-cold-2"]);
        expect(readRuns(root, "2026-12", "win-test")).toHaveLength(2);
        expect(readRuns(root, "2026-11")).toEqual([]);
    });
});

describe("summarizeRuns", () => {
    const runs = () => [
        launch(1, "cold", 2600),
        launch(2, "cold", 2800),
        launch(3, "cold", 3000, { valid: false, invalidReasons: ["x"] }),
        sampleRun({ runId: "m1", kind: "memory", markers: {}, states: { S0: { samples: [100 * MB, 110 * MB, 120 * MB], processCount: 8 }, S5: { samples: [500 * MB, 520 * MB], processCount: 20 } } }),
        sampleRun({ runId: "g1", kind: "growth", markers: {}, states: {}, growth: { blockMinutes: 5, blocks: [100 * MB, 110 * MB, 120 * MB, 130 * MB] } }),
    ];

    it("summarizes load markers over valid runs only", () => {
        const p = summarizeRuns(runs(), "2026-12").products.agentmux;
        expect(p.runs).toBe(5);
        expect(p.validRuns).toBe(4);
        expect(p.markers.cold.t4Ms).toEqual({ n: 2, min: 2600, max: 2800, median: 2700 });
        expect(p.markers.warm).toBeUndefined();
    });
    it("summarizes memory per state with the median, the peak and the process count", () => {
        const p = summarizeRuns(runs(), "2026-12").products.agentmux;
        expect(p.memory.S0.median.median).toBe(110 * MB);
        expect(p.memory.S0.peak.median).toBe(120 * MB);
        expect(p.memory.S5.processCount.median).toBe(20);
    });
    it("gives the growth slope in bytes per minute and the last block", () => {
        const g = summarizeRuns(runs(), "2026-12").products.agentmux.growth;
        expect(g.slopeBytesPerMin.median).toBeCloseTo((10 * MB) / 5);
        expect(g.endBytes.median).toBe(130 * MB);
    });
    it("has growth null when there is no growth run, and refuses mixed hosts or months", () => {
        expect(summarizeRuns([launch(1, "cold", 2600)], "2026-12").products.agentmux.growth).toBeNull();
        expect(() => summarizeRuns([launch(1, "cold", 1), launch(2, "cold", 2, { host: { ...sampleRun().host, id: "other" } })], "2026-12")).toThrow(/more than one host/);
        expect(() => summarizeRuns([launch(1, "cold", 1)], "2027-01")).toThrow(/outside 2027-01/);
        expect(() => summarizeRuns([], "2026-12")).toThrow(/no runs/);
    });
    it("is stored beside the runs by writeSummary, and null with no runs", () => {
        expect(writeSummary(root, "2026-12", "win-test")).toBeNull();
        writeRun(root, launch(1, "cold", 2600));
        const s = writeSummary(root, "2026-12", "win-test");
        expect(s.products.agentmux.validRuns).toBe(1);
        expect(JSON.parse(readFileSync(join(root, "2026-12", "win-test", "summary.json"), "utf8")).month).toBe("2026-12");
    });
});
