// @vitest-environment node
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";
import { execute, planRuns } from "./campaign.mjs";

const run = (id, over = {}) => ({ runId: id, valid: true, markers: { t1Ms: 1 }, invalidReasons: [], notes: [], ...over });

describe("planRuns", () => {
    it("lists first launches, cold, warm, then memory passes, each numbered from one", () => {
        expect(planRuns({ first: 1, cold: 2, warm: 2, memory: 1 })).toEqual([
            { kind: "first", seq: 1 }, { kind: "cold", seq: 1 }, { kind: "cold", seq: 2 }, { kind: "warm", seq: 1 }, { kind: "warm", seq: 2 }, { kind: "memory", seq: 1 },
        ]);
        expect(planRuns({ first: 0, cold: 0, warm: 3, memory: 0 })).toHaveLength(3);
        expect(planRuns()).toHaveLength(12);
    });
});

describe("execute", () => {
    it("makes each run, writes it as it ends and prints it with its notes", async () => {
        const written = [];
        const lines = [];
        const done = await execute({ plan: planRuns({ first: 0, warm: 2, memory: 1 }), make: async (s) => ({ run: run(`${s.kind}-${s.seq}`, s.kind === "memory" ? { notes: ["S0 tree at the last sample: a x2"] } : {}) }), write: (r) => written.push(r.runId), log: (l) => lines.push(l) });
        expect(written).toEqual(["warm-1", "warm-2", "memory-1"]);
        expect(done).toHaveLength(3);
        expect(lines.some((l) => /NOTE S0 tree at the last sample/.test(l))).toBe(true);
    });
    it("stops before a run that would start after the time cap, and says how many were left", async () => {
        let t = 0;
        const lines = [];
        const done = await execute({ plan: planRuns({ first: 0, warm: 5, memory: 0 }), make: async (s) => ((t += 10 * 60000), { run: run(`w-${s.seq}`) }), write: () => {}, now: () => t, capMs: 25 * 60000, log: (l) => lines.push(l) });
        expect(done).toHaveLength(3);
        expect(lines.at(-1)).toMatch(/2 run\(s\) were not made/);
    });
    it("refuses to go on when the host is not quiet", async () => {
        await expect(execute({ plan: planRuns({ warm: 1, first: 0, memory: 0 }), make: async () => ({ skipped: "another agent is running" }), write: () => {}, log: () => {} })).rejects.toThrow(/not quiet: another agent/);
    });
});
