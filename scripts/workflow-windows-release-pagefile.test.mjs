// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The Windows build of a release links the server with full LTO on a 16 GB runner, and ran out of memory there
// (`rustc-LLVM ERROR: out of memory`). The job enlarges the page file before it builds and prints the peak after;
// this keeps both from being dropped or moved, and keeps the step from failing a release for any reason but a runner
// with no room for the page file.
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";

const ROOT = join(dirname(fileURLToPath(import.meta.url)), "..");
const read = (file) => readFileSync(join(ROOT, file), "utf8").replace(/\r\n/g, "\n");
const workflow = read(".github/workflows/build-windows.yml");
const action = read(".github/actions/windows-pagefile/action.yml");
const script = read(".github/actions/windows-pagefile/pagefile.ps1");
const USES = /uses: agentmuxai\/agentmux\/\.github\/actions\/windows-pagefile@main\n/;

const step = (name) => {
    const start = workflow.indexOf(`\n      - name: ${name}\n`);
    const end = workflow.indexOf("\n      - name: ", start + 1);
    return { start, text: workflow.slice(start, end) };
};

describe("the Windows release build's page file", () => {
    const enlarge = step("Enlarge the page file");
    const build = step("Build portable (RELEASE_CHANNEL=stable, STRIP_MAPS=1)");
    const report = step("Report the build's peak memory");

    it("is enlarged before the build and reported after it, in the job that builds", () => {
        expect(enlarge.start).toBeGreaterThan(0);
        expect(build.start).toBeGreaterThan(enlarge.start);
        expect(report.start).toBeGreaterThan(build.start);
        expect(report.start).toBeLessThan(workflow.indexOf("\n  sign:\n"));
        expect(enlarge.text).toMatch(USES);
        expect(enlarge.text).not.toMatch(/mode: report/);
        expect(report.text).toMatch(USES);
        expect(report.text).toMatch(/mode: report\n/);
    });

    // A release run builds the tag's source, but reads this workflow (on a re-run of all jobs) and the actions it
    // names from main. A script taken from the checkout, or from `github.workflow_sha` (the tag's commit in a release
    // run), would be missing from a tag made before it.
    it("comes from main with the action, not from the source being built", () => {
        expect(enlarge.text).not.toMatch(/run:/);
        expect(report.text).not.toMatch(/run:/);
        expect(action).toContain('& "$env:GITHUB_ACTION_PATH/pagefile.ps1"');
    });

    it("is reported when the build failed too", () => {
        expect(report.text).toMatch(/if: \$\{\{ !cancelled\(\) \}\}\n/);
    });

    it("fails the job before the build when no drive has the room, and for nothing else", () => {
        expect(enlarge.text).not.toMatch(/continue-on-error/);
        expect(report.text).toMatch(/continue-on-error: true\n/);
        expect(script.match(/exit [1-9]/g)).toEqual(["exit 1"]);
        expect(script).toMatch(/if \(\$add -lt \$MinimumGB\) \{\n\s+Write-Host \("::error::page file: /);
        expect(script.trimEnd().endsWith("exit 0")).toBe(true);
    });

    it("asks for 32 GB and takes no less than 16", () => {
        expect(script).toMatch(/\[int\]\$AddGB = 32,/);
        expect(script).toMatch(/\[int\]\$MinimumGB = 16,/);
    });

    it("leaves the build disk room and skips a subst drive", () => {
        expect(script).toMatch(/\[int\]\$KeepFreeGB = 20,/);
        expect(script).toContain("-like '\\Device\\*'");
    });
});
