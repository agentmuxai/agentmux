// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Sampling a product's whole process tree: the headline memory number of the platform, once per interval, for a time or until
// an event. Spec: docs/specs/SPEC_COMPETITIVE_BENCHMARK_MEMORY_AND_LOAD_TIME_2026_12_07.md section 4.2.

import { median } from "./stats.mjs";
import { members } from "./tree.mjs";

/** One sample: the metric summed over the tree's members now, the member count, and whether a member could not be read. */
export async function sampleOnce(driver, rule, launchedAt, baseline) {
    const tree = members(await driver.processSnapshot(), rule, launchedAt, baseline);
    if (tree.length === 0) return { bytes: null, count: 0, partial: false };
    const m = await driver.memory(tree.map((p) => p.pid));
    return { bytes: m.bytes, count: tree.length, partial: Boolean(m.partial) };
}

/**
 * Samples every `intervalMs` for `seconds`, or until `until` (a promise) settles when it is given and `seconds` is the
 * shortest time to run. Returns `{ samples, processCount, partials }`: the byte values, the median member count, and how many
 * samples could not read every member. A sample with no members or no number is not a sample.
 */
export async function sampleFor(driver, { rule, launchedAt, baseline, seconds, intervalMs = 1000, until = null }) {
    const samples = [];
    const counts = [];
    let partials = 0;
    let done = until === null;
    until?.then(
        () => (done = true),
        () => (done = true),
    );
    const start = driver.now();
    while (true) {
        const s = await sampleOnce(driver, rule, launchedAt, baseline);
        if (s.bytes != null) {
            samples.push(s.bytes);
            counts.push(s.count);
            if (s.partial) partials++;
        }
        const elapsed = driver.now() - start;
        if (elapsed >= seconds * 1000 && done) break;
        await driver.sleep(intervalMs);
    }
    return { samples, processCount: Math.round(median(counts) ?? 0), partials };
}
