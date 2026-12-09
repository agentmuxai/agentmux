// @vitest-environment node
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";
import { invalidReasons, judgeRun } from "./validity.mjs";
import { sampleRun } from "./testdata.mjs";

const steady = (n) => Array.from({ length: n }, () => 1000);

describe("invalidReasons", () => {
    it("passes a launch run that reached every marker in order", () => {
        expect(invalidReasons(sampleRun(), { quiesced: true, withinCap: true, processGaps: 0 })).toEqual([]);
    });
    it("names a marker that was not reached, and markers out of order", () => {
        const r = invalidReasons(sampleRun({ markers: { t1Ms: 900, t2Ms: 1200, t3Ms: 1500, t4Ms: null } }));
        expect(r).toEqual(["marker t4Ms was not reached"]);
        const o = invalidReasons(sampleRun({ markers: { t1Ms: 900, t2Ms: 800, t3Ms: 1500, t4Ms: 2600 } }));
        expect(o).toEqual(["the markers are out of order"]);
        expect(invalidReasons(sampleRun({ markers: { t1Ms: 900, t2Ms: 1200, t3Ms: 1500, t4Ms: 1000 } }))).toEqual([]);
        expect(invalidReasons(sampleRun({ markers: { t1Ms: 900, t2Ms: 1200, t3Ms: 1500, t4Ms: 800 } }))).toEqual(["the markers are out of order"]);
    });
    it("does not expect T4 of a product with no agent-ready detector, but still wants T1 to T3", () => {
        const noReady = { agentReadyMarker: false };
        expect(invalidReasons(sampleRun({ markers: { t1Ms: 900, t2Ms: 1200, t3Ms: 1500, t4Ms: null } }), noReady)).toEqual([]);
        expect(invalidReasons(sampleRun({ markers: { t1Ms: 900, t2Ms: 1200, t3Ms: null, t4Ms: null } }), noReady)).toEqual(["marker t3Ms was not reached"]);
    });
    it("names a quiet-check failure, a cap overrun and tree gaps", () => {
        const r = invalidReasons(sampleRun(), { quiesced: false, withinCap: false, processGaps: 2 });
        expect(r).toHaveLength(3);
        expect(r.join(" ")).toMatch(/not quiet.*time cap.*2 gap/);
    });
    it("names a product that updated itself during the run", () => {
        const run = sampleRun();
        run.product.versionAtEnd = "0.60.63";
        expect(invalidReasons(run)).toEqual(["the product changed version during the run (0.60.62 to 0.60.63)"]);
    });
    it("needs enough samples in every memory state and enough blocks in a growth run", () => {
        const mem = sampleRun({ kind: "memory", markers: {}, states: { S0: { samples: steady(60), processCount: 5 }, S1: { samples: steady(10), processCount: 6 } } });
        expect(invalidReasons(mem)).toEqual(["state S1 has 10 samples, under 30"]);
        expect(invalidReasons(sampleRun({ kind: "memory", markers: {}, states: {} }))).toEqual(["no memory state was recorded"]);
        const growth = sampleRun({ kind: "growth", markers: {}, states: {}, growth: { blockMinutes: 5, blocks: [1, 2, 3] } });
        expect(invalidReasons(growth)).toEqual(["growth has 3 blocks, under 4"]);
    });
});

describe("judgeRun", () => {
    it("sets valid and the reasons, and leaves the rest of the run alone", () => {
        const bad = judgeRun(sampleRun({ markers: { t1Ms: 1, t2Ms: 2, t3Ms: 3, t4Ms: null } }));
        expect(bad.valid).toBe(false);
        expect(bad.invalidReasons).toHaveLength(1);
        expect(bad.runId).toBe(sampleRun().runId);
        expect(judgeRun(sampleRun()).valid).toBe(true);
    });
});
