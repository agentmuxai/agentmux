// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The nightly's agentmux-cef test step compiles cef-dll-sys, whose build script downloads the CEF distribution. One dropped
// connection ended a night in 20 seconds without a test run, so the build is retried; the tests themselves must not be.
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";

const ROOT = join(dirname(fileURLToPath(import.meta.url)), "..");
const source = readFileSync(join(ROOT, ".github/workflows/ci-nightly-build.yml"), "utf8").replace(/\r\n/g, "\n");
const start = source.indexOf("      - name: cargo test -p agentmux-cef --features test-authfile");
const step = source.slice(start, source.indexOf("\n      - name:", start + 1));

describe("the nightly's agentmux-cef test step", () => {
    it("is found", () => {
        expect(start).toBeGreaterThan(0);
    });

    it("runs in bash, so one script serves every OS", () => {
        expect(step).toMatch(/^ {8}shell: bash$/m);
    });

    it("retries the build alone, up to three times", () => {
        expect(step).toMatch(/for attempt in 1 2 3/);
        expect(step).toMatch(/cargo test -p agentmux-cef --features test-authfile --no-run/);
    });

    it("runs the tests once, outside the retry loop", () => {
        const runs = step.split("\n").filter((l) => /^ {10}cargo test .*--no-fail-fast/.test(l));
        expect(runs).toHaveLength(1);
        expect(step.indexOf("done")).toBeLessThan(step.indexOf("--no-fail-fast"));
    });
});
