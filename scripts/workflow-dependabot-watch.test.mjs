// Copyright 2026, AgentMux Corp
// SPDX-License-Identifier: Apache-2.0

// The Dependabot watch reads every run of its seven-day window. Reading only the newest page would let a failure on a later page go
// unseen, and the workflow would close its standing issue while that failure stays inside the window.
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";

const ROOT = join(dirname(fileURLToPath(import.meta.url)), "..");
const source = readFileSync(join(ROOT, ".github/workflows/dependabot-watch.yml"), "utf8").replace(/\r\n/g, "\n");

describe("dependabot-watch.yml: the runs request covers the whole window", () => {
    const line = source.split("\n").find((l) => l.includes("/runs") && l.includes("gh api"));

    it("pages through every result and joins the pages into one array", () => {
        expect(line).toBeDefined();
        expect(line).toContain("--paginate");
        expect(line).toContain(".workflow_runs[]");
        expect(line).toMatch(/\|\s*jq -s '\.'\s*> runs\.json/);
    });

    it("asks only for runs created inside the seven days", () => {
        expect(line).toContain('created=>=$since');
        expect(source).toMatch(/since="\$\(date -u -d '7 days ago'/);
    });

    it("does not stop at the newest page", () => {
        expect(source).not.toMatch(/runs\?per_page=\d+/);
    });
});
