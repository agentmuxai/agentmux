#!/usr/bin/env node
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The Rust security scan runs after a merge, not on the pull request (.github/workflows/codeql.yml). This is what
// keeps a finding it makes from going unseen or going out in a release. Two uses:
//
//   node scripts/release-scan-gate.mjs release --repo owner/name --sha <40 hex> --tag vX.Y.Z
//     Run by release-core.yml (job `security-scan`), from main's copy, after it has scanned the tagged commit.
//     Refuses the release when there is no clean Rust scan of exactly this commit, or when that scan has a finding
//     the last release's scan did not have. A finding dismissed in code scanning does not count.
//
//   node scripts/release-scan-gate.mjs main --repo owner/name
//     Run by codeql.yml after a Rust scan of main. Fails while main has an open Rust finding, so the job stays red
//     until someone fixes or dismisses it.
//
// The repository's logs are public: only alert links are printed (the alert itself needs write access to open),
// never a finding's rule, file or text.

import { execFileSync } from "node:child_process";
import { pathToFileURL } from "node:url";

export const CATEGORY = "/language:rust";
const SHA_RE = /^[0-9a-f]{40}$/;
const TAG_RE = /^v(\d+)\.(\d+)\.(\d+)$/;
const PAGES = 40; // of 100 analyses of one ref: weeks of main

function ghCli(args) {
    return execFileSync(process.env.GH_BIN || "gh", args, { encoding: "utf8", maxBuffer: 256 * 1024 * 1024 });
}
const json = (gh, path) => JSON.parse(gh(["api", path]));

const versionOf = (tag) => TAG_RE.exec(tag ?? "")?.slice(1).map(Number);
const compareVersions = (a, b) => a[0] - b[0] || a[1] - b[1] || a[2] - b[2];

/** The newest published release below `tag`, or null. Drafts and prereleases are not releases here. */
export function previousTag(releases, tag) {
    const current = versionOf(tag);
    const older = releases
        .filter((r) => !r.draft && !r.prerelease && versionOf(r.tag_name))
        .filter((r) => compareVersions(versionOf(r.tag_name), current) < 0)
        .sort((a, b) => compareVersions(versionOf(b.tag_name), versionOf(a.tag_name)));
    return older[0]?.tag_name ?? null;
}

/**
 * Rust analyses of one ref, newest first, one page at a time. Only tags and main are ever read: a pull request's
 * upload is main's result again, or a scan of code that never shipped.
 */
function* rustAnalyses(gh, repo, ref) {
    for (let page = 1; page <= PAGES; page++) {
        const list = json(gh, `repos/${repo}/code-scanning/analyses?ref=${ref}&tool_name=CodeQL&per_page=100&page=${page}`);
        yield* list.filter((a) => a.category === CATEGORY);
        if (list.length < 100) return;
    }
}

/** The newest scan of exactly this commit, from the release's own upload under `tag` or from main. */
export function findScan(gh, repo, sha, tag) {
    for (const ref of [`refs/tags/${tag}`, "refs/heads/main"]) {
        for (const a of rustAnalyses(gh, repo, ref)) if (a.commit_sha === sha) return a;
    }
    return null;
}

/**
 * The scan to compare with: the last release commit's own, or, when that commit has none (a waiting scan of main is
 * replaced by a newer push), the newest clean scan of main at a commit before it. An older one only refuses more.
 */
export function baselineScan(gh, repo, sha, tag) {
    for (const a of rustAnalyses(gh, repo, `refs/tags/${tag}`)) if (a.commit_sha === sha && !a.error) return a;
    const older = [];
    for (const a of rustAnalyses(gh, repo, "refs/heads/main")) {
        if (a.error) continue;
        if (a.commit_sha === sha) return a;
        older.push(a);
    }
    for (const a of older.slice(0, 100)) {
        const { status } = json(gh, `repos/${repo}/compare/${sha}...${a.commit_sha}`);
        if (status === "behind" || status === "identical") return a;
    }
    return null;
}

