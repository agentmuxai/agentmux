// Copyright 2026, AgentMux Corp
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";
import { failingChecks, render } from "./dependabot-watch.mjs";

const NOW = Date.parse("2026-12-04T12:00:00Z");
const pr = (n, createdAt, extra = {}) => ({ number: n, title: `Bump x${n}`, url: `https://example/pr/${n}`, createdAt, reviewDecision: "REVIEW_REQUIRED", statusCheckRollup: [], ...extra });
const run = (created_at, conclusion, extra = {}) => ({ id: 1, created_at, conclusion, display_title: "cargo in /x for pkg - Update #1", html_url: "https://example/run/1", ...extra });

describe("dependabot-watch render", () => {
    it("says nothing when nothing waits and nothing failed", () => {
        expect(render({ prs: [pr(1, "2026-12-04T00:00:00Z")], runs: [run("2026-12-01T00:00:00Z", "success")], now: NOW })).toBe("");
        expect(render({ prs: [], runs: [], now: NOW })).toBe("");
    });

    it("lists a pull request open three days or more, with its review state and failing checks", () => {
        const body = render({
            prs: [
                pr(101, "2026-12-01T08:00:00Z", {
                    statusCheckRollup: [
                        { name: "known-vulnerability check", conclusion: "FAILURE" },
                        { name: "CI required", conclusion: "FAILURE" },
                        { name: "changeset", conclusion: "SUCCESS" },
                    ],
                }),
                pr(9000, "2026-12-04T08:00:00Z"),
            ],
            runs: [],
            now: NOW,
        });
        expect(body).toContain("#101");
        expect(body).toContain("known-vulnerability check, CI required");
        expect(body).toContain("REVIEW_REQUIRED");
        expect(body).not.toContain("#9000");
        expect(body).not.toContain("Dependabot runs that failed");
    });

    it("lists a failed run of the last seven days and not an older one or a green one", () => {
        const body = render({
            prs: [],
            runs: [run("2026-12-02T06:00:00Z", "failure"), run("2026-11-20T06:00:00Z", "failure", { display_title: "old" }), run("2026-12-03T06:00:00Z", "success", { display_title: "green" })],
            now: NOW,
            runsUrl: "https://example/runs",
        });
        // Counts and a link; what a run was about stays in the run.
        expect(body).toContain("1 failed, the newest at 2026-12-02 06:00Z");
        expect(body).toContain("[the Dependabot runs](https://example/runs)");
        expect(body).not.toContain("cargo in");
        expect(body).not.toContain("old");
        expect(body).not.toContain("green");
    });

    it("keeps a title with a pipe from breaking the table", () => {
        const body = render({ prs: [pr(1, "2026-11-01T00:00:00Z", { title: "Bump a | b" })], runs: [], now: NOW });
        expect(body).toContain("Bump a / b");
    });

    it("counts a check once however often it appears", () => {
        expect(failingChecks({ statusCheckRollup: [{ name: "a", conclusion: "FAILURE" }, { name: "a", conclusion: "FAILURE" }, { context: "b", state: "ERROR" }, { name: "c", conclusion: "SKIPPED" }] })).toEqual(["a", "b"]);
    });
});
