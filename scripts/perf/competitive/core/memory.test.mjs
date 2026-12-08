// @vitest-environment node
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";
import { fakeDriver, MB } from "./fakes.mjs";
import { sampleFor, sampleOnce } from "./memory.mjs";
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
        expect(await sampleOnce(driver, rule, launchedAt, baseline)).toEqual({ bytes: 150 * MB, count: 2, partial: false });
    });
    it("has no number when the tree is gone, and passes on a partial read", async () => {
        const driver = fakeDriver();
        const { baseline, launchedAt } = await started(driver);
        driver.memory = async () => ({ bytes: 10, partial: true });
        expect((await sampleOnce(driver, rule, launchedAt, baseline)).partial).toBe(true);
        await driver.terminate([100, 101]);
        expect(await sampleOnce(driver, rule, launchedAt, baseline)).toEqual({ bytes: null, count: 0, partial: false });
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
});
