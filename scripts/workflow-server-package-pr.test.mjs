// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The macOS runners are few, and a pull request's run of build-server-package must not hold them against a release: a push
// replaces the run of the old head, and a pull request builds the four legs a release builds, not the scarce Intel one.
// This reads the workflow's concurrency block and runs the plan step's script for each kind of event.
import { spawnSync } from "node:child_process";
import { mkdtempSync, readFileSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";

const ROOT = join(dirname(fileURLToPath(import.meta.url)), "..");
const source = readFileSync(join(ROOT, ".github/workflows/build-server-package.yml"), "utf8").replace(/\r\n/g, "\n");

/** The `run: |` script of the plan job's step with the given id. */
function stepScript(id) {
    const start = source.indexOf(`      - id: ${id}\n`);
    expect(start, `step ${id}`).toBeGreaterThan(-1);
    const run = source.indexOf("        run: |\n", start);
    const lines = [];
    for (const line of source.slice(run + "        run: |\n".length).split("\n")) {
        if (line !== "" && !line.startsWith("          ")) break;
        lines.push(line.slice(10));
    }
    return lines.join("\n");
}

function legsFor(event, legs = "") {
    const dir = mkdtempSync(join(tmpdir(), "plan-"));
    const out = join(dir, "out");
    writeFileSync(out, "");
    const run = spawnSync("bash", ["-c", stepScript("legs")], {
        env: { PATH: process.env.PATH, LEGS: legs, EVENT: event, GITHUB_OUTPUT: out },
        encoding: "utf8",
    });
    expect(run.status, run.stderr).toBe(0);
    const line = readFileSync(out, "utf8").split("\n").find((l) => l.startsWith("legs="));
    return JSON.parse(line.slice("legs=".length)).map((l) => `${l.os}-${l.arch}`);
}

describe("build-server-package.yml", () => {
    it("cancels the old head's run of a pull request, and no other run", () => {
        expect(source).toMatch(
            /\nconcurrency:\n {2}group: server-package-\$\{\{ github\.event\.pull_request\.number \|\| github\.run_id \}\}\n {2}cancel-in-progress: \$\{\{ github\.event_name == 'pull_request' \}\}\n/,
        );
    });

    it("builds the four release legs for a pull request: one macOS runner, not the scarce Intel one", () => {
        const legs = legsFor("pull_request");
        expect(legs).toEqual(["linux-x64", "linux-arm64", "macos-arm64", "windows-x64"]);
    });

    it("still builds the Intel macOS leg for a dispatch, and the release legs for a release", () => {
        expect(legsFor("workflow_dispatch")).toContain("macos-x64");
        expect(legsFor("workflow_dispatch", "release")).not.toContain("macos-x64");
        expect(legsFor("push", "release")).toHaveLength(4);
    });
});
