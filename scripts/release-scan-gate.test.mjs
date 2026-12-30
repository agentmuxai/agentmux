// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The Rust scan runs after the merge, so scripts/release-scan-gate.mjs is what stops a release over one that is
// missing, failed or has a finding new since the last release.
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { main } from "./release-scan-gate.mjs";

const REPO = "o/r";
const NEW = "a".repeat(40);
const LAST = "b".repeat(40);
const OLDER = "c".repeat(40);
const scan = (id, commit_sha, ref, more = {}) => ({ id, commit_sha, ref, category: "/language:rust", error: "", ...more });
const TAGGED = scan(2, NEW, "refs/tags/v1.0.1");
const BASE = scan(1, LAST, "refs/heads/main");

/** GitHub as the gate reads it: analyses by ref, the alert numbers of each, and each alert's state. */
function github({ scans = [TAGGED, BASE], findings = { 1: [7], 2: [7] }, states = {}, open = [] } = {}) {
    return (args) => {
        const path = args.find((a) => a.startsWith("repos/"));
        let m;
        if ((m = /code-scanning\/analyses\?ref=([^&]+)&/.exec(path))) return JSON.stringify(scans.filter((s) => s.ref === m[1]));
        if ((m = /code-scanning\/analyses\/(\d+)$/.exec(path))) {
            const results = findings[m[1]].map((n) => ({ properties: { "github/alertNumber": n ?? undefined } }));
            return JSON.stringify({ runs: [{ results }] });
        }
        if ((m = /code-scanning\/alerts\/(\d+)$/.exec(path))) {
            return JSON.stringify({ state: states[m[1]] ?? "open", html_url: `https://x/alerts/${m[1]}` });
        }
        if (/code-scanning\/alerts\?/.test(path)) return open.join("\n");
        if (/\/releases\?/.test(path)) return JSON.stringify([{ tag_name: "v1.0.1", draft: true }, { tag_name: "v0.9.0" }, { tag_name: "v1.0.0" }]);
        if (/\/commits\/v1\.0\.0$/.test(path)) return JSON.stringify({ sha: LAST });
        throw new Error(`unexpected request ${path}`);
    };
}

const release = (gh) => main(["release", "--repo", REPO, "--sha", NEW, "--tag", "v1.0.1"], gh, { attempts: 1 });

let errors;
beforeEach(() => {
    errors = [];
    vi.spyOn(console, "error").mockImplementation((line) => errors.push(line));
    vi.spyOn(console, "log").mockImplementation(() => {});
});
afterEach(() => vi.restoreAllMocks());

describe("the release scan gate", () => {
    it("passes a release whose scan has nothing the last release's did not", async () => {
        expect(await release(github())).toBe(0);
    });

    it("refuses a commit without a scan, even when the last release has one", async () => {
        expect(await release(github({ scans: [BASE] }))).toBe(1);
        expect(errors[0]).toContain("there is no Rust scan");
    });

    it("refuses a scan that failed", async () => {
        expect(await release(github({ scans: [{ ...TAGGED, error: "boom" }, BASE] }))).toBe(1);
        expect(errors[0]).toContain("failed");
    });

    it("refuses a finding new since the last release, and prints only its link", async () => {
        expect(await release(github({ findings: { 1: [7], 2: [7, 8] } }))).toBe(1);
        expect(errors[0]).toBe("::error::release scan gate: a finding new since v1.0.0: https://x/alerts/8");
    });

    it("lets a new finding through once it is dismissed", async () => {
        expect(await release(github({ findings: { 1: [7], 2: [7, 8] }, states: { 8: "dismissed" } }))).toBe(0);
    });

    it("refuses a result it cannot compare", async () => {
        expect(await release(github({ findings: { 1: [7], 2: [7, null] } }))).toBe(1);
    });

    it("compares only with the last release commit's own scan, not an older one", async () => {
        const older = scan(1, OLDER, "refs/heads/main");
        expect(await release(github({ scans: [TAGGED, older] }))).toBe(1);
        expect(errors[0]).toContain("there is no Rust scan of the last release v1.0.0");
        expect(await release(github({ scans: [TAGGED, older, scan(1, LAST, "refs/tags/v1.0.0")] }))).toBe(0);
    });

    it("refuses when there is nothing to compare with, or GitHub cannot be read", async () => {
        expect(await release(github({ scans: [TAGGED] }))).toBe(1);
        expect(
            await release(() => {
                throw new Error("HTTP 502");
            })
        ).toBe(1);
    });

    it("keeps main's scan red while a Rust finding is open", async () => {
        expect(await main(["main", "--repo", REPO], github())).toBe(0);
        expect(await main(["main", "--repo", REPO], github({ open: ["https://x/alerts/9"] }))).toBe(1);
        expect(errors[0]).toContain("https://x/alerts/9");
    });
});
