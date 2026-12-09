// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Sampling a product's whole process tree: the headline memory number of the platform, once per interval, for a time or until
// an event. Spec: docs/specs/SPEC_COMPETITIVE_BENCHMARK_MEMORY_AND_LOAD_TIME_2026_12_07.md section 4.2.

import { median } from "./stats.mjs";
import { members } from "./tree.mjs";

/**
 * One sample: the metric summed over the tree's members now, the member count, whether a member could not be read, their names, and
 * (where the driver reads it for every member) the working set summed the same way, recorded beside the metric.
 */
export async function sampleOnce(driver, rule, launchedAt, baseline) {
    const tree = members(await driver.processSnapshot({ memory: true }), rule, launchedAt, baseline);
    if (tree.length === 0) return { bytes: null, count: 0, partial: false, names: [] };
    const names = tree.map((p) => p.name);
    // A driver that reads the memory with the process list has already answered; otherwise the tree is read in a second call.
    if (tree.every((p) => typeof p.privateBytes === "number")) {
        const total = (key) => tree.reduce((sum, p) => sum + p[key], 0);
        const workingSet = tree.every((p) => typeof p.workingSetBytes === "number") ? total("workingSetBytes") : null;
        return { bytes: total("privateBytes"), count: tree.length, partial: false, names, workingSet };
    }
    const m = await driver.memory(tree.map((p) => p.pid));
    return { bytes: m.bytes, count: tree.length, partial: Boolean(m.partial), names };
}

/** The members' names counted, most numerous first, as one line: what a person checks the tree rule against. */
export function treeSummary(names) {
    const counts = new Map();
    for (const n of names) counts.set(n, (counts.get(n) ?? 0) + 1);
    return [...counts].sort((a, b) => b[1] - a[1] || a[0].localeCompare(b[0])).map(([n, c]) => (c > 1 ? `${n} x${c}` : n)).join(", ");
}

/**
 * Samples every `intervalMs` for `seconds`, or until `until` (a promise) settles when it is given and `seconds` is the
 * shortest time to run. The samples keep a steady cadence (the time a sample takes is taken out of the wait), and when each one is
 * slow (a process list and a memory read cost a second or more on some hosts) it goes on past `seconds`, up to three times as long,
 * until it has `minSamples`: a state with too few samples is not a median. Returns `{ samples, processCount, partials, tree, workingSet }`: the byte values, the median member count, how many
 * samples could not read every member, what the tree held at the last sample ("electron.exe x6, python.exe x2"), and the working-set values where the driver reads them. A sample with no members or no number is not a sample.
 */
export async function sampleFor(driver, { rule, launchedAt, baseline, seconds, intervalMs = 1000, until = null, minSamples = 0 }) {
    const samples = [];
    const counts = [];
    let partials = 0;
    let names = [];
    const workingSet = [];
    let done = until === null;
    until?.then(
        () => (done = true),
        () => (done = true),
    );
    const start = driver.now();
    for (let n = 1; ; n++) {
        const s = await sampleOnce(driver, rule, launchedAt, baseline);
        if (s.bytes != null) {
            samples.push(s.bytes);
            counts.push(s.count);
            names = s.names;
            if (s.workingSet != null) workingSet.push(s.workingSet);
            if (s.partial) partials++;
        }
        const elapsed = driver.now() - start;
        const enough = samples.length >= minSamples || elapsed >= seconds * 3000;
        if (elapsed >= seconds * 1000 && done && enough) break;
        const wait = start + n * intervalMs - driver.now();
        if (wait > 0) await driver.sleep(wait);
    }
    return { samples, processCount: Math.round(median(counts) ?? 0), partials, tree: treeSummary(names), workingSet };
}

/**
 * Waits until the tree's memory is steady before a state is sampled: at least `minSeconds` after the call, then until the last
 * `windowSeconds` of readings stay within `tolerance` of their median (a product that is still releasing its start-up memory
 * would otherwise be sampled on the way down), and for no longer than `maxSeconds`. Returns `{ steady, seconds, bytes }`: whether
 * it was steady when it stopped, how long it waited, and the last reading.
 */
export async function settleSteady(driver, { rule, launchedAt, baseline, minSeconds = 60, maxSeconds = 240, windowSeconds = 20, tolerance = 0.03, intervalMs = 2000 }) {
    const readings = [];
    const start = driver.now();
    let last = null;
    for (let n = 1; ; n++) {
        const s = await sampleOnce(driver, rule, launchedAt, baseline);
        const at = driver.now() - start;
        if (s.bytes != null) {
            last = s.bytes;
            readings.push({ at, bytes: s.bytes });
        }
        if (at >= minSeconds * 1000) {
            const recent = readings.filter((r) => r.at >= at - windowSeconds * 1000).map((r) => r.bytes);
            const mid = median(recent);
            const steady = recent.length >= 3 && mid > 0 && (Math.max(...recent) - Math.min(...recent)) / mid <= tolerance;
            if (steady || at >= maxSeconds * 1000) return { steady, seconds: Math.round(at / 1000), bytes: last };
        }
        const wait = start + n * intervalMs - driver.now();
        if (wait > 0) await driver.sleep(wait);
    }
}
