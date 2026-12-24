// @vitest-environment node
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// run-in-ci.sh: which release the rehearsal upgrades from, and that nothing but "no previous release" or the switch skips it.
import { spawnSync } from "node:child_process";
import { chmodSync, copyFileSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { afterEach, describe, expect, it } from "vitest";

const HERE = dirname(fileURLToPath(import.meta.url));
const dirs = [];
afterEach(() => {
    for (const d of dirs.splice(0)) rmSync(d, { recursive: true, force: true });
});

/**
 * Runs a copy of run-in-ci.sh with a `gh` that lists `published` (or fails) and a rehearse.sh that records its arguments and ends with
 * `rehearseStatus`.
 */
function run({ tag = "v0.60.90", published = [], ghFails = false, rehearseStatus = 0, env = {} }) {
    const root = mkdtempSync(join(tmpdir(), "run-in-ci-"));
    dirs.push(root);
    const scripts = join(root, "scripts", "upgrade-rehearsal");
    mkdirSync(scripts, { recursive: true });
    copyFileSync(join(HERE, "run-in-ci.sh"), join(scripts, "run-in-ci.sh"));
    writeFileSync(join(scripts, "rehearse.sh"), `#!/usr/bin/env bash\necho "rehearse $*" > "${root}/rehearse.args"\necho "== rehearsal: stub"\necho "  PASS a case"\nexit ${rehearseStatus}\n`);
    chmodSync(join(scripts, "rehearse.sh"), 0o755);
    writeFileSync(join(root, "UPGRADE_FLOOR"), "0.55.0\n");
    mkdirSync(join(root, "bin"));
    writeFileSync(join(root, "bin", "gh"), ghFails ? "#!/bin/sh\nexit 1\n" : `#!/bin/sh\nprintf '%s\\n' ${published.map((v) => `'${v}'`).join(" ")}\n`);
    chmodSync(join(root, "bin", "gh"), 0o755);
    mkdirSync(join(root, "dist-flat"));
    const summary = join(root, "summary.md");
    const r = spawnSync("bash", [join(scripts, "run-in-ci.sh"), tag, join(root, "dist-flat")], {
        encoding: "utf8",
        env: { PATH: `${join(root, "bin")}:${process.env.PATH}`, GITHUB_REPOSITORY: "agentmuxai/agentmux", GITHUB_STEP_SUMMARY: summary, RUNNER_TEMP: root, ...env },
    });
    const read = (f) => {
        try {
            return readFileSync(join(root, f), "utf8");
        } catch {
            return "";
        }
    };
    return { status: r.status, out: `${r.stdout}${r.stderr}`, summary: read("summary.md"), args: read("rehearse.args").trim() };
}

describe("run-in-ci.sh picks the release to upgrade from", () => {
    it("takes the newest published release below the candidate, whatever else is published", () => {
        const r = run({ tag: "v0.60.85", published: ["0.60.90", "0.60.80", "v0.60.7", "0.60.84", "0.61.0"] });
        expect(r.status).toBe(0);
        expect(r.args).toContain("rehearse 0.60.84 v0.60.85 ");
    });

    it("does not take the candidate itself when it is already published, nor a release above it", () => {
        const r = run({ tag: "v0.60.90", published: ["0.60.89", "0.60.90", "0.60.91"] });
        expect(r.args).toContain("rehearse 0.60.89 v0.60.90 ");
    });

    it("compares versions as numbers, not as text", () => {
        const r = run({ tag: "v0.60.100", published: ["0.60.9", "0.60.99", "0.60.100"] });
        expect(r.args).toContain("rehearse 0.60.99 v0.60.100 ");
    });

    it("rehearses against the repository's own UPGRADE_FLOOR", () => {
        expect(run({ published: ["0.60.89"] }).args).toMatch(/UPGRADE_FLOOR$/);
    });
});

describe("run-in-ci.sh skips only for a reason it says", () => {
    it("says so and ends green when there is no previous release, or only one before 0.60.58", () => {
        for (const published of [[], ["0.60.57"], ["0.60.91"]]) {
            const r = run({ published });
            expect([r.status, r.args]).toEqual([0, ""]);
            expect(r.summary).toContain("Nothing to rehearse");
        }
    });

    it("rehearses from 0.60.58 itself", () => {
        expect(run({ published: ["0.60.58"] }).args).toContain("rehearse 0.60.58 ");
    });

    it("never takes a failed request for 'no previous release': the job fails", () => {
        const r = run({ ghFails: true });
        expect(r.status).toBe(1);
        expect(r.out).toContain("could not read the list of published releases");
        expect(r.args).toBe("");
    });

    it("skips when the repository variable says 'true', records its value, and asks GitHub nothing", () => {
        const r = run({ ghFails: true, env: { UPGRADE_REHEARSAL_SKIP: "true" } });
        expect([r.status, r.args]).toEqual([0, ""]);
        expect(r.summary).toContain("UPGRADE_REHEARSAL_SKIP is set to 'true'");
        expect(r.summary).toContain("did not run");
        expect(r.out).toContain("::warning::");
    });

    it("does not skip for any other value of the variable, and still records it", () => {
        const r = run({ published: ["0.60.89"], env: { UPGRADE_REHEARSAL_SKIP: "yes" } });
        expect(r.args).toContain("rehearse 0.60.89 ");
        expect(r.summary).toContain("UPGRADE_REHEARSAL_SKIP is set to 'yes'");
    });
});

describe("run-in-ci.sh reports the rehearsal", () => {
    it("ends with the rehearsal's own failure and a case table in the summary", () => {
        const r = run({ published: ["0.60.89"], rehearseStatus: 1 });
        expect(r.status).toBe(1);
        expect(r.out).toContain("::error::the upgrade rehearsal from v0.60.89 to v0.60.90 failed");
        expect(r.summary).toContain("| a case | pass |");
    });

    it("ends 0 when the rehearsal passes", () => {
        expect(run({ published: ["0.60.89"] }).status).toBe(0);
    });

    it("refuses a tag that is not a version", () => {
        expect(run({ tag: "main" }).status).toBe(2);
    });
});