/** The alert number of every result in one analysis; `unnumbered` counts results that carry none. */
export function alertNumbers(gh, repo, id) {
    const sarif = JSON.parse(gh(["api", "-H", "Accept: application/sarif+json", `repos/${repo}/code-scanning/analyses/${id}`]));
    if (!Array.isArray(sarif.runs) || sarif.runs.length === 0) throw new Error(`analysis ${id} has no runs`);
    const numbers = new Set();
    let unnumbered = 0;
    for (const result of sarif.runs.flatMap((run) => run.results ?? [])) {
        const n = result.properties?.["github/alertNumber"];
        if (Number.isInteger(n)) numbers.add(n);
        else unnumbered++;
    }
    return { numbers, unnumbered };
}

/** Why the release may not go out, as a list; empty when it may. */
export async function releaseReasons(gh, { repo, sha, tag, attempts = 6, wait = 30_000 }) {
    let head = findScan(gh, repo, sha, tag);
    // A scan that was just uploaded can take a moment to be listed.
    for (let i = 1; !head && i < attempts; i++) {
        await new Promise((resolve) => setTimeout(resolve, wait));
        head = findScan(gh, repo, sha, tag);
    }
    if (!head) return [`there is no Rust scan of ${sha}`];
    if (head.error) return [`the Rust scan of ${sha} failed (analysis ${head.id})`];

    const last = previousTag(json(gh, `repos/${repo}/releases?per_page=100`), tag);
    if (!last) return [`there is no release before ${tag} to compare the scan with`];
    const lastSha = json(gh, `repos/${repo}/commits/${last}`).sha;
    const base = baselineScan(gh, repo, lastSha, last);
    if (!base) return [`there is no Rust scan at or before the last release ${last} to compare with`];

    const now = alertNumbers(gh, repo, head.id);
    const before = alertNumbers(gh, repo, base.id);
    const reasons = [];
    if (now.unnumbered) reasons.push(`${now.unnumbered} finding(s) in the scan of ${sha} have no alert yet, so they can't be compared`);
    for (const n of [...now.numbers].filter((n) => !before.numbers.has(n)).sort((a, b) => a - b)) {
        const alert = json(gh, `repos/${repo}/code-scanning/alerts/${n}`);
        if (alert.state !== "dismissed") reasons.push(`a finding new since ${last}: ${alert.html_url}`);
    }
    if (!reasons.length) console.log(`release scan gate: the Rust scan of ${sha} has no finding new since ${last} (${base.commit_sha})`);
    return reasons;
}

/** Links to the open Rust findings on main. */
export function openOnMain(gh, repo) {
    const out = gh([
        "api",
        "--paginate",
        `repos/${repo}/code-scanning/alerts?ref=refs/heads/main&state=open&tool_name=CodeQL&per_page=100`,
        "--jq",
        '.[] | select(.rule.id | startswith("rust/")) | .html_url',
    ]);
    return out.split("\n").filter(Boolean);
}

function arg(argv, name) {
    const i = argv.indexOf(`--${name}`);
    return i >= 0 ? argv[i + 1] : undefined;
}

export async function main(argv, gh = ghCli, options = {}) {
    const [mode] = argv;
    const repo = arg(argv, "repo");
    const sha = arg(argv, "sha");
    const tag = arg(argv, "tag");
    if (!repo || !/^[\w.-]+\/[\w.-]+$/.test(repo) || !["release", "main"].includes(mode) || (mode === "release" && !(SHA_RE.test(sha ?? "") && TAG_RE.test(tag ?? "")))) {
        console.error("usage: release-scan-gate.mjs release --repo owner/name --sha <40 hex> --tag vX.Y.Z | main --repo owner/name");
        return 2;
    }
    let reasons;
    try {
        reasons =
            mode === "release"
                ? await releaseReasons(gh, { repo, sha, tag, ...options })
                : openOnMain(gh, repo).map((url) => `an open Rust finding on main: ${url}`);
    } catch (e) {
        reasons = [`code scanning could not be read: ${e.message.split("\n")[0]}`];
    }
    if (!reasons.length) return 0;
    for (const r of reasons) console.error(`::error::${mode === "release" ? "release scan gate" : "security scan"}: ${r}`);
    if (mode === "release") console.error(`::error::refusing to sign or publish ${tag} at ${sha}`);
    return 1;
}

if (import.meta.url === pathToFileURL(process.argv[1] ?? "").href) {
    process.exit(await main(process.argv.slice(2)));
}
