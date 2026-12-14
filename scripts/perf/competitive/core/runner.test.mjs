// @vitest-environment node
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";
import { fakeAdapter, fakeDriver, MB } from "./fakes.mjs";
import { assertRun } from "./schema.mjs";
import { runGrowth, runLaunch, runMemory, waitQuiet } from "./runner.mjs";

const product = { id: "demo", client: "desktop", kind: "desktop" };
const common = (driver, adapter) => ({ driver, adapter, product, harness: { commit: "abc", configHash: "def" }, profile: "monthly", seq: 1, ctx: {} });

describe("runLaunch", () => {
    it("measures the four markers from the launch and stores a valid run that conforms to the schema", async () => {
        const driver = fakeDriver();
        const adapter = fakeAdapter(driver);
        const { run } = await runLaunch({ ...common(driver, adapter), kind: "cold" });
        expect(run.markers).toEqual({ t1Ms: 900, t2Ms: 1200, t3Ms: 1500, t4Ms: 2600 });
        expect(run.valid).toBe(true);
        expect(run.kind).toBe("cold");
        expect(run.runId).toMatch(/^\d{8}T\d{6}Z-demo-cold-1$/);
        expect(run.product.version).toBe("1.2.3");
        expect(run.product.versionAtEnd).toBe("1.2.3");
        expect(() => assertRun(run)).not.toThrow();
        expect(adapter.calls).toEqual(["settings", "launch", "ready", "stop"]);
    });
    it("is valid without T4 when the adapter says it has no agent-ready marker", async () => {
        const driver = fakeDriver();
        const adapter = fakeAdapter(driver, { describe: () => ({ id: "demo", kind: "desktop", agentReadyMarker: false }), ready: async () => null });
        const { run } = await runLaunch({ ...common(driver, adapter), kind: "warm" });
        expect(run.markers.t4Ms).toBeNull();
        expect(run.invalidReasons).toEqual([]);
        expect(run.valid).toBe(true);
    });
    it("empties the cache for a cold launch only", async () => {
        const driver = fakeDriver();
        await runLaunch({ ...common(driver, fakeAdapter(driver)), kind: "cold" });
        await runLaunch({ ...common(driver, fakeAdapter(driver)), kind: "warm" });
        expect(driver.state.coldCalls).toBe(1);
    });
    it("is skipped, with the reason, when the host is not quiet; nothing is launched", async () => {
        const driver = fakeDriver();
        driver.state.quietOk = false;
        const adapter = fakeAdapter(driver);
        expect(await runLaunch({ ...common(driver, adapter), kind: "warm" })).toEqual({ skipped: "busy" });
        expect(adapter.calls).toEqual([]);
    });
    it("is invalid, with the reason, when the window never appears", async () => {
        const driver = fakeDriver({ firstWindow: async () => null });
        const { run } = await runLaunch({ ...common(driver, fakeAdapter(driver)), kind: "warm" });
        expect(run.valid).toBe(false);
        expect(run.markers).toMatchObject({ t1Ms: null, t2Ms: null, t3Ms: null });
        expect(run.invalidReasons).toContain("marker t1Ms was not reached");
    });
    it("is invalid when the product changed version while it ran", async () => {
        const driver = fakeDriver();
        let n = 0;
        const adapter = fakeAdapter(driver, { version: async () => (++n === 1 ? "1.2.3" : "1.2.4") });
        const { run } = await runLaunch({ ...common(driver, adapter), kind: "warm" });
        expect(run.invalidReasons).toEqual(["the product changed version during the run (1.2.3 to 1.2.4)"]);
    });
    it("ends what the product left running after it quit, and says so", async () => {
        const driver = fakeDriver();
        const adapter = fakeAdapter(driver, { stop: async () => {} });
        const { run } = await runLaunch({ ...common(driver, adapter), kind: "warm" });
        expect(run.notes[0]).toMatch(/2 process\(es\) were still running/);
        expect(driver.state.terminated.sort()).toEqual([100, 101]);
    });
});

