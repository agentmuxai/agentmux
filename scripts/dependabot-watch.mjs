#!/usr/bin/env node
// Copyright 2026, AgentMux Corp
// SPDX-License-Identifier: Apache-2.0

// What the Dependabot updates need from a person, as one list. Dependabot's runs are a workflow nobody opens, and the pull requests
// it opens wait for a review nobody is told about. This reads the open Dependabot pull requests and the recent Dependabot runs (as
// JSON files made by `gh`) and prints a Markdown body, or nothing when there is nothing to do. The body names pull requests (which
// are public) and counts runs, with a link to the runs page; it does not repeat what a failed run was about.
//
//   node scripts/dependabot-watch.mjs --prs prs.json --runs runs.json [--runs-url <url>] [--now <ISO>] [--stale-days 3] [--run-days 7]
//
// prs.json:  `gh pr list --author app/dependabot --state open --json number,title,url,createdAt,reviewDecision,statusCheckRollup`
// runs.json: the `workflow_runs` array of the Dependabot Updates workflow (`id`, `created_at`, `conclusion`, `display_title`, `html_url`)
//
// Exit 0 always; stdout is empty when there is nothing to report (the workflow closes its standing issue then).
import { readFileSync } from "node:fs";

const DAY = 24 * 3600 * 1000;

/** The failing required-looking checks of a pull request, by name. */
export function failingChecks(pr) {
    const out = [];
    for (const c of pr.statusCheckRollup ?? []) {
        const state = c.conclusion || c.state || "";
        if (["FAILURE", "TIMED_OUT", "ERROR", "STARTUP_FAILURE"].includes(state)) out.push(c.name || c.context || "(unnamed check)");
    }
    return [...new Set(out)];
}

/** The standing issue's body, or "" when no pull request has waited past `staleDays` and no run failed in the last `runDays`. */
export function render({ prs, runs, now, staleDays = 3, runDays = 7, runsUrl = "" }) {
    const stale = prs
        .map((pr) => ({ pr, age: (now - Date.parse(pr.createdAt)) / DAY }))
        .filter((x) => x.age >= staleDays)
        .sort((a, b) => b.age - a.age);
    const failed = runs
        .filter((r) => r.conclusion === "failure" && now - Date.parse(r.created_at) <= runDays * DAY)
        .sort((a, b) => Date.parse(b.created_at) - Date.parse(a.created_at));
    if (stale.length === 0 && failed.length === 0) return "";

    const lines = ["## Dependabot needs a person", ""];
    if (stale.length > 0) {
        lines.push(`### Pull requests open ${staleDays} days or more (${stale.length})`, "");
        lines.push("| PR | Age | Review | Failing checks |", "|---|---|---|---|");
        for (const { pr, age } of stale) {
            const bad = failingChecks(pr);
            lines.push(`| [#${pr.number}](${pr.url}) ${pr.title.replace(/\|/g, "/")} | ${Math.floor(age)} d | ${pr.reviewDecision || "none"} | ${bad.length ? bad.join(", ") : "none"} |`);
        }
        lines.push("", "A security update that stays open leaves the advisory open. Merge it (rebase it with `@dependabot rebase` when its base moved), or close it and say why.", "");
    }
    if (failed.length > 0) {
        lines.push(`### Dependabot runs that failed in the last ${runDays} days (${failed.length})`, "");
        const newest = failed[0].created_at.slice(0, 16).replace("T", " ");
        lines.push(`${failed.length} failed, the newest at ${newest}Z${runsUrl ? `: [the Dependabot runs](${runsUrl})` : "."}`, "");
        lines.push("Open a run and read its Errors table.", "");
    }
    return lines.join("\n");
}

function arg(name, def) {
    const i = process.argv.indexOf(name);
    return i >= 0 ? process.argv[i + 1] : def;
}

if (import.meta.url === `file://${process.argv[1].replace(/\\/g, "/")}` || process.argv[1]?.endsWith("dependabot-watch.mjs")) {
    const prs = JSON.parse(readFileSync(arg("--prs"), "utf8"));
    const runs = JSON.parse(readFileSync(arg("--runs"), "utf8"));
    const now = arg("--now") ? Date.parse(arg("--now")) : Date.now();
    const body = render({ prs, runs, now, staleDays: Number(arg("--stale-days", 3)), runDays: Number(arg("--run-days", 7)), runsUrl: arg("--runs-url", "") });
    if (body) process.stdout.write(body + "\n");
}
