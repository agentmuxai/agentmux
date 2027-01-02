// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// One command per computer for the repeat after a release: the like-for-like rows (first typed letter, memory with 1 and 5
// terminals, idle processor use, printing), then one line per row with the change since the last time.
//
//   node rerun.mjs --out <new folder> [--last <folder of the last time>] --host <name> --agentmux P [--wave P] [--warp P]
//
// Give each app as a copy of its own, never the one somebody works in.
// Only the apps given are run; all three take about an hour on a quiet computer, and far longer on a busy one.
// A run already in <out>/runs is kept unless it failed, so a stopped command can be
// started again. The options of compare.mjs can be added and win over the defaults here.

import { execFileSync } from "node:child_process";
import { existsSync, readdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { summarize } from "../core/stats.mjs";

const MB = 1024 * 1024;
const memory = (state) => (r) => r.kind === "memory" && r.state === state;
const ROWS = [
    { name: "First typed letter shown, s", pick: (r) => r.kind === "warm" && r.seq > 0, get: (x) => x.typedMs, unit: 1000, digits: 2 },
    { name: "Memory, 1 terminal, MB", pick: memory("one"), get: (x) => x.bytes, unit: MB, digits: 0 },
    { name: "Memory, 5 terminals, MB", pick: memory("five"), get: (x) => x.bytes, unit: MB, digits: 0 },
    { name: "Idle processor, 1 terminal, % of one core", pick: memory("one"), get: (x) => x.idle?.percentOfOneCore, unit: 1, digits: 1 },
    { name: "Printing 1 MB of text, s", pick: (r) => r.kind === "print", get: (x) => x.printMs, unit: 1000, digits: 2 },
];

/** A figure of one app in one row; a failed run counts for nothing. */
const figure = (runs, app, row) =>
    summarize(
        runs
            .filter((r) => r.product === app && row.pick(r) && !r.result.error)
            .map((r) => row.get(r.result))
            .filter((v) => v != null)
            .map((v) => v / row.unit),
    );

/** A change needs 3 runs on each side (one run has no range), ranges that part, and medians 10% or more apart. */
function since(now, last, digits) {
    if (!last.n) return "no earlier figure";
    const was = `was ${last.median.toFixed(digits)} (n=${last.n})`;
    if (!last.median) return was;
    const percent = ((now.median - last.median) / last.median) * 100;
    const enough = now.n >= 3 && last.n >= 3;
    const clear = enough && (now.min > last.max || now.max < last.min) && Math.abs(percent) >= 10;
    return `${was}, ${percent > 0 ? "+" : ""}${Math.round(percent)}%${clear ? "" : enough ? " (no clear change)" : " (too few runs to call)"}`;
}

/** One line per row, for the apps that have a run now. */
export function changeLines(now, last) {
    const apps = [...new Set(now.map((r) => r.product).filter(Boolean))].sort();
    return ROWS.map((row) => {
        const cells = apps.map((app) => {
            const s = figure(now, app, row);
            if (!s.n) return `${app}: not measured`;
            const range = `${s.min.toFixed(row.digits)} to ${s.max.toFixed(row.digits)}, n=${s.n}`;
            return `${app}: ${s.median.toFixed(row.digits)} (${range}), ${since(s, figure(last, app, row), row.digits)}`;
        });
        return `${row.name} | ${cells.join(" | ")}`;
    });
}

const hostOf = (runs) => runs.find((r) => r.kind === "host")?.result.id;

/** Figures of another computer say nothing about a change. */
export function otherHost(now, last) {
    const [a, b] = [hostOf(now), hostOf(last)];
    return a && b && a !== b ? `WARNING: the last time is from ${b}, this run from ${a}` : null;
}

const readRuns = (folder) => {
    const runs = join(folder, "runs");
    if (!existsSync(runs)) throw new Error(`${folder} has no runs folder`);
    return readdirSync(runs)
        .filter((f) => f.endsWith(".json"))
        .map((f) => JSON.parse(readFileSync(join(runs, f), "utf8")));
};

function main(args) {
    const value = (name) => args[args.indexOf(name) + 1];
    if (!args.includes("--out")) throw new Error("--out is required");
    const last = args.includes("--last") ? readRuns(value("--last")) : []; // before the long part: a wrong folder must not cost an hour
    const lean = ["--warm", "5", "--print", "3", "--memory", "3", "--idle-seconds", "60", "--rows", "like"];
    const compare = fileURLToPath(new URL("./compare.mjs", import.meta.url));
    execFileSync(process.execPath, [compare, "all", ...lean, ...args], { stdio: "inherit" });
    const now = readRuns(value("--out"));
    const lines = [otherHost(now, last), ...changeLines(now, last)].filter(Boolean).join("\n");
    writeFileSync(join(value("--out"), "changes.md"), `${lines}\n`);
    console.log(lines);
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) main(process.argv.slice(2));
