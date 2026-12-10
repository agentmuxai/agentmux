// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The benchmark's result store: one JSON file per run, laid out by month, host and product, and the per-host monthly summary
// computed from them. A summary is never edited by hand.
//   results/<yyyy-mm>/<host-id>/<product>/<run-id>.json
//   results/<yyyy-mm>/<host-id>/summary.json

import { existsSync, mkdirSync, readFileSync, readdirSync, renameSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { assertRun, assertSummary, SCHEMA_VERSION } from "./schema.mjs";
import { median, slope, summarize } from "./stats.mjs";

const SAFE = /^[A-Za-z0-9][A-Za-z0-9._-]*$/;
const MARKERS = ["t1Ms", "t2Ms", "t3Ms", "t4Ms"];

/**
 * Orders two version strings by their numbers, not their characters: 0.60.9 comes before 0.60.10, and 0.2.2-rc.5 before 0.2.2.
 * Returns a negative number, 0 or a positive number.
 */
export function compareVersions(a, b) {
    const split = (v) => {
        const [main, ...pre] = String(v).split("-");
        return { nums: main.split(/[^0-9]+/).filter(Boolean).map(Number), pre: pre.join("-") };
    };
    const x = split(a);
    const y = split(b);
    for (let i = 0; i < Math.max(x.nums.length, y.nums.length); i++) {
        const d = (x.nums[i] ?? 0) - (y.nums[i] ?? 0);
        if (d !== 0) return d;
    }
    if (x.pre === y.pre) return 0;
    if (!x.pre) return 1;
    if (!y.pre) return -1;
    return x.pre.localeCompare(y.pre, "en", { numeric: true });
}

/** "2026-12" for a run's start, in UTC, so a month does not depend on the host's time zone. */
export function monthOf(startedAt) {
    const d = new Date(startedAt);
    if (Number.isNaN(d.getTime())) throw new Error(`startedAt is not a date: ${startedAt}`);
    return d.toISOString().slice(0, 7);
}

function safe(part, what) {
    if (!SAFE.test(part)) throw new Error(`${what} ${JSON.stringify(part)} cannot be a folder or file name`);
    return part;
}

/** The folder of one host's runs in one month. */
export function hostDir(root, month, hostId) {
    return join(root, safe(month, "month"), safe(hostId, "host id"));
}

/** The file a run is stored in. */
export function runPath(root, run) {
    return join(hostDir(root, monthOf(run.startedAt), run.host.id), safe(run.product.id, "product id"), `${safe(run.runId, "run id")}.json`);
}

/** Validates `run` against the schema and stores it; refuses to replace a run that is already stored. Returns the path. */
export function writeRun(root, run) {
    assertRun(run);
    const path = runPath(root, run);
    if (existsSync(path)) throw new Error(`run ${run.runId} is already stored at ${path}`);
    mkdirSync(join(path, ".."), { recursive: true });
    const tmp = `${path}.tmp`;
    writeFileSync(tmp, `${JSON.stringify(run, null, 2)}\n`);
    renameSync(tmp, path);
    return path;
}

/**
 * Brings a run file of an older schema version to the current one. There is none older yet: a schema change adds its
 * step here, so a trend runs across the change.
 */
export function upgradeRun(run) {
    if (run.schemaVersion > SCHEMA_VERSION) throw new Error(`run ${run.runId} has schema version ${run.schemaVersion}, newer than this harness reads (${SCHEMA_VERSION})`);
    return run;
}

/** Every run of `month` (and of `hostId`, when given), upgraded and validated, in a stable order. */
export function readRuns(root, month, hostId) {
    const monthDir = join(root, safe(month, "month"));
    if (!existsSync(monthDir)) return [];
    const hosts = hostId ? [hostId] : readdirSync(monthDir, { withFileTypes: true }).filter((e) => e.isDirectory()).map((e) => e.name);
    const runs = [];
    for (const host of hosts.sort()) {
        const dir = join(monthDir, safe(host, "host id"));
        if (!existsSync(dir)) continue;
        for (const product of readdirSync(dir, { withFileTypes: true }).filter((e) => e.isDirectory()).map((e) => e.name).sort()) {
            for (const file of readdirSync(join(dir, product)).filter((f) => f.endsWith(".json")).sort()) {
                const run = upgradeRun(JSON.parse(readFileSync(join(dir, product, file), "utf8")));
                assertRun(run);
                runs.push(run);
            }
        }
    }
    return runs;
}


/** A product's load markers per launch kind: each marker summarized over its valid runs. */
function summarizeMarkers(runs) {
    const out = {};
    for (const kind of ["first", "cold", "warm"]) {
        const of = runs.filter((r) => r.kind === kind && r.valid);
        if (of.length === 0) continue;
        out[kind] = Object.fromEntries(MARKERS.map((m) => [m, summarize(of.map((r) => r.markers[m]))]));
    }
    return out;
}

/** A product's memory per state: the median and the peak of each valid run's samples, and the process count, over the runs. */
function summarizeMemory(runs) {
    const out = {};
    const names = new Set(runs.filter((r) => r.kind === "memory" && r.valid).flatMap((r) => Object.keys(r.states)));
    for (const name of [...names].sort()) {
        const states = runs.filter((r) => r.kind === "memory" && r.valid && r.states[name]).map((r) => r.states[name]);
        out[name] = {
            median: summarize(states.map((s) => median(s.samples))),
            peak: summarize(states.map((s) => Math.max(...s.samples))),
            processCount: summarize(states.map((s) => s.processCount)),
        };
    }
    return out;
}

/** The growth runs' slope (bytes per minute through the block values) and final block, over the valid runs; null with none. */
function summarizeGrowth(runs) {
    const of = runs.filter((r) => r.kind === "growth" && r.valid && r.growth);
    if (of.length === 0) return null;
    return {
        slopeBytesPerMin: summarize(of.map((r) => slope(r.growth.blocks.map((b, i) => [(i + 1) * r.growth.blockMinutes, b])))),
        endBytes: summarize(of.map((r) => r.growth.blocks[r.growth.blocks.length - 1])),
    };
}

/**
 * A product's memory runs may only be pooled when they measured the same thing: the metric of the newest valid memory or growth run, and
 * the runs without the ones that measured another. With no such run the metric is null.
 */
function oneMetric(runs) {
    const measured = (r) => r.kind === "memory" || r.kind === "growth";
    const newest = runs.filter((r) => measured(r) && r.valid).sort((a, b) => a.startedAt.localeCompare(b.startedAt)).at(-1);
    const metric = newest?.metric ?? null;
    return { metric, runs: runs.filter((r) => !measured(r) || r.metric === metric) };
}

/**
 * The third marker is pooled only over launches that measured the same thing: the rule of the newest valid launch (none is the first
 * echoed input), with the third marker of launches under another rule left out.
 */
function oneT3Rule(runs) {
    const launches = runs.filter((r) => r.kind !== "memory" && r.kind !== "growth" && r.valid);
    const rule = launches.sort((a, b) => a.startedAt.localeCompare(b.startedAt)).at(-1)?.t3Rule ?? null;
    return { rule, runs: runs.map((r) => ((r.t3Rule ?? null) === rule ? r : { ...r, markers: { ...r.markers, t3Ms: null } })) };
}

/** The monthly summary of `runs`, which must all be from one host and one month. */
export function summarizeRuns(runs, month) {
    if (runs.length === 0) throw new Error("no runs to summarize");
    const host = runs[0].host;
    if (runs.some((r) => r.host.id !== host.id)) throw new Error("runs from more than one host");
    if (runs.some((r) => monthOf(r.startedAt) !== month)) throw new Error(`runs outside ${month}`);
    const byProduct = new Map();
    for (const r of runs) byProduct.set(r.product.id, [...(byProduct.get(r.product.id) ?? []), r]);
    for (const [id, of] of byProduct) {
        if (new Set(of.map((r) => `${r.product.client}/${r.product.kind}`)).size > 1) {
            throw new Error(`product ${id} has runs of more than one client or kind: each client is its own product id, so a window is never pooled with a CLI`);
        }
    }
    const products = {};
    for (const [id, of] of [...byProduct].sort(([a], [b]) => a.localeCompare(b))) {
        const versions = [...new Set(of.map((r) => r.product.version))].sort(compareVersions);
        const pooled = oneMetric(of);
        const t3 = oneT3Rule(of);
        products[id] = {
            ...(pooled.metric ? { memoryMetric: pooled.metric } : {}),
            ...(t3.rule ? { t3Rule: t3.rule } : {}),
            client: of[0].product.client,
            kind: of[0].product.kind,
            version: versions[versions.length - 1],
            versions,
            runs: of.length,
            validRuns: of.filter((r) => r.valid).length,
            markers: summarizeMarkers(t3.runs),
            memory: summarizeMemory(pooled.runs),
            growth: summarizeGrowth(pooled.runs),
        };
    }
    const summary = { schemaVersion: SCHEMA_VERSION, month, host: { id: host.id, os: host.os, osBuild: host.osBuild }, products };
    assertSummary(summary);
    return summary;
}

/** Computes and stores the summary of one host's month from the stored runs. Returns the summary, or null when there are no runs. */
export function writeSummary(root, month, hostId) {
    const runs = readRuns(root, month, hostId);
    if (runs.length === 0) return null;
    const summary = summarizeRuns(runs, month);
    const path = join(hostDir(root, month, hostId), "summary.json");
    writeFileSync(path, `${JSON.stringify(summary, null, 2)}\n`);
    return summary;
}
