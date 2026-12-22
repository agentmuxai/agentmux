// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Writes the monthly report from the stored results: every host's summary for the month, the trend against the month before,
// and the flags, as Markdown (and the same as JSON beside it). It reads results and writes one report; it never runs a product.
//
//   node scripts/perf/competitive/report.mjs --results <results folder> --month 2026-12 [--out <folder>]
//
// Spec: docs/specs/SPEC_COMPETITIVE_BENCHMARK_MEMORY_AND_LOAD_TIME_2026_12_07.md section 9.

import { mkdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { pathToFileURL } from "node:url";
import { loadProducts } from "./core/config.mjs";
import { buildReport, renderMarkdown } from "./core/report.mjs";
import { readRuns, summarizeRuns } from "./core/results.mjs";

/** The month before `month` ("2026-01" gives "2025-12"). */
export function monthBefore(month) {
    const [y, m] = month.split("-").map(Number);
    return m === 1 ? `${y - 1}-12` : `${y}-${String(m - 1).padStart(2, "0")}`;
}

/** One summary per host for `month`, computed from the stored runs. */
export function summariesOf(root, month) {
    const runs = readRuns(root, month);
    const hosts = [...new Set(runs.map((r) => r.host.id))].sort();
    return hosts.map((id) => summarizeRuns(runs.filter((r) => r.host.id === id), month));
}

/** The report of `month` as `{ data, markdown }`. */
export function monthlyReport(root, month, products = loadProducts()) {
    const previousMonth = monthBefore(month);
    const data = buildReport({ month, previousMonth, summaries: summariesOf(root, month), previous: summariesOf(root, previousMonth), products });
    return { data, markdown: renderMarkdown(data) };
}

function main() {
    const argv = process.argv.slice(2);
    const arg = (name) => (argv.includes(`--${name}`) ? argv[argv.indexOf(`--${name}`) + 1] : undefined);
    const root = arg("results");
    const month = arg("month");
    if (!root || !/^\d{4}-\d{2}$/.test(month ?? "")) throw new Error("usage: report.mjs --results <results folder> --month YYYY-MM [--out <folder>]");
    const { data, markdown } = monthlyReport(root, month);
    if (data.platforms.length === 0) throw new Error(`no results for ${month} in ${root}`);
    const out = arg("out") ?? join(root, month);
    mkdirSync(out, { recursive: true });
    writeFileSync(join(out, "report.md"), markdown);
    writeFileSync(join(out, "report.json"), `${JSON.stringify(data, null, 2)}\n`);
    console.log(`${join(out, "report.md")}: ${data.platforms.length} host(s), ${data.flags.filter((f) => f.level === "attention").length} flag(s) that need a look`);
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
    try {
        main();
    } catch (e) {
        console.error(e.message);
        process.exit(2);
    }
}
