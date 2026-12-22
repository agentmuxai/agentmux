// @vitest-environment node
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";
import { sampleRun } from "./core/testdata.mjs";
import { selfcheckProblems } from "./selfcheck.mjs";

const launch = (over = {}) => ({ ...sampleRun({ kind: "warm" }), invalidReasons: [], notes: [], ...over });

describe("selfcheckProblems", () => {
    it("passes runs whose only fault is the agent-ready marker, which is not built yet", () => {
        const r = launch({ valid: false, invalidReasons: ["marker t4Ms was not reached"] });
        expect(selfcheckProblems([r])).toEqual([]);
    });
    it("reports a command-line run that never reached the end of the reply: that marker is measured in a terminal", () => {
        const r = launch({ valid: false, invalidReasons: ["marker t4Ms was not reached"] });
        r.product = { ...r.product, kind: "cli" };
        expect(selfcheckProblems([r])[0]).toMatch(/marker t4Ms was not reached/);
    });
    it("reports any other invalid reason, with the run it came from", () => {
        const r = launch({ invalidReasons: ["marker t1Ms was not reached"] });
        expect(selfcheckProblems([r])[0]).toMatch(/marker t1Ms was not reached/);
    });
    it("reports a memory pass with too few samples or a tree of one process", () => {
        const few = { ...sampleRun({ kind: "memory" }), invalidReasons: [], notes: [], states: { S0: { samples: [1, 2, 3], processCount: 5 } } };
        expect(selfcheckProblems([few])[0]).toMatch(/too few samples/);
        const one = { ...few, states: { S0: { samples: Array(60).fill(1), processCount: 1 } } };
        expect(selfcheckProblems([one])[0]).toMatch(/only 1 process/);
    });
    it("does not fail a run for processes the product left behind: that is a note, not a fault", () => {
        expect(selfcheckProblems([launch({ notes: ["2 process(es) were still running after the product quit and were ended"] })])).toEqual([]);
    });
});
