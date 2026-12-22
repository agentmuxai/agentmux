// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The Windows agentmux-cef compile check: a `#[cfg(windows)]` break in crates/cef must fail PR CI and the merge queue
// before it reaches main, without paying the CEF build on PRs that do not touch what the crate is built from.
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";

const ROOT = join(dirname(fileURLToPath(import.meta.url)), "..");
const source = readFileSync(join(ROOT, ".github/workflows/ci-pr.yml"), "utf8").replace(/\r\n/g, "\n");
const start = source.indexOf("\n  cef-windows:");
const end = source.indexOf("\n  vault-pam:", start + 1);
const job = start >= 0 && end > start ? source.slice(start, end) : "";

describe("the Windows agentmux-cef compile check", () => {
    it("is a job of its own on the existing windows-latest runner", () => {
        expect(start).toBeGreaterThan(0);
        expect(end).toBeGreaterThan(start);
        expect(job).toMatch(/^ {4}runs-on: windows-latest$/m);
        expect(job).not.toMatch(/macos/);
    });

    it("runs only when the classifier says cef, and when it runs it blocks through CI required", () => {
        expect(job).toMatch(/^ {4}needs: changes$/m);
        expect(job).toMatch(/^ {4}if: \$\{\{ !cancelled\(\) && needs\.changes\.outputs\.cef != 'false' \}\}$/m);
        expect(job).not.toMatch(/^ {4}continue-on-error:/m);
        expect(source).toMatch(/^ {4}needs: \[[^\]]*\bcef-windows\b[^\]]*\]$/m);
    });

    it("reuses the nightly's Ninja setup and the CEF build retry before checking", () => {
        expect(job).toContain("- name: Install Ninja (Windows — CMake ships with VS)");
        expect(job).toContain("choco install ninja -y");
        expect(job).toContain("bash scripts/ci-require-tools.sh ninja");
        const check = job.slice(job.indexOf("- name: cargo check --tests -p agentmux-cef (Windows)"));
        expect(check).toContain("for attempt in 1 2 3; do");
        expect(check).toContain("cargo check --tests -p agentmux-cef --features test-authfile");
        expect(check).toMatch(/if \[ "\$attempt" = 3 \]; then exit 1; fi/);
    });

    it("restores main's Windows rust cache and saves nothing from a PR or queue run", () => {
        expect(job).toMatch(/uses: Swatinem\/rust-cache@v2/);
        expect(job).toMatch(/^ {10}shared-key: all-rust-windows$/m);
        expect(job).toMatch(/^ {10}save-if: false$/m);
    });
});
