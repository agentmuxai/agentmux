// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Runners a pull request does not need: the review log guard asks for none after a review run that was skipped, and the
// Rust analysis of CodeQL is not run on a pull request that changes no Rust. Both must err towards running.
import { execFileSync, spawnSync } from "node:child_process";
import { mkdirSync, mkdtempSync, readFileSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";

const ROOT = join(dirname(fileURLToPath(import.meta.url)), "..");
const read = (name) => readFileSync(join(ROOT, ".github/workflows", name), "utf8").replace(/\r\n/g, "\n");
const codeql = read("codeql.yml");

describe("reagent-review-log-guard.yml", () => {
    it("starts no job only after a skipped run: a cancelled or failed one may have printed something", () => {
        expect(read("reagent-review-log-guard.yml")).toMatch(/\n  guard:\n(?: {4}#.*\n)* {4}if: github\.event\.workflow_run\.conclusion != 'skipped'\n/);
    });
});

/** The script of the step that decides whether the pull request changes Rust. */
function detectScript() {
    const step = codeql.slice(codeql.indexOf("      - name: Does the pull request change Rust?"));
    const body = step.slice(step.indexOf("        run: |\n") + "        run: |\n".length, step.indexOf("\n\n      - name: Initialize CodeQL"));
    return body.replace(/^ {10}/gm, "");
}

/** `changed=` as the step writes it for a pull request (the merge commit of a branch) that changes `files`. */
function answerFor(files, { shallowWithoutBase = false } = {}) {
    const dir = mkdtempSync(join(tmpdir(), "codeql-rust-"));
    const git = (...args) => execFileSync("git", ["-C", dir, "-c", "user.name=t", "-c", "user.email=t@example.invalid", ...args], { stdio: "pipe" });
    git("init", "-q", "-b", "main");
    writeFileSync(join(dir, "README.md"), "x\n");
    git("add", "README.md");
    git("commit", "-q", "-m", "base");
    if (!shallowWithoutBase) {
        for (const file of files) {
            mkdirSync(dirname(join(dir, file)), { recursive: true });
            writeFileSync(join(dir, file), "y\n");
            git("add", file);
        }
        git("commit", "-q", "-m", "change");
    }
    const output = join(dir, "output");
    const r = spawnSync("bash", ["-c", detectScript()], { cwd: dir, env: { ...process.env, GITHUB_OUTPUT: output }, encoding: "utf8" });
    expect(r.status, r.stderr).toBe(0);
    return readFileSync(output, "utf8").trim();
}

describe("codeql.yml: Rust on a pull request", () => {
    it("is analysed or skipped by the same answer in both of its steps", () => {
        expect(codeql.match(/&& steps\.rust\.outputs\.changed != 'false'\n/g)).toHaveLength(2);
        expect(codeql.match(/fetch-depth: 2\n/g)).toHaveLength(3);
    });

    describe.skipIf(process.platform === "win32")("the step that decides", () => {
        it.each([
            "crates/srv/src/main.rs",
            "Cargo.toml",
            "crates/srv/Cargo.toml",
            "Cargo.lock",
            ".cargo/config.toml",
            "rust-toolchain.toml",
            ".github/codeql/codeql-config.yml",
        ])("analyses a change to %s", (file) => {
            expect(answerFor(["docs/a.md", file])).toBe("changed=true");
        });

        it("skips a change with no Rust in it", () => {
            expect(answerFor(["docs/a.md", "frontend/x.ts", ".github/workflows/codeql.yml", "a.rs.md"])).toBe("changed=false");
        });

        it("analyses when the changed files cannot be read", () => {
            expect(answerFor([], { shallowWithoutBase: true })).toBe("changed=true");
        });
    });
});
