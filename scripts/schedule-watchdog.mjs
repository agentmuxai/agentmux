// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Starts a scheduled workflow that GitHub did not run, run by .github/workflows/schedule-watchdog.yml.
//
// GitHub drops some scheduled runs under load (2026-12-06 and 12-07: the cache clean-up's 06:30, 12:30 and 18:30 runs, and
// the nightly's 07:00 run, which started 13 hours late). A dropped run is not retried. For each workflow in WATCHED this finds
// the latest slot of its own `cron:` lines (read from the workflow file, so there is one source for the times); if the slot is
// more than the workflow's grace behind and the workflow has no run at all created since the slot, it starts the workflow with
// workflow_dispatch. Any run since the slot counts, a manual or a dispatched one too, so the watchdog starts a workflow once
// per missed slot and a second watchdog run (or a hand-started one) finds nothing to do. A scheduled run that is only late can
// still arrive after the grace and run beside the dispatched one: the grace is chosen to make that rare, not impossible.
//
// Usage: node scripts/schedule-watchdog.mjs [--dry-run]   (GH_TOKEN and GITHUB_REPOSITORY in the environment)

import { execFileSync } from "node:child_process";
import { readFileSync } from "node:fs";

const HOUR = 60 * 60 * 1000;
const MINUTE = 60 * 1000;
/** How far back a slot is looked for: more than a week, the longest cron used. */
const LOOKBACK = 8 * 24 * HOUR;

/**
 * The workflows to watch: the file, how late its run may be before it is started, and the inputs a started run needs.
 *
 * The nightlies get nine hours because GitHub starts them that late: from 17 to 27 December 2026 each came every day, 5.8 to
 * 9.7 hours after its time, 21 of the 22 within nine. With four hours the watchdog had started one already, so each ran twice
 * a day on all platforms. A late run can't end itself when one is there: the release check and the memory soak read the
 * newest run, and would find one that built nothing.
 */
export const WATCHED = [
    { file: "actions-cache-cleanup.yml", graceHours: 2, inputs: { dry_run: "false" } },
    { file: "ci-nightly-build.yml", graceHours: 9, inputs: {} },
    { file: "ci-nightly-artifacts.yml", graceHours: 9, inputs: {} },
];

const FIELDS = [
    { min: 0, max: 59 }, // minute
    { min: 0, max: 23 }, // hour
    { min: 1, max: 31 }, // day of month
    { min: 1, max: 12 }, // month
    { min: 0, max: 7 }, // day of week (0 and 7 are Sunday)
];

/** Whether `value` is one of what a cron field names: `*`, a number, a range, a list, and a step (`*\/6`, `1-5/2`). */
function fieldMatches(spec, value, { min, max }) {
    for (const part of spec.split(",")) {
        const [range, stepText] = part.split("/");
        const step = stepText === undefined ? 1 : Number(stepText);
        if (!Number.isInteger(step) || step < 1) throw new Error(`unsupported cron field: ${spec}`);
        let lo;
        let hi;
        if (range === "*") [lo, hi] = [min, max];
        else if (/^\d+-\d+$/.test(range)) [lo, hi] = range.split("-").map(Number);
        else if (/^\d+$/.test(range)) [lo, hi] = [Number(range), stepText === undefined ? Number(range) : max];
        else throw new Error(`unsupported cron field: ${spec}`);
        if (value >= lo && value <= hi && (value - lo) % step === 0) return true;
    }
    return false;
}

/** Whether the cron expression (UTC, five fields; day of month and month are matched as given) names the minute of `date`. */
export function cronMatches(cron, date) {
    const specs = cron.trim().split(/\s+/);
    if (specs.length !== 5) throw new Error(`unsupported cron: ${cron}`);
    const dow = date.getUTCDay();
    const values = [date.getUTCMinutes(), date.getUTCHours(), date.getUTCDate(), date.getUTCMonth() + 1, dow];
    return specs.every((spec, i) => fieldMatches(spec, values[i], FIELDS[i]) || (i === 4 && dow === 0 && fieldMatches(spec, 7, FIELDS[i])));
}

/** The latest minute at or before `now` that `cron` names, within the lookback; null when there is none. */
export function previousSlot(cron, now, lookback = LOOKBACK) {
    const start = Math.floor(now.getTime() / MINUTE) * MINUTE;
    for (let t = start; t > start - lookback; t -= MINUTE) {
        if (cronMatches(cron, new Date(t))) return new Date(t);
    }
    return null;
}

/** The `cron:` expressions of a workflow file's schedule (comment lines are not read). */
export function cronsOf(yaml) {
    return [...yaml.matchAll(/^\s*-\s*cron:\s*['"]([^'"]+)['"]/gm)].map((m) => m[1]);
}

/** The latest slot of any of `crons` at or before `now`. */
export function latestSlot(crons, now) {
    const slots = crons.map((c) => previousSlot(c, now)).filter(Boolean);
    return slots.length ? new Date(Math.max(...slots.map((s) => s.getTime()))) : null;
}

/**
 * What to do for one watched workflow: `{ dispatch: true, slot }` when its latest slot is more than the grace behind and
 * `ranSince(slot)` (whether it has any run created at or after the slot) says no; otherwise `{ dispatch: false, reason }`.
 */
export function decide({ crons, now, graceHours, ranSince }) {
    const slot = latestSlot(crons, now);
    if (!slot) return { dispatch: false, reason: "no slot" };
    if (now.getTime() - slot.getTime() < graceHours * HOUR) return { dispatch: false, reason: "within the grace", slot };
    if (ranSince(slot)) return { dispatch: false, reason: "ran since the slot", slot };
    return { dispatch: true, slot };
}

function gh(args) {
    return execFileSync("gh", args, { encoding: "utf8" }).trim();
}

function main() {
    const dry = process.argv.includes("--dry-run");
    const repo = process.env.GITHUB_REPOSITORY;
    if (!repo) throw new Error("GITHUB_REPOSITORY is not set");
    const now = new Date();
    let started = 0;
    for (const { file, graceHours, inputs } of WATCHED) {
        const crons = cronsOf(readFileSync(`.github/workflows/${file}`, "utf8"));
        const ranSince = (slot) => {
            const count = gh(["api", "-X", "GET", `repos/${repo}/actions/workflows/${file}/runs`, "-f", `created=>=${slot.toISOString().replace(/\.\d+Z$/, "Z")}`, "-f", "per_page=1", "--jq", ".total_count"]);
            return Number(count) > 0;
        };
        const verdict = decide({ crons, now, graceHours, ranSince });
        if (!verdict.dispatch) {
            console.log(`${file}: nothing to do (${verdict.reason}${verdict.slot ? `, slot ${verdict.slot.toISOString()}` : ""})`);
            continue;
        }
        const late = ((now.getTime() - verdict.slot.getTime()) / HOUR).toFixed(1);
        console.log(`${file}: no run since the slot of ${verdict.slot.toISOString()} (${late} h ago): ${dry ? "would start" : "starting"} it`);
        if (!dry) {
            const fields = Object.entries(inputs).flatMap(([k, v]) => ["-f", `${k}=${v}`]);
            gh(["workflow", "run", file, "--ref", "main", ...fields]);
        }
        started++;
    }
    console.log(`${started} workflow(s) ${dry ? "would be " : ""}started`);
}

if (import.meta.url === `file://${process.argv[1]}`) {
    try {
        main();
    } catch (e) {
        console.error(e);
        process.exit(1);
    }
}
