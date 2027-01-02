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

/** The `a` and `b` of `${{ matrix.os == 'macos-latest' && a || b }}`, or a plain number for both. */
function limits(text) {
    const m = /^\s*timeout-minutes: (?:\$\{\{ matrix\.os == 'macos-latest' && (\d+) \|\| (\d+) \}\}|(\d+))\s*$/m.exec(text);
    return m ? { mac: Number(m[1] ?? m[3]), other: Number(m[2] ?? m[3]) } : undefined;
}
const macLimit = (text) => limits(text)?.mac;
const windowsLimit = (text) => limits(text)?.other;

/** One `- name:` step, from its name to the next step (`\n      - `), or the rest of the text. */
function step(job, name) {
    const at = job.indexOf(`- name: ${name}\n`);
    expect(at, name).toBeGreaterThan(-1);
    const end = job.indexOf("\n      - ", at + 1);
    return job.slice(at, end === -1 ? job.length : end);
}

/** The job's own limit: `release` is the macOS release leg's, `test` every other leg's. */
function jobLimits(job) {
    const m = /^ {4}timeout-minutes: \$\{\{ matrix\.os == 'macos-latest' && matrix\.mode == 'release' && (\d+) \|\| (\d+) \}\}$/m.exec(job);
    return m ? { release: Number(m[1]), test: Number(m[2]) } : undefined;
}

describe("ci-nightly-build.yml: the macOS test legs save their cache", () => {
    const job = source.slice(source.search(/^ {2}build-and-test:/m));
    const jobLimit = jobLimits(job)?.test;

    it("has a job limit for macOS: 240 for the test legs, 330 for the release leg, which builds cold", () => {
        expect(jobLimits(job)).toEqual({ release: 330, test: 240 });
    });

    it("is two legs, srv and rest, each with its own cache", () => {
        expect(job).toMatch(/- os: macos-latest\n {12}mode: test\n {12}group: srv/);
        expect(job).toMatch(/- os: macos-latest\n {12}mode: test\n {12}group: rest/);
        // A literal (not a regex): `{0}` in the key would read as a regex quantifier.
        expect(source).toContain("key: ${{ matrix.mode }}${{ matrix.group && format('-{0}', matrix.group) || '' }}");
    });

    it("cuts the srv leg's steps before the job: together they leave at least 30 minutes for the upload", () => {
        const sum = ["cargo nextest compile (srv; a timeout here is a cold cache)", "cargo nextest run (srv)"]
            .map((name) => macLimit(step(job, name)))
            .reduce((a, b) => a + b, 0);
        expect(sum).toBeLessThanOrEqual(jobLimit - 30);
    });

    it("cuts the rest leg's steps before the job: together they leave at least 30 minutes for the upload", () => {
        const names = [
            "cargo nextest compile (rest; a timeout here is a cold cache)",
            "cargo nextest run (rest)",
            "cargo test -p agentmux-cef --features test-authfile",
        ];
        const sum = names.map((name) => macLimit(step(job, name))).reduce((a, b) => a + b, 0);
        expect(sum).toBeLessThanOrEqual(jobLimit - 30);
    });

    it("keeps the cache on a failed run, and only on the macOS test legs (the release leg builds cold)", () => {
        expect(source).toMatch(/cache-on-failure: true/);
        expect(source).toMatch(/save-if: \$\{\{ matrix\.os == 'macos-latest' && matrix\.mode == 'test' \}\}/);
    });
});

describe("the macOS test leg's compile steps, when one is cut", () => {
    const text = source.replace(/\r\n/g, "\n");
    const start = text.indexOf("      - name: cargo nextest compile (srv");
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
        expect(condition).toMatch(/matrix\.group != 'srv'/);
        expect(condition).toMatch(/steps\.compile-rest\.outcome == 'failure'/);
    });
});

// One Windows test leg ran the whole workspace in one `cargo test` and reached its 150 minutes with no test failing
// (12-26). It is two legs now, like macOS, and nextest runs the tests in parallel.
describe("ci-nightly-build.yml: the Windows test legs", () => {
    const job = source.slice(source.search(/^ {2}build-and-test:/m), source.search(/^ {2}frontend:/m));
    const jobLimit = jobLimits(job)?.test;

    it("is two legs, srv and rest, instead of the one test leg", () => {
        expect(job).toMatch(/exclude:\n {10}- os: windows-latest\n {12}mode: test\n/);
        expect(job).toMatch(/- os: windows-latest\n {12}mode: test\n {12}group: srv/);
        expect(job).toMatch(/- os: windows-latest\n {12}mode: test\n {12}group: rest/);
        expect(step(job, "cargo nextest (Linux, the whole workspace)")).toMatch(/matrix\.os == 'ubuntu-latest'/);
    });

    it("cuts each leg's steps before the job", () => {
        const sum = (names) => names.map((name) => windowsLimit(step(job, name))).reduce((a, b) => a + b, 0);
        expect(sum(["cargo nextest compile (srv; a timeout here is a cold cache)", "cargo nextest run (srv)"]))
            .toBeLessThanOrEqual(jobLimit - 30);
        expect(sum([
            "cargo nextest compile (rest; a timeout here is a cold cache)",
            "cargo nextest run (rest)",
            "cargo test -p agentmux-cef --features test-authfile",
        ])).toBeLessThanOrEqual(jobLimit - 30);
    });

    it("leaves no crate untested: what the rest leg skips is run by the srv leg or the agentmux-cef step", () => {
        for (const name of ["cargo nextest compile (rest; a timeout here is a cold cache)", "cargo nextest run (rest)"]) {
            expect(step(job, name)).toContain("left_out=(--exclude agentmux-srv-core --exclude agentmux-srv)");
            expect(step(job, name)).toContain('left_out+=(--exclude agentmux-cef)');
        }
        expect(step(job, "cargo nextest run (srv)")).toContain("cargo nextest run -p agentmux-srv-core -p agentmux-srv ");
        expect(step(job, "cargo nextest run (srv)")).toContain("cargo test --doc -p agentmux-srv-core");
        expect(step(job, "cargo nextest run (rest)")).toContain('cargo test --doc --workspace "${left_out[@]}"');
        expect(step(job, "cargo test -p agentmux-cef --features test-authfile")).toContain("!cancelled()");
    });
});
