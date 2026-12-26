// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// check-closed-docs-folders.mjs against a made-up git repo: a tracked file in a closed docs/ folder fails.

import { afterEach, describe, expect, it } from "vitest";
import { makeFixture } from "./lib/check-fixture.mjs";

let fx;
afterEach(() => fx?.remove());

function run(files) {
    fx = makeFixture(["check-closed-docs-folders.mjs"], files).git();
    return fx.run("check-closed-docs-folders.mjs");
}

describe("check-closed-docs-folders", () => {
    it("passes when the closed folders are empty", () => {
        const r = run({ "docs/specs/a.md": "", "docs/debug/RUNBOOK_A.md": "", "docs/README.md": "" });
        expect(r.status).toBe(0);
        expect(r.out).toContain("all empty");
    });

    it("fails on a file in a closed folder, at any depth, and names it", () => {
        const r = run({ "docs/investigations/a.md": "", "docs/research/2026/b.md": "", "docs/specs/c.md": "" });
        expect(r.status).toBe(1);
        expect(r.out).toContain("docs/investigations/a.md");
        expect(r.out).toContain("docs/research/2026/b.md");
        expect(r.out).not.toContain("docs/specs/c.md");
    });

    it("fails whatever the folder name's letter case", () => {
        const r = run({ "docs/Investigations/a.md": "" });
        expect(r.status).toBe(1);
        expect(r.out).toContain("docs/Investigations/a.md");
    });

    it("leaves a folder of the same name elsewhere alone", () => {
        const r = run({ "docs/specs/archive/old.md": "", "tools/reports/r.md": "" });
        expect(r.status).toBe(0);
    });
});
