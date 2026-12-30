// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// scripts/release.sh stops before it changes anything when the nightly package build of main is not green
// (scripts/release-nightly-check.sh). The real scripts run here against a stand-in for `gh-agent` that answers with the
// rows of one case; `bump-wrapper.sh` is a stand-in too, which leaves a mark when the release got that far.
import { spawnSync } from "node:child_process";
import { chmodSync, copyFileSync, existsSync, mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { delimiter, dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { afterAll, describe, expect, it } from "vitest";

const here = dirname(fileURLToPath(import.meta.url));
const dirs = [];
afterAll(() => dirs.forEach((d) => rmSync(d, { recursive: true, force: true })));

const run = (id, conclusion) => [id, conclusion, `sha${id}`, `2026-01-0${id}T06:00:00Z`, `https://example.invalid/runs/${id}`].join("\t");

/** Runs release.sh in a small repository. `rows`: the finished nightly runs, newest first; null: GitHub can't be read. */
function release(rows, args = []) {
    const dir = mkdtempSync(join(tmpdir(), "release-nightly-"));
    dirs.push(dir);
    const program = (path, body) => {
        writeFileSync(path, `#!/usr/bin/env bash\n${body}\n`);
        chmodSync(path, 0o755);
    };
    for (const d of ["bin", "scripts", ".changesets"]) mkdirSync(join(dir, d));
    for (const f of ["release.sh", "release-nightly-check.sh"]) copyFileSync(join(here, f), join(dir, "scripts", f));
    writeFileSync(join(dir, ".changesets", "1000-a.md"), "---\ntype: patch\n---\nA change\n");
    writeFileSync(join(dir, "package.json"), '{ "version": "1.0.0" }\n');
    writeFileSync(join(dir, "rows"), (rows ?? []).map((r) => `${r}\n`).join(""));
    program(join(dir, "scripts", "bump-wrapper.sh"), "touch bumped; exit 7");
    program(join(dir, "bin", "gh-agent"), rows === null ? "echo 'not signed in' >&2; exit 1" : `case "$2" in *"/jobs?"*) echo "Windows portable; macOS app" ;; *) cat '${join(dir, "rows").replaceAll("\\", "/")}' ;; esac`);
    spawnSync("git", ["init", "-q"], { cwd: dir });
    const r = spawnSync("bash", ["scripts/release.sh", ...args], {
        cwd: dir,
        env: { ...process.env, PATH: join(dir, "bin") + delimiter + process.env.PATH },
        encoding: "utf8",
    });
    return { status: r.status, err: r.stderr, wentOn: existsSync(join(dir, "bumped")) };
}

// Bash on Windows would need the stand-in's folder as a POSIX path in PATH; releases are cut with the same script there.
describe.skipIf(process.platform === "win32")("a release and the nightly package build of main", { timeout: 30_000 }, () => {
    it("goes on when the newest finished run is green, whatever came before it", () => {
        const r = release([run(3, "success"), run(2, "failure")]);
        expect(r.wentOn).toBe(true);
        expect(r.err).toContain("Nightly package build: green (2026-01-03T06:00:00Z on sha3)");
    });

    it("stops with nothing changed when it is red, and names each run since the last green one with its failed jobs", () => {
        const r = release([run(4, "failure"), run(3, "failure"), run(2, "success"), run(1, "failure")]);
        expect(r.status).toBe(1);
        expect(r.wentOn).toBe(false);
        expect(r.err).toContain("2 run(s) since the last green one (2026-01-02T06:00:00Z on sha2)");
        expect(r.err).toContain("failure, 2026-01-04T06:00:00Z, commit sha4: Windows portable; macOS app\n    https://example.invalid/runs/4");
        expect(r.err).toContain("https://example.invalid/runs/3");
        expect(r.err).not.toContain("https://example.invalid/runs/1");
        expect(r.err).toContain("--nightly-red-reason");
    });

    it("takes a cancelled run as not green: a run ended by its time limit is reported that way", () => {
        expect(release([run(2, "cancelled"), run(1, "success")]).wentOn).toBe(false);
    });

    it.each([["two words", ["--nightly-red-reason", "fixed by #12"]], ["with =", ["--nightly-red-reason=fixed by #12"]]])("goes on with a stated reason and prints it for the pull request (%s)", (_, args) => {
        const r = release([run(2, "failure"), run(1, "success")], ["--as", "patch", ...args]);
        expect(r.wentOn).toBe(true);
        expect(r.err).toContain("Released although: fixed by #12");
        expect(r.err).toContain("https://example.invalid/runs/2");
    });

    it.each([[["--nightly-red-reason", "  "]], [["--nightly-red-reason="]], [["--nightly-red-reason"]]])("an empty reason is none: %j", (args) => {
        const r = release([run(2, "failure")], args);
        expect(r.status).toBe(1);
        expect(r.wentOn).toBe(false);
    });

    // Read as the reason, `--dry-run` would be lost and the release would do the real bump.
    it.each([[["--nightly-red-reason", "--dry-run"]], [["--nightly-red-reason", "--as", "patch"]], [["--dry-run", "--nightly-red-reason"]]])("refuses the option without its reason, before anything else: %j", (args) => {
        const r = release([run(2, "failure"), run(1, "success")], args);
        expect(r.status).toBe(1);
        expect(r.wentOn).toBe(false);
        expect(r.err).toContain("--nightly-red-reason needs the reason after it");
        expect(r.err).not.toContain("pending changeset");
    });

    it("takes a reason that starts with a dash with =", () => {
        const r = release([run(2, "failure")], ["--nightly-red-reason=-- see #12"]);
        expect(r.wentOn).toBe(true);
        expect(r.err).toContain("Released although: -- see #12");
    });

    it("stops when GitHub can't be read or has no finished run, and goes on with a reason", () => {
        expect(release(null).err).toContain("could not be read from GitHub");
        expect(release(null).wentOn).toBe(false);
        expect(release([]).err).toContain("has no finished run on main");
        expect(release([]).wentOn).toBe(false);
        expect(release(null, ["--nightly-red-reason", "GitHub is down"]).wentOn).toBe(true);
    });

    it("a dry run does not ask", () => {
        const r = release(null, ["--dry-run"]);
        expect(r.status).toBe(0);
        expect(r.err).not.toContain("ightly");
    });
});
