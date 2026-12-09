// @vitest-environment node
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";
import { readFileSync } from "node:fs";
import { fakeAdapter, fakeDriver } from "./core/fakes.mjs";
import { runLaunch } from "./core/runner.mjs";
import { assertRun } from "./core/schema.mjs";
import { args, DEFAULT_PROFILE, execute, PROFILES, planRuns } from "./campaign.mjs";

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

describe("the profile a campaign writes", () => {
    const required = ["--product", "agentmux", "--host", "h", "--hosts", "hosts.json", "--out", "out"];
    const schema = JSON.parse(readFileSync(new URL("./schema/run.schema.json", import.meta.url), "utf8"));
    it("is one the run schema accepts, by default and by name", () => {
        expect(PROFILES).toEqual(schema.properties.profile.enum);
        expect(args(required).profile).toBe(DEFAULT_PROFILE);
        expect(schema.properties.profile.enum).toContain(DEFAULT_PROFILE);
        expect(args([...required, "--profile", "selfcheck"]).profile).toBe("selfcheck");
    });
    it("refuses a name the schema does not know", () => {
        expect(() => args([...required, "--profile", "stage1"])).toThrow(/is not one of/);
    });
    it("gives a launch run the schema accepts (the run file is checked when it is written)", async () => {
        const driver = fakeDriver();
        const { run } = await runLaunch({ driver, adapter: fakeAdapter(driver), product: { id: "demo", client: "desktop", kind: "desktop" }, harness: { commit: "abc", configHash: "def" }, profile: args(required).profile, kind: "first", seq: 1, ctx: {} });
        expect(() => assertRun(run)).not.toThrow();
    });
});
