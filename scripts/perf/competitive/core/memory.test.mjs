// @vitest-environment node
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";
import { fakeDriver, MB } from "./fakes.mjs";
import { sampleFor, sampleOnce, settleSteady, treeSummary } from "./memory.mjs";
import { baselineOf } from "./tree.mjs";

const rule = { roots: [100] };

async function started(driver) {
    const baseline = baselineOf(await driver.processSnapshot());
    const { startedAt } = await driver.spawn();
    return { baseline, launchedAt: startedAt };
}

describe("sampleOnce", () => {
    it("sums the metric over the tree and counts its members", async () => {
        const driver = fakeDriver();
        const { baseline, launchedAt } = await started(driver);
        expect(await sampleOnce(driver, rule, launchedAt, baseline)).toMatchObject({ bytes: 150 * MB, count: 2, partial: false });
    });
    it("has no number when the tree is gone, and passes on a partial read", async () => {
        const driver = fakeDriver();
        const { baseline, launchedAt } = await started(driver);
        driver.memory = async () => ({ bytes: 10, partial: true });
        expect((await sampleOnce(driver, rule, launchedAt, baseline)).partial).toBe(true);
        await driver.terminate([100, 101]);
        expect(await sampleOnce(driver, rule, launchedAt, baseline)).toMatchObject({ bytes: null, count: 0, partial: false });
    });
});

describe("sampleOnce with a driver that reads the memory with the process list", () => {
    it("takes the numbers from the list and makes no second call, and falls back to the second call when one is missing", async () => {
        const driver = fakeDriver();
        const { baseline, launchedAt } = await started(driver);
        const list = driver.processSnapshot;
        let second = 0;
        driver.memory = async (pids) => (second++, { bytes: 7, partial: false });
        driver.processSnapshot = async () => (await list()).map((p) => ({ ...p, privateBytes: p.pid === 100 ? 10 : 5 }));
        expect(await sampleOnce(driver, rule, launchedAt, baseline)).toMatchObject({ bytes: 15, count: 2, partial: false });
        expect(second).toBe(0);
        driver.processSnapshot = async () => (await list()).map((p) => ({ ...p, privateBytes: p.pid === 100 ? 10 : null }));
        expect(await sampleOnce(driver, rule, launchedAt, baseline)).toMatchObject({ bytes: 7, count: 2, partial: false });
        expect(second).toBe(1);
    });
    it("sums the working set beside the metric when every member says it, and keeps each sample's", async () => {
        const driver = fakeDriver();
        const { baseline, launchedAt } = await started(driver);
        const list = driver.processSnapshot;
        driver.processSnapshot = async () => (await list()).map((p) => ({ ...p, privateBytes: 50, workingSetBytes: p.pid === 100 ? 7 : 3 }));
        expect(await sampleOnce(driver, rule, launchedAt, baseline)).toMatchObject({ bytes: 100, workingSet: 10 });
        const r = await sampleFor(driver, { rule, launchedAt, baseline, seconds: 3, intervalMs: 1000 });
        expect(r.workingSet).toEqual(r.samples.map(() => 10));
        driver.processSnapshot = async () => (await list()).map((p) => ({ ...p, privateBytes: 50, workingSetBytes: p.pid === 100 ? 7 : null }));
        expect((await sampleFor(driver, { rule, launchedAt, baseline, seconds: 3, intervalMs: 1000 })).workingSet).toEqual([]);
    });
});

