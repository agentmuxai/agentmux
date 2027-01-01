#!/usr/bin/env node
// Copyright 2026, AgentMux Corp
// SPDX-License-Identifier: Apache-2.0

// The release watcher's report (docs/specs/SPEC_ROBUST_CI_AND_RELEASE_2026_12_03.md item 1): the latest release, read through the
// channel ledger, as the body of one standing issue, or nothing when every channel that is on serves it (or has had less than its
// bound to catch up). Public facts only: the channel, the version it serves, how long it has been behind, a link to the run.
//
//   node scripts/release-watch.mjs [--repo agentmuxai/agentmux] [--bound-minutes 30] [--off channel=VARIABLE]... [--run-url <url>] [--now <ISO>]
//
// stdout is empty when there is nothing to report (the workflow closes its standing issue then). Exit 0 always.
import { pathToFileURL } from "node:url";
import { checkChannels, failing, realGet } from "./release-channels.mjs";

const MINUTE = 60_000;

/** "2 h 10 min" / "45 min": how long, in words a person reads at a glance. */
export function span(ms) {
    const min = Math.max(0, Math.floor(ms / MINUTE));
    return min >= 60 ? `${Math.floor(min / 60)} h ${String(min % 60).padStart(2, "0")} min` : `${min} min`;
}

/** A value read from a channel or the release, as an inert code span: capped, one line, no backtick, so an endpoint that serves hostile text cannot put markdown or a link in the issue. */
export function code(value, max = 60) {
    const clean = String(value ?? "").replace(/[\u0000-\u001f\u007f`|]/g, " ").replace(/\s+/g, " ").trim();
    return "`" + (clean.length > max ? clean.slice(0, max - 1) + "…" : clean || "-") + "`";
}

/** How long the website demo may lag before the standing issue names it: it follows by itself, so a day-long lag means it stopped. */
const DEMO_BOUND = 6 * 60 * MINUTE;

/** The issue's body, or "" when nothing is behind for longer than `boundMs` since the release was published. */
export function render({ tag, publishedAt, results, now, boundMs = 30 * MINUTE, runUrl = "" }) {
    const age = now - Date.parse(publishedAt);
    const bad = age > boundMs ? failing(results) : [];
    const demo = results["website-demo"];
    const lagging = demo?.advisory && age > DEMO_BOUND ? [["website-demo", demo]] : [];
    if (bad.length === 0 && lagging.length === 0) return "";
    const lines = [`## ${code(tag, 24)} has not reached every channel`, "", `Published ${span(age)} ago. A channel gets ${span(boundMs)} to catch up.`, "", "| Channel | State |", "|---|---|"];
    for (const [id, r] of [...bad, ...lagging]) lines.push(`| ${code(id, 30)} | ${code(r.status, 20)}${r.detail ? ` ${code(r.detail, 100)}` : ""} |`);
    if (lagging.length) lines.push("", "`website-demo` is advisory and stops nothing. It follows the release by itself, so a lag this long means it stopped: tell the website's owner (release skill, step 8).");
    lines.push("", "Run the republish for the channel named above (the workflow `release-channels.yml`, when it exists), or find why it stopped in the release run.");
    if (runUrl) lines.push("", `[This check](${runUrl})`);
    return lines.join("\n") + "\n";
}

function args(argv, name) {
    return argv.flatMap((a, i) => (a === name ? [argv[i + 1]] : []));
}

function arg(argv, name, def) {
    const i = argv.indexOf(name);
    return i >= 0 ? argv[i + 1] : def;
}

async function main(argv) {
    const repo = arg(argv, "--repo", "agentmuxai/agentmux");
    const get = realGet();
    const res = await get(`https://api.github.com/repos/${repo}/releases/latest`);
    if (res.status !== 200) throw new Error(`the latest release could not be read (${res.status})`);
    const rel = JSON.parse(Buffer.from(res.bytes).toString("utf8"));
    const results = await checkChannels({ tag: rel.tag_name, repo, get, advisory: ["homebrew", "aur"], off: Object.fromEntries(args(argv, "--off").map((x) => x.split("="))) });
    const now = arg(argv, "--now") ? Date.parse(arg(argv, "--now")) : Date.now();
    const body = render({ tag: rel.tag_name, publishedAt: rel.published_at, results, now, boundMs: Number(arg(argv, "--bound-minutes", 30)) * MINUTE, runUrl: arg(argv, "--run-url", "") });
    if (body) process.stdout.write(body);
}

if (import.meta.url === pathToFileURL(process.argv[1] ?? "").href) main(process.argv.slice(2)).catch((e) => (console.error(e.message), process.exit(2)));
