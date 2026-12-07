// Copyright 2026, AgentMux Corp
// SPDX-License-Identifier: Apache-2.0

// The nightly's macOS test leg keeps a cache (the only leg that does: its cold build takes hours). A job that reaches its own
// timeout is cancelled in the middle of the cache upload and saves nothing (nightly 12-03: the upload reached 100% and the
// runner was taken away before it was committed), so the steps that compile must be cut before the job is: their limits
// sum to less than the job's, with room for the upload.
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";

const ROOT = join(dirname(fileURLToPath(import.meta.url)), "..");
const source = readFileSync(join(ROOT, ".github/workflows/ci-nightly-build.yml"), "utf8").replace(/\r\n/g, "\n");

/** The `a` of `${{ matrix.os == 'macos-latest' && a || b }}`, or a plain number. */
function macLimit(text) {
    const m = /^\s*timeout-minutes: (?:\$\{\{ matrix\.os == 'macos-latest' && (\d+) \|\| \d+ \}\}|(\d+))\s*$/m.exec(text);
    return m ? Number(m[1] ?? m[2]) : undefined;
}

describe("ci-nightly-build.yml: the macOS leg saves its cache", () => {
    const jobStart = source.search(/^ {2}build-and-test:|^ {2}[a-z-]+:\n {4}name: cargo \$\{\{ matrix\.mode \}\}/m);
    const job = source.slice(jobStart);
    const jobLimit = macLimit(job.slice(job.search(/^ {4}timeout-minutes:/m)));

    it("has a job limit for macOS", () => {
        expect(jobLimit).toBeGreaterThan(0);
    });

    it("cuts each compiling and running step before the job: together they leave at least 30 minutes for the upload", () => {
        const names = [
            "cargo nextest compile (macOS; a timeout here is a cold cache)",
            "cargo nextest run (macOS)",
            "cargo test -p agentmux-cef --features test-authfile",
        ];
        let sum = 0;
        for (const name of names) {
            const at = job.indexOf(`- name: ${name}\n`);
            expect(at, name).toBeGreaterThan(-1);
            const step = job.slice(at, job.indexOf("\n      - ", at + 1));
            const limit = macLimit(step);
            expect(limit, `${name} has a macOS step limit`).toBeGreaterThan(0);
            sum += limit;
        }
        expect(sum).toBeLessThanOrEqual(jobLimit - 30);
    });

    it("keeps the cache on a failed run, and only on the macOS test leg (the release leg builds cold in about 95 minutes)", () => {
        expect(source).toMatch(/cache-on-failure: true/);
        expect(source).toMatch(/save-if: \$\{\{ matrix\.os == 'macos-latest' && matrix\.mode == 'test' \}\}/);
    });
});

describe("the macOS test leg's compile step, when it is cut", () => {
    const text = readFileSync(join(dirname(fileURLToPath(import.meta.url)), "..", ".github/workflows/ci-nightly-build.yml"), "utf8").replace(/\r\n/g, "\n");
    const compile = text.indexOf("      - name: cargo nextest compile (macOS");
    const end = text.indexOf("\n      - name: cargo nextest run (macOS)", compile);
    const between = text.slice(compile, end);
    const cef = text.slice(text.indexOf("      - name: cargo test -p agentmux-cef --features test-authfile"));

    it("has an id the later steps read", () => {
        expect(compile).toBeGreaterThan(0);
        expect(between).toMatch(/^ {8}id: compile$/m);
    });

    it("is followed by a step that ends the cargo and rustc a cut leaves running, when the compile failed", () => {
        expect(between).toMatch(/- name: End what the cut compile left running \(macOS\)/);
        expect(between).toMatch(/steps\.compile\.outcome == 'failure'/);
        expect(between).toMatch(/pkill -x cargo \|\| true/);
        expect(between).toMatch(/pkill -x rustc \|\| true/);
    });

    it("keeps the agentmux-cef step from waiting on that lock", () => {
        const condition = /^ {8}if: (.*)$/m.exec(cef)?.[1] ?? "";
        expect(condition).toMatch(/matrix\.os == 'macos-latest' && steps\.compile\.outcome == 'failure'/);
    });
});
