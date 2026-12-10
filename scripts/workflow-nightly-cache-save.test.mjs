// Copyright 2026, AgentMux Corp
// SPDX-License-Identifier: Apache-2.0

// The nightly's macOS test legs keep a cache (the only legs that do: their cold build takes hours). A job that reaches its
// own timeout is cancelled in the middle of the cache upload and saves nothing (nightly 12-03: the upload reached 100% and
// the runner was taken away before it was committed), so the steps that compile must be cut before the job is: their limits
// sum to less than the job's, with room for the upload. The leg is two legs since 12-10 (`srv` and `rest`, split so each
// group's compile fits its step's cap), so each group's steps are summed on its own.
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

/** One `- name:` step, from its name to the next step (`\n      - `), or the rest of the text. */
function step(job, name) {
    const at = job.indexOf(`- name: ${name}\n`);
    expect(at, name).toBeGreaterThan(-1);
    const end = job.indexOf("\n      - ", at + 1);
    return job.slice(at, end === -1 ? job.length : end);
}

describe("ci-nightly-build.yml: the macOS test legs save their cache", () => {
    const job = source.slice(source.search(/^ {2}build-and-test:/m));
    const jobLimit = macLimit(job.slice(job.search(/^ {4}timeout-minutes:/m)));

    it("has a job limit for macOS", () => {
        expect(jobLimit).toBe(330);
    });

    it("is two legs, srv and rest, each with its own cache", () => {
        expect(job).toMatch(/- os: macos-latest\n {12}mode: test\n {12}group: srv/);
        expect(job).toMatch(/- os: macos-latest\n {12}mode: test\n {12}group: rest/);
        // A literal (not a regex): `{0}` in the key would read as a regex quantifier.
        expect(source).toContain("key: ${{ matrix.mode }}${{ matrix.group && format('-{0}', matrix.group) || '' }}");
    });

    it("cuts the srv leg's steps before the job: together they leave at least 30 minutes for the upload", () => {
        const sum = ["cargo nextest compile (macOS srv; a timeout here is a cold cache)", "cargo nextest run (macOS srv)"]
            .map((name) => macLimit(step(job, name)))
            .reduce((a, b) => a + b, 0);
        expect(sum).toBeLessThanOrEqual(jobLimit - 30);
    });

    it("cuts the rest leg's steps before the job: together they leave at least 30 minutes for the upload", () => {
        const names = [
            "cargo nextest compile (macOS rest; a timeout here is a cold cache)",
            "cargo nextest run (macOS rest)",
            "cargo test -p agentmux-cef --features test-authfile",
        ];
        const sum = names.map((name) => macLimit(step(job, name))).reduce((a, b) => a + b, 0);
        expect(sum).toBeLessThanOrEqual(jobLimit - 30);
    });

    it("keeps the cache on a failed run, and only on the macOS test legs (the release leg builds cold in about 95 minutes)", () => {
        expect(source).toMatch(/cache-on-failure: true/);
        expect(source).toMatch(/save-if: \$\{\{ matrix\.os == 'macos-latest' && matrix\.mode == 'test' \}\}/);
    });
});

describe("the macOS test leg's compile steps, when one is cut", () => {
    const text = source.replace(/\r\n/g, "\n");
    const start = text.indexOf("      - name: cargo nextest compile (macOS srv");
    const end = text.indexOf("\n      - name: End what the cut compile left running (macOS)");
    const between = text.slice(start, end);
    const cef = step(text, "cargo test -p agentmux-cef --features test-authfile");

    it("has an id the later steps read, one per leg", () => {
        expect(start).toBeGreaterThan(0);
        expect(between).toMatch(/^ {8}id: compile$/m);
        expect(between).toMatch(/^ {8}id: compile-rest$/m);
    });

    it("is followed by a step that ends the cargo and rustc a cut leaves running, when either compile failed", () => {
        expect(text).toMatch(/- name: End what the cut compile left running \(macOS\)/);
        expect(text).toMatch(/steps\.compile\.outcome == 'failure' \|\| steps\.compile-rest\.outcome == 'failure'/);
        expect(text).toMatch(/pkill -x cargo \|\| true/);
        expect(text).toMatch(/pkill -x rustc \|\| true/);
    });

    it("keeps the agentmux-cef step on the rest leg, and from waiting on that lock", () => {
        const condition = /^ {8}if: (.*)$/m.exec(cef)?.[1] ?? "";
        expect(condition).toMatch(/matrix\.group != 'rest'/);
        expect(condition).toMatch(/steps\.compile-rest\.outcome == 'failure'/);
    });
});