describe("a run that goes wrong", () => {
    it("treats a ready that is not a time as not reached, so the run is invalid", async () => {
        const driver = fakeDriver();
        const adapter = fakeAdapter(driver, { ready: async () => ({ evidence: "accepted" }) });
        const { run } = await runLaunch({ ...common(driver, adapter), kind: "warm" });
        expect(run.markers.t4Ms).toBeNull();
        expect(run.valid).toBe(false);
        expect(run.invalidReasons).toContain("marker t4Ms was not reached");
    });
    it("ends the product and its tree when the driver throws mid-run, and passes the error on", async () => {
        const driver = fakeDriver({
            firstWindow: async () => {
                throw new Error("lost the window");
            },
        });
        const adapter = fakeAdapter(driver);
        await expect(runLaunch({ ...common(driver, adapter), kind: "warm" })).rejects.toThrow("lost the window");
        expect(adapter.calls).toContain("stop");
        expect(driver.state.procs.map((p) => p.pid)).toEqual([1]);
    });
    it("ends the product when a session throws during a memory run", async () => {
        const driver = fakeDriver();
        const adapter = fakeAdapter(driver, {
            session: async () => {
                throw new Error("no session");
            },
        });
        await expect(runMemory({ ...common(driver, adapter), states: ["S1"] })).rejects.toThrow("no session");
        expect(driver.state.procs.map((p) => p.pid)).toEqual([1]);
    });
    it("arms the screen watcher before the product is launched and disarms it afterwards, even when the run throws", async () => {
        const driver = fakeDriver();
        let armedAtLaunch = null;
        const adapter = fakeAdapter(driver, { launch: async () => ((armedAtLaunch = driver.state.armed), driver.spawn()) });
        await runLaunch({ ...common(driver, adapter), kind: "warm" });
        expect(armedAtLaunch).toBe(true);
        expect(driver.state.armed).toBe(false);
        const failing = fakeDriver({ firstWindow: async () => { throw new Error("boom"); } });
        await expect(runLaunch({ ...common(failing, fakeAdapter(failing)), kind: "warm" })).rejects.toThrow("boom");
        expect(failing.state.armed).toBe(false);
    });
    it("marks a launch run invalid when it ran past its time cap", async () => {
        const driver = fakeDriver();
        const adapter = fakeAdapter(driver, { stop: async () => driver.sleep(5000) });
        const { run } = await runLaunch({ ...common(driver, adapter), kind: "warm", capMs: 1000 });
        expect(run.invalidReasons).toContain("the run went past its time cap");
    });
});

describe("runMemory", () => {
    it("takes each state in turn with enough samples and the right session counts", async () => {
        const driver = fakeDriver();
        const adapter = fakeAdapter(driver);
        const { run } = await runMemory(common(driver, adapter));
        expect(Object.keys(run.states)).toEqual(["S0", "S1", "S5", "SW"]);
        expect(run.states.S0.samples.length).toBeGreaterThanOrEqual(60);
        expect(run.states.S0.samples[0]).toBe(150 * MB);
        expect(run.states.S0.processCount).toBe(2);
        expect(run.valid).toBe(true);
        expect(adapter.calls.filter((c) => c.startsWith("session"))).toEqual(["session:1:idle", "session:5:idle", "session:5:W1"]);
        expect(() => assertRun(run)).not.toThrow();
    });
    it("can take just some states", async () => {
        const driver = fakeDriver();
        const { run } = await runMemory({ ...common(driver, fakeAdapter(driver)), states: ["S0"] });
        expect(Object.keys(run.states)).toEqual(["S0"]);
    });
    it("counts partial reads as process-tree gaps and marks the run invalid", async () => {
        const driver = fakeDriver({ memory: async () => ({ bytes: 5, partial: true }) });
        const { run } = await runMemory({ ...common(driver, fakeAdapter(driver)), states: ["S0"] });
        expect(run.valid).toBe(false);
        expect(run.invalidReasons[0]).toMatch(/process tree had \d+ gap/);
    });
    it("takes no states and is invalid when the agent never became ready", async () => {
        const driver = fakeDriver();
        const adapter = fakeAdapter(driver, { ready: async () => null });
        const { run } = await runMemory(common(driver, adapter));
        expect(run.states).toEqual({});
        expect(run.valid).toBe(false);
        expect(run.invalidReasons).toContain("the agent was never ready before the run was measured");
        expect(adapter.calls.filter((c) => c.startsWith("session"))).toEqual([]);
    });
    it("does not need the agent to be ready for S0, which has no agent", async () => {
        const driver = fakeDriver();
        const adapter = fakeAdapter(driver, { ready: async () => null });
        const { run } = await runMemory({ ...common(driver, adapter), states: ["S0"] });
        expect(run.valid).toBe(true);
        expect(adapter.calls).not.toContain("ready");
    });
    it("gives the adapter the driver with the run's context", async () => {
        const driver = fakeDriver();
        let seen = null;
        const adapter = fakeAdapter(driver, { settings: async (ctx) => ((seen = ctx), {}) });
        await runMemory({ ...common(driver, adapter), ctx: { portable: "C:/Build" }, states: ["S0"] });
        expect(seen).toMatchObject({ portable: "C:/Build", driver });
    });
    it("measures nothing and is invalid when the product never shows content, and never types into it", async () => {
        const driver = fakeDriver({ firstContent: async () => null });
        const adapter = fakeAdapter(driver);
        const { run } = await runMemory({ ...common(driver, adapter), states: ["S0"] });
        expect(run.states).toEqual({});
        expect(run.invalidReasons).toContain("the product never showed content before the memory was measured");
        expect(driver.state.armOptions.echo).toBe(false);
    });
    it("waits for the content before it settles, and gives the screen watcher a folder for its pictures", async () => {
        const driver = fakeDriver();
        const seen = [];
        driver.firstContent = async () => (seen.push("content"), driver.state.t + 1200);
        const adapter = fakeAdapter(driver, { ready: async () => (seen.push("ready"), 1) });
        const { run } = await runMemory({ ...common(driver, adapter), ctx: { evidenceRoot: "C:/out/evidence" }, states: ["S0"] });
        expect(seen[0]).toBe("content");
        expect(driver.state.armOptions.evidenceDir).toBe(`C:/out/evidence/${run.runId}`);
    });
    it("is skipped when the host is not quiet", async () => {
        const driver = fakeDriver();
        driver.state.quietOk = false;
        expect(await runMemory(common(driver, fakeAdapter(driver)))).toEqual({ skipped: "busy" });
    });
});