describe("sampleFor", () => {
    it("samples once an interval for the time asked", async () => {
        const driver = fakeDriver();
        const { baseline, launchedAt } = await started(driver);
        const r = await sampleFor(driver, { rule, launchedAt, baseline, seconds: 5, intervalMs: 1000 });
        expect(r.samples).toHaveLength(6);
        expect(r.processCount).toBe(2);
        expect(r.partials).toBe(0);
    });
    it("runs until the event when there is one, and at least the time asked", async () => {
        const driver = fakeDriver();
        const { baseline, launchedAt } = await started(driver);
        const until = driver.sleep(20000);
        const r = await sampleFor(driver, { rule, launchedAt, baseline, seconds: 5, intervalMs: 1000, until });
        expect(r.samples.length).toBeGreaterThanOrEqual(6);
    });
    it("counts the samples that could not read every member", async () => {
        const driver = fakeDriver();
        const { baseline, launchedAt } = await started(driver);
        let n = 0;
        driver.memory = async () => ({ bytes: 5, partial: ++n % 2 === 0 });
        const r = await sampleFor(driver, { rule, launchedAt, baseline, seconds: 3, intervalMs: 1000 });
        expect(r.partials).toBe(2);
    });
    it("keeps a steady cadence when a sample takes time, and goes on past the time until it has the samples asked for", async () => {
        const driver = fakeDriver();
        const { baseline, launchedAt } = await started(driver);
        const snapshot = driver.processSnapshot;
        driver.processSnapshot = async () => {
            await driver.sleep(1500); // a slow process list: each sample costs more than the interval
            return snapshot();
        };
        const few = await sampleFor(driver, { rule, launchedAt, baseline, seconds: 60, intervalMs: 1000 });
        expect(few.samples.length).toBeLessThan(45);
        const enough = await sampleFor(driver, { rule, launchedAt, baseline, seconds: 20, intervalMs: 1000, minSamples: 30 });
        expect(enough.samples.length).toBeGreaterThanOrEqual(30);
    });
    it("gives up on the samples asked for at three times the time", async () => {
        const driver = fakeDriver();
        const { baseline, launchedAt } = await started(driver);
        const t0 = driver.now();
        const r = await sampleFor(driver, { rule, launchedAt, baseline, seconds: 5, intervalMs: 1000, minSamples: 1000 });
        expect(driver.now() - t0).toBeLessThanOrEqual(16000);
        expect(r.samples.length).toBeLessThan(1000);
    });
});

describe("treeSummary", () => {
    it("counts the members' names, the most numerous first, as one line a person can check the tree rule against", () => {
        expect(treeSummary(["Hermes.exe", "python.exe", "Hermes.exe", "Hermes.exe", "gpu.exe"])).toBe("Hermes.exe x3, gpu.exe, python.exe");
        expect(treeSummary([])).toBe("");
    });
});

describe("settleSteady", () => {
    /** A driver whose memory is `curve(seconds since the start)` bytes. */
    async function withCurve(curve) {
        const driver = fakeDriver();
        const { baseline, launchedAt } = await started(driver);
        const t0 = driver.now();
        driver.memory = async () => ({ bytes: curve((driver.now() - t0) / 1000), partial: false });
        return { driver, baseline, launchedAt };
    }
    const options = (x) => ({ rule, ...x, minSeconds: 60, maxSeconds: 240, intervalMs: 2000 });
    it("waits the least time when the memory is already steady", async () => {
        const w = await withCurve(() => 200 * MB);
        const r = await settleSteady(w.driver, options(w));
        expect(r.steady).toBe(true);
        expect(r.seconds).toBeGreaterThanOrEqual(60);
        expect(r.seconds).toBeLessThan(70);
    });
    it("goes on past the least time while the memory is still falling, and stops when it flattens", async () => {
        const w = await withCurve((t) => (t < 100 ? 400 - t : 300) * MB);
        const r = await settleSteady(w.driver, options(w));
        expect(r.steady).toBe(true);
        expect(r.seconds).toBeGreaterThanOrEqual(100);
        expect(r.bytes).toBe(300 * MB);
    });
    it("gives up at the most time and says it was not steady", async () => {
        const w = await withCurve((t) => (600 - t) * MB);
        const r = await settleSteady(w.driver, options(w));
        expect(r.steady).toBe(false);
        expect(r.seconds).toBeGreaterThanOrEqual(240);
    });
});
