#!/usr/bin/env node
// Copyright 2026, AgentMux Corp
// SPDX-License-Identifier: Apache-2.0

// The red-nightly rule (docs/specs/SPEC_ROBUST_CI_AND_RELEASE_2026_12_03.md item 6). A scheduled workflow whose last two scheduled
// runs on main both failed is reported to its owner, as the body of ONE standing issue; nothing is reported while every scheduled
// workflow is green or has failed only once. A cancelled or skipped run says nothing either way and is passed over.
//
//   node scripts/red-watch.mjs [--repo agentmuxai/agentmux] [--dir .github/workflows] [--runs 2] [--run-url <url>]
//
// The owner is the `# owner: <seat> (<leader>'s seat)` line of the workflow (scripts/workflow-owners.test.mjs keeps every
// scheduled workflow's). stdout is empty when nothing is red (the workflow closes its standing issue then). Exit 0 always.
import { readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { pathToFileURL } from "node:url";
import { realGet } from "./release-channels.mjs";
import { code } from "./release-watch.mjs";

const OWNER = /^# owner: (\S+) \(([^)]*)\)[ \t]*$/m;
const RED = ["failure", "timed_out"];
const SKIPPED = ["cancelled", "skipped", "neutral", "stale"];
const PAGE = 10;
const MAX_PAGES = 5;

/** The scheduled workflows of a directory: `[{ file, owner, leader }]`, owner "none" when the header has no owner line. */
export function scheduledWorkflows(dir) {
    return readdirSync(dir)
        .filter((f) => /\.ya?ml$/.test(f))
        .flatMap((file) => {
            const text = readFileSync(join(dir, file), "utf8").replace(/\r\n/g, "\n");
            if (!/^[ \t]+schedule:[ \t]*$/m.test(text)) return [];
            const m = text.match(OWNER);
            return [{ file, owner: m ? m[1] : "none", leader: m ? m[2].replace(/'s seat$/, "") : "" }];
        })
        .sort((a, b) => a.file.localeCompare(b.file));
}

/**
 * How a workflow stands, from its completed scheduled runs on main, newest first: `{ red: <consecutive red runs, newest first>, since, ended }`.
 * Runs that were cancelled or skipped are passed over; the streak ends at the first run that is not red, and `ended` says one was found.
 */
export function streak(runs) {
    const counted = runs.filter((r) => !SKIPPED.includes(r.conclusion));
    const red = [];
    let ended = false;
    for (const r of counted) {
        if (!RED.includes(r.conclusion)) {
            ended = true;
            break;
        }
        red.push(r);
    }
    return { red, since: red.length ? red[red.length - 1].created_at : null, ended };
}

/** Is a workflow red by the rule: at least `need` red scheduled runs in a row, the newest first. */
export const isRed = (runs, need = 2) => streak(runs).red.length >= need;

/** The issue's body, or "" when no workflow is red. `reds` is `[{ file, owner, leader, red: [run], since }]`. */
export function render({ reds, need = 2, runUrl = "", repo = "agentmuxai/agentmux" }) {
    if (reds.length === 0) return "";
    const lines = [
        `## ${reds.length === 1 ? "A scheduled workflow is" : `${reds.length} scheduled workflows are`} red`,
        "",
        `Each failed its last ${need} scheduled runs on main. The owner is named in the workflow's header. This issue closes by itself when every scheduled workflow's latest run has passed.`,
        "",
        "| Workflow | Owner | Red runs in a row | Red since | Latest run |",
        "|---|---|---|---|---|",
    ];
    for (const w of reds) {
        const latest = w.red[0];
        lines.push(`| ${code(w.file, 50)} | ${code(w.owner, 20)}${w.leader ? ` (${code(w.leader, 20)})` : ""} | ${w.red.length} | ${code(String(w.since).slice(0, 10), 12)} | [run ${Number(latest.id)}](https://github.com/${repo}/actions/runs/${Number(latest.id)}) |`);
    }
    if (runUrl) lines.push("", `[This check](${runUrl})`);
    return lines.join("\n") + "\n";
}

async function json(get, url) {
    const res = await get(url);
    if (res.status < 200 || res.status > 299) throw new Error(`GET ${new URL(url).pathname} answered ${res.status}`);
    return JSON.parse(Buffer.from(res.bytes).toString("utf8"));
}

/**
 * A workflow's streak, read page by page until a run ends it (one that is neither red nor passed over) or its history is used up, at most
 * MAX_PAGES pages. The newest runs can all be cancelled or skipped, with the failures behind them, so one page can't say. When the limit
 * is reached with no ending run: a streak that already has `need` red runs is red (its length and start are a lower bound); otherwise the
 * history is not read far enough to say, so this throws, and the caller counts the workflow as unread, never as green.
 */
async function readStreak(get, repo, file, need) {
    const runs = [];
    for (let page = 1; page <= MAX_PAGES; page++) {
        const { workflow_runs: got } = await json(get, `https://api.github.com/repos/${repo}/actions/workflows/${encodeURIComponent(file)}/runs?event=schedule&branch=main&status=completed&per_page=${PAGE}&page=${page}`);
        runs.push(...got);
        const s = streak(runs);
        if (s.ended || got.length < PAGE) return s;
    }
    const s = streak(runs);
    if (s.red.length >= need) return s;
    throw new Error(`the last ${runs.length} scheduled runs of ${file} are all cancelled or skipped, or fewer than ${need} red: not read far enough to say`);
}

/**
 * The watched workflows that are red, and the ones that could not be read: `{ reds, unread }`. A workflow that cannot be read (a rate
 * limit, a server error) is not evidence that it is green, so the caller must not close the issue on an answer that has one.
 */
export async function findReds({ workflows, repo, get, need = 2 }) {
    const reds = [];
    const unread = [];
    for (const w of workflows) {
        try {
            const s = await readStreak(get, repo, w.file, need);
            if (s.red.length >= need) reds.push({ ...w, ...s });
        } catch (e) {
            console.error(`${w.file}: ${e.message}`);
            unread.push(w.file);
        }
    }
    return { reds, unread };
}

/** The standing issue's body for the workflows (empty: none is red). Throws when nothing is red among the ones that could be read but some could not be read: that is not an all-clear. */
export async function report({ workflows, repo, get, need = 2, runUrl = "" }) {
    const { reds, unread } = await findReds({ workflows, repo, get, need });
    if (reds.length === 0 && unread.length) throw new Error(`${unread.length} scheduled workflow(s) could not be read, so no all-clear: ${unread.join(", ")}`);
    return render({ reds, need, runUrl, repo });
}

async function main(argv) {
    const arg = (n, d) => (argv.includes(n) ? argv[argv.indexOf(n) + 1] : d);
    const repo = arg("--repo", "agentmuxai/agentmux");
    const body = await report({ workflows: scheduledWorkflows(arg("--dir", ".github/workflows")), repo, get: realGet(), need: Number(arg("--runs", 2)), runUrl: arg("--run-url", "") });
    if (body) process.stdout.write(body);
}

if (import.meta.url === pathToFileURL(process.argv[1] ?? "").href) main(process.argv.slice(2)).catch((e) => (console.error(e.message), process.exit(2)));