describe("runGrowth", () => {
    it("records the memory at the end of each block", async () => {
        const driver = fakeDriver();
        const { run } = await runGrowth({ ...common(driver, fakeAdapter(driver)), minutes: 30, blockMinutes: 5 });
        expect(run.growth.blockMinutes).toBe(5);
        expect(run.growth.blocks).toHaveLength(6);
        expect(run.growth.blocks[0]).toBe(150 * MB);
        expect(run.valid).toBe(true);
        expect(() => assertRun(run)).not.toThrow();
    });
    it("stops at its deadline and does not run a block past it", async () => {
        const driver = fakeDriver();
        const { run } = await runGrowth({ ...common(driver, fakeAdapter(driver)), minutes: 30, blockMinutes: 5 });
        expect(run.growth.blocks).toHaveLength(6);
        expect(run.invalidReasons).not.toContain("the run went past its time cap");
    });
    it("does not measure anything when the agent never became ready", async () => {
        const driver = fakeDriver();
        const { run } = await runGrowth({ ...common(driver, fakeAdapter(driver, { ready: async () => null })), minutes: 30, blockMinutes: 5 });
        expect(run.growth.blocks).toEqual([]);
        expect(run.invalidReasons).toContain("the agent was never ready before the run was measured");
    });
    it("is invalid with too few blocks", async () => {
        const driver = fakeDriver();
        const { run } = await runGrowth({ ...common(driver, fakeAdapter(driver)), minutes: 10, blockMinutes: 5 });
        expect(run.valid).toBe(false);
        expect(run.invalidReasons[0]).toMatch(/growth has 2 blocks/);
    });
});

describe("waitQuiet", () => {
    const driverSaying = (answers) => {
        let n = 0;
        return { calls: () => n, quiesce: async () => answers[Math.min(n++, answers.length - 1)] };
    };
    it("tries again when the load alone said busy, and passes once a reading is quiet", async () => {
        const d = driverSaying([{ ok: false, reason: "averaged 14.5% busy", retry: true }, { ok: false, reason: "averaged 12% busy", retry: true }, { ok: true, reason: null }]);
        expect((await waitQuiet(d)).ok).toBe(true);
        expect(d.calls()).toBe(3);
    });
    it("gives up after its attempts, and never waits for a running AgentMux or agent: that does not pass by itself", async () => {
        const busy = driverSaying([{ ok: false, reason: "averaged 40% busy", retry: true }]);
        expect((await waitQuiet(busy)).ok).toBe(false);
        expect(busy.calls()).toBe(3);
        const running = driverSaying([{ ok: false, reason: "another agent or AgentMux process is running: claude.exe" }]);
        expect((await waitQuiet(running)).ok).toBe(false);
        expect(running.calls()).toBe(1);
    });
});
