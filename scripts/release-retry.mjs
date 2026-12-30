#!/usr/bin/env node
// Copyright 2026, AgentMux Corp
// SPDX-License-Identifier: Apache-2.0

// Retry by rule (docs/specs/SPEC_ROBUST_CI_AND_RELEASE_2026_12_03.md item 4). A release run that failed for a known infrastructure
// reason is run again once, failed jobs only; any other failure stays red. The known reasons are scripts/release-retry-rules.json.
//
//   node scripts/release-retry.mjs [--repo agentmuxai/agentmux] [--hours 12] [--dry-run]
//
// It looks at the newest run of release.yml. It tries again only when that run is finished, failed, is its first attempt, is not
// older than --hours, its release is not yet public, and EVERY job that a re-run would run again (failed, timed out, cancelled) has a
// failure that matches a rule: a run with one failure the list does not know is a real failure, and re-running it would only hide that.
// A run whose release is public is never tried again: a re-run of its failed jobs can sign the manifest again, and `Publish release`
// then fails on a release that cannot be changed, which skips the jobs after it. The summary names jobs and rule ids, never log text.
// Exit 0 always.
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { pathToFileURL, fileURLToPath } from "node:url";
import { realGet } from "./release-channels.mjs";

const HERE = dirname(fileURLToPath(import.meta.url));
const TAIL_BYTES = 400_000;
const WINDOW_LINES = 60;
const NO_ERROR_LINES = 100;
/** The conclusions a re-run of the failed jobs would run again: every one of them must be a known failure. */
export const RERUN_CONCLUSIONS = ["failure", "timed_out", "cancelled"];
/** release-core.yml's job that makes the release public, by the name GitHub gives it inside the reusable workflow ("Release / Publish release"). */
export const PUBLISH_JOB = /(^| \/ )Publish release$/;

export const loadRules = (file = join(HERE, "release-retry-rules.json")) => JSON.parse(readFileSync(file, "utf8")).rules.map((r) => ({ ...r, re: new RegExp(r.pattern, "i") }));

/**
 * The part of a job's log that says why it failed: the lines just before each `##[error]` annotation (the failing step's end),
 * or the last lines when there is none. A message printed earlier by a try that then succeeded (cargo's "spurious network error"
 * warning, a registry's slow answer) is not in it, so it cannot make a real failure look like an infrastructure one.
 */
export function failureWindow(log) {
    const lines = log.split("\n");
    const marks = lines.flatMap((l, i) => (l.includes("##[error]") ? [i] : []));
    if (marks.length === 0) return lines.slice(-NO_ERROR_LINES).join("\n");
    const keep = new Set();
    for (const m of marks) for (let i = Math.max(0, m - WINDOW_LINES); i <= m; i++) keep.add(i);
    return [...keep].sort((a, b) => a - b).map((i) => lines[i]).join("\n");
}

/** A line of our own code's failing (a compile error, a failed test, a panic): when the failure window holds one, the job failed for it and no infrastructure message beside it explains it. */
const OWN_FAILURE = /error\[E\d+\]|test result: FAILED|panicked at|^(\S+Z )?FAIL /m;

/** The id of the rule a failed job's log matches at its end, or null: none when our own code's failure is in the window too. */
export function matchRule(log, rules) {
    const window = failureWindow(log);
    if (OWN_FAILURE.test(window)) return null;
    return rules.find((r) => r.re.test(window))?.id ?? null;
}

/** What to do with a finished run: `{ action: "retry" | "leave", reason, jobs: [{ name, rule }] }`. `all` is every job of the run
 *  ([{ name, conclusion }]), `failed` the ones a re-run would run again ([{ name, log }]). */
export function decide({ run, all, failed, rules, now = Date.now(), hours = 12 }) {
    if (run.status !== "completed" || run.conclusion !== "failure") return { action: "leave", reason: "the run did not fail", jobs: [] };
    if (run.run_attempt !== 1) return { action: "leave", reason: "this is already a second attempt: one retry only", jobs: [] };
    if (now - Date.parse(run.created_at) > hours * 3600_000) return { action: "leave", reason: `the run is older than ${hours} hours`, jobs: [] };
    if (failed.length === 0) return { action: "leave", reason: "no failed job was found", jobs: [] };
    const publish = all.filter((j) => PUBLISH_JOB.test(j.name));
    if (publish.length === 0) return { action: "leave", reason: "the run's publish job was not found, so the release may be public", jobs: [] };
    if (publish.some((j) => j.conclusion === "success")) return { action: "leave", reason: "the release is already public", jobs: [] };
    const jobs = failed.map((j) => ({ name: j.name, rule: matchRule(j.log, rules) }));
    const unknown = jobs.filter((j) => !j.rule);
    if (unknown.length) return { action: "leave", reason: `no rule matches the failure of: ${unknown.map((j) => j.name).join(", ")}`, jobs };
    return { action: "retry", reason: "every failed job matches a known infrastructure failure", jobs };
}

/** The summary line(s): job names and rule ids only. */
export function summary(d, runUrl = "") {
    const lines = [`**Release retry:** ${d.action === "retry" ? "trying the failed jobs again (once)" : "left as it is"}: ${d.reason}.`];
    for (const j of d.jobs) lines.push(`- ${j.name}: ${j.rule ?? "no rule"}`);
    if (runUrl) lines.push("", runUrl);
    return lines.join("\n") + "\n";
}

async function json(get, url, init) {
    const res = await get(url, init);
    if (res.status < 200 || res.status > 299) throw new Error(`${init?.method ?? "GET"} ${new URL(url).pathname} answered ${res.status}`);
    return res.bytes.length ? JSON.parse(Buffer.from(res.bytes).toString("utf8")) : {};
}

async function main(argv) {
    const arg = (n, d) => (argv.includes(n) ? argv[argv.indexOf(n) + 1] : d);
    const repo = arg("--repo", "agentmuxai/agentmux");
    const get = realGet();
    const api = `https://api.github.com/repos/${repo}`;
    const { workflow_runs: runs } = await json(get, `${api}/actions/workflows/release.yml/runs?per_page=1`);
    if (!runs.length) return console.log("No release run.");
    const run = runs[0];
    const { jobs } = await json(get, `${api}/actions/runs/${run.id}/jobs?per_page=100`);
    const failed = [];
    for (const j of jobs.filter((x) => RERUN_CONCLUSIONS.includes(x.conclusion))) {
        const res = await get(`${api}/actions/jobs/${j.id}/logs`);
        const bytes = res.status === 200 ? res.bytes.slice(-TAIL_BYTES) : new Uint8Array();
        failed.push({ name: j.name, log: Buffer.from(bytes).toString("utf8") });
    }
    const d = decide({ run, all: jobs, failed, rules: loadRules(), hours: Number(arg("--hours", 12)) });
    if (d.action === "retry" && !argv.includes("--dry-run")) await json(get, `${api}/actions/runs/${run.id}/rerun-failed-jobs`, { method: "POST" });
    process.stdout.write(summary(d, run.html_url));
}

if (import.meta.url === pathToFileURL(process.argv[1] ?? "").href) main(process.argv.slice(2)).catch((e) => (console.error(e.message), process.exit(2)));
