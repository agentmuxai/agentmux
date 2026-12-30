// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// A merged or closed pull request's CI run used to run to the end, holding macOS runners that a release was waiting for.
// ci-pr-closed.yml cancels it by joining the same concurrency group, so the two group names must stay the same.
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";

const ROOT = join(dirname(fileURLToPath(import.meta.url)), "..");
const read = (name) => readFileSync(join(ROOT, ".github/workflows", name), "utf8").replace(/\r\n/g, "\n");
const groupOf = (source) => /^ {2}group: (.+)$/m.exec(source.slice(source.indexOf("\nconcurrency:")))?.[1] ?? "";

const ci = read("ci-pr.yml");
const closer = read("ci-pr-closed.yml");
const ciName = /^name: (.+)$/m.exec(ci)?.[1] ?? "";

describe("the CI run of a closed pull request", () => {
    it("is cancelled: the closing run joins the group of that pull request's CI run", () => {
        // The part of ci-pr.yml's group that a pull request takes.
        expect(groupOf(ci)).toContain("format('ci-pr-{0}-{1}', github.workflow, github.event.pull_request.number || github.sha)");
        const ciGroup = `ci-pr-${ciName}-7`;
        const closing = groupOf(closer).replace("${{ github.event.pull_request.number }}", "7");
        expect(closing).toBe(ciGroup);
        expect(closer).toMatch(/\n {2}cancel-in-progress: true\n/);
    });

    it("runs only when a pull request closes, merged or not", () => {
        expect(closer).toMatch(/\non:\n {2}pull_request:\n {4}types: \[closed\]\n/);
    });
});
