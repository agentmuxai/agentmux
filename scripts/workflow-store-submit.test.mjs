// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The Microsoft Store step of the release (release-core.yml, "Submit to the Microsoft Store") builds the extra
// arguments of `msstore publish` and splats them with `@extra`. v0.60.63's Store job failed because the array was
// built as `$extra = if ($commit) { @() } else { @('--noCommit') }`: an `if` used as a value hands out its output,
// PowerShell unrolls a one-element array into the bare string, and `@extra` then splatted it one character at a time
// ("Unrecognized command or argument '-'", '-', 'n', 'o', ...). Nothing before a release ran that step, so it was
// found by a release. This test does two things:
//   1. a lint over every workflow: a variable assigned from an `if` used as a value must not be splatted later;
//   2. where PowerShell 7 (`pwsh`) is installed (every CI runner has it), it runs the step's real script with a stand-in
//      `msstore` that records its arguments, and checks the arguments for a draft submission and for a committed one.

import { spawnSync } from "node:child_process";
import { mkdirSync, mkdtempSync, readdirSync, readFileSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";

const WORKFLOWS = join(dirname(fileURLToPath(import.meta.url)), "..", ".github/workflows");
const STEP_NAME = "Submit to the Microsoft Store";

const read = (file) => readFileSync(join(WORKFLOWS, file), "utf8").replace(/\r\n/g, "\n");

/** The `run: |` script of the step named `name` in `text`, un-indented, or null. */
function stepScript(text, name) {
    const lines = text.split("\n");
    const at = lines.findIndex((l) => l.trim() === `- name: ${name}`);
    if (at < 0) return null;
    const stepIndent = lines[at].search(/\S/);
    for (let i = at + 1; i < lines.length; i++) {
        const indent = lines[i].search(/\S/);
        if (lines[i].trim() && indent <= stepIndent) return null; // the next step began first
        if (lines[i].trim() === "run: |") {
            const bodyIndent = lines[i + 1].search(/\S/);
            const body = [];
            for (let j = i + 1; j < lines.length; j++) {
                if (lines[j].trim() && lines[j].search(/\S/) < bodyIndent) break;
                body.push(lines[j].slice(bodyIndent));
            }
            return body.join("\n");
        }
    }
    return null;
}

/** The scripts of every `run:` block in `text`, as [first line number, script]. */
function runBlocks(text) {
    const lines = text.split("\n");
    const out = [];
    for (let i = 0; i < lines.length; i++) {
        if (!/^\s*run:\s*[|>][-+]?\s*$/.test(lines[i])) continue;
        const indent = lines[i].search(/\S/);
        const body = [];
        let j = i + 1;
        for (; j < lines.length; j++) {
            if (lines[j].trim() && lines[j].search(/\S/) <= indent) break;
            body.push(lines[j]);
        }
        out.push([i + 2, body.join("\n")]);
        i = j - 1;
    }
    return out;
}

describe("PowerShell argument arrays in the workflows", () => {
    it("never splat a variable that was assigned from an if used as a value", () => {
        const found = [];
        for (const file of readdirSync(WORKFLOWS).filter((f) => /\.ya?ml$/.test(f))) {
            for (const [line, script] of runBlocks(read(file))) {
                for (const m of script.matchAll(/^\s*\$(\w+)\s*=\s*if\s*\(/gm)) {
                    const splatted = new RegExp(`(^|\\s)@${m[1]}(\\s|$)`, "m").test(script);
                    if (splatted) found.push(`${file}:${line}: $${m[1]} is assigned from an if and splatted as @${m[1]}`);
                }
            }
        }
        expect(found, "build the array with statements and a [string[]] type; see the comment in release-core.yml").toEqual([]);
    });

    it("finds the Store step in release-core.yml (so the checks below mean something)", () => {
        const script = stepScript(read("release-core.yml"), STEP_NAME);
        expect(script).toContain("msstore publish");
        expect(script).toContain("@extra");
    });
});

const pwsh = spawnSync("pwsh", ["-NoProfile", "-Command", "$PSVersionTable.PSVersion.Major"], { encoding: "utf8" });
const HAS_PWSH = pwsh.status === 0 && Number(pwsh.stdout.trim()) >= 7;

// Each test below starts a PowerShell process. A cold `pwsh` on a busy CI runner (the merge queue runs the whole suite in
// parallel) can take longer than vitest's 5 s default, which failed the first of them now and then and passed on a re-run.
const PWSH_TEST_TIMEOUT = 60_000;
const PWSH_RUN_TIMEOUT = 50_000;

describe.skipIf(!HAS_PWSH)("the Microsoft Store step's arguments, run in PowerShell", () => {
    const script = stepScript(read("release-core.yml"), STEP_NAME);

    /** Runs the step's script with a stand-in `msstore`; returns the arguments `msstore publish` received. */
    function run(commit) {
        const dir = mkdtempSync(join(tmpdir(), "store-step-"));
        mkdirSync(join(dir, "msix-download"));
        writeFileSync(join(dir, "msix-download", "AgentMux_9.9.9_x64.msix"), "");
        const summary = join(dir, "summary.md");
        const output = join(dir, "output.txt");
        const recorded = join(dir, "args.json");
        // `msstore` as a function of the same name the script calls; it writes each argument it gets, one array.
        const wrapper = [
            "function msstore { $args | ConvertTo-Json -AsArray | Set-Content -Encoding utf8 $env:RECORDED_ARGS; $global:LASTEXITCODE = 0 }",
            "$global:LASTEXITCODE = 0",
            script,
        ].join("\n");
        writeFileSync(join(dir, "step.ps1"), wrapper);
        const env = { ...process.env, STORE_PRODUCT_ID: "PRODUCT", GITHUB_STEP_SUMMARY: summary, GITHUB_OUTPUT: output, RECORDED_ARGS: recorded };
        if (commit === undefined) delete env.MSSTORE_COMMIT;
        else env.MSSTORE_COMMIT = commit;
        const r = spawnSync("pwsh", ["-NoProfile", "-NonInteractive", "-File", join(dir, "step.ps1")], { cwd: dir, env, encoding: "utf8", timeout: PWSH_RUN_TIMEOUT });
        expect(r.status, `${r.stdout}\n${r.stderr}`).toBe(0);
        return JSON.parse(readFileSync(recorded, "utf8"));
    }

    it("leaves a draft with --noCommit as one whole argument when MSSTORE_COMMIT is unset", { timeout: PWSH_TEST_TIMEOUT }, () => {
        const args = run(undefined);
        expect(args.slice(0, 1)).toEqual(["publish"]);
        expect(args.at(-1)).toBe("--noCommit");
        expect(args.filter((a) => a.length === 1)).toEqual([]); // no argument was split into letters
    });

    it("leaves a draft when MSSTORE_COMMIT is anything but true", { timeout: PWSH_TEST_TIMEOUT }, () => {
        expect(run("false").at(-1)).toBe("--noCommit");
    });

    it("sends no extra argument when MSSTORE_COMMIT is true", { timeout: PWSH_TEST_TIMEOUT }, () => {
        const args = run("true");
        expect(args).not.toContain("--noCommit");
        expect(args.at(-1)).toBe("PRODUCT");
    });
});

/** The text of one job of release-core.yml, from its `  name:` line to the next job. */
function jobText(text, name) {
    const at = text.search(new RegExp(`^  ${name}:\\s*$`, "m"));
    if (at < 0) return "";
    const rest = text.slice(at + 1);
    const next = rest.search(/^ {2}[a-z0-9-]+:\s*$/m);
    return next < 0 ? rest : rest.slice(0, next);
}

describe("a Store-listing-only run (MSSTORE_LISTING_ONLY names the run's own tag)", () => {
    const core = read("release-core.yml");

    it("skips the gate, and with it everything that builds, signs or publishes", () => {
        expect(jobText(core, "gate")).toMatch(/^ {4}if: \$\{\{ vars\.MSSTORE_LISTING_ONLY != github\.ref_name \}\}/m);
        // `suite` needs the gate, and `sign-release` and `publish` need `suite` to have succeeded: a skipped gate publishes nothing.
        expect(jobText(core, "suite")).toMatch(/^ {4}needs: gate\s*$/m);
        for (const job of ["sign-release", "publish"]) {
            expect(jobText(core, job), job).toContain("needs.suite.result == 'success'");
        }
    });

    it("lets the Store job run alone only for a tag the variable names, and still only when the Store switch is on", () => {
        const store = jobText(core, "ms-store");
        expect(store).toContain("vars.MSSTORE_SUBMIT_ENABLED == 'true'");
        expect(store).toContain("vars.MSSTORE_LISTING_ONLY == github.ref_name && github.ref_type == 'tag'");
        expect(store).toContain("environment: release-store");
    });

    it("takes the images from main and the package from the tag's release", () => {
        const store = jobText(core, "ms-store");
        expect(store).toContain("ref: ${{ vars.MSSTORE_LISTING_ONLY == github.ref_name && 'main' || github.sha }}");
        expect(store).toContain("TAG: ${{ needs.gate.outputs.version && format('v{0}', needs.gate.outputs.version) || github.ref_name }}");
        expect(store).toContain('gh release download "$TAG"');
    });
});
