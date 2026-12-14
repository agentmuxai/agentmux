// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The Windows build job of the pull-request workflow compiles the whole test suite on a 4-core, 16 GB runner. At four
// rustc processes at once it ran out of memory (`rustc-LLVM ERROR: out of memory`) twice, so the job caps cargo's
// parallel jobs below the core count; this keeps that cap from being dropped by accident. The cap alone did not hold (the
// server's two big compiles, its unit test binary and the binary itself, still ran together), so the job builds them one
// after the other before it archives.
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";

const ROOT = join(dirname(fileURLToPath(import.meta.url)), "..");
const source = readFileSync(join(ROOT, ".github/workflows/ci-pr.yml"), "utf8").replace(/\r\n/g, "\n");
const start = source.indexOf("\n  rust-windows-build:");
const end = source.indexOf("\n  rust-windows:", start + 1);
const job = source.slice(start, end);

describe("the Windows build job", () => {
    it("is the job that builds on windows-latest", () => {
        expect(start).toBeGreaterThan(0);
        expect(end).toBeGreaterThan(start);
        expect(job).toMatch(/runs-on: windows-latest/);
    });

    it("caps cargo's parallel jobs under the runner's four cores", () => {
        const jobs = Number(/^ {6}CARGO_BUILD_JOBS: (\d+)$/m.exec(job)?.[1]);
        expect(jobs).toBeGreaterThanOrEqual(1);
        expect(jobs).toBeLessThan(4);
    });

    it("builds the server's test binaries one at a time, before the archive, from the archive's package list", () => {
        const serial = job.indexOf("- name: Build the server's test binaries one at a time");
        const archive = job.indexOf("- name: cargo nextest archive (CEF-free crates)");
        expect(serial).toBeGreaterThan(0);
        expect(archive).toBeGreaterThan(serial);
        const step = job.slice(serial, archive);
        // Every call names the same small binaries, so each is built with the features of the archive; the core's unit
        // tests and the server's test binary are then built once each, in a call of their own.
        expect(step).toMatch(/small=\(--bin agentmux --bin agentmux-mcp --bin agentmux-bashwrap --bin agentmux-launcher\)\n/);
        expect(step).toMatch(/cargo test --no-run "\$\{pkgs\[@\]\}" "\$\{small\[@\]\}"\n/);
        expect(step).toMatch(/cargo test --no-run "\$\{pkgs\[@\]\}" "\$\{small\[@\]\}" --lib\n/);
        expect(step).toMatch(/cargo test --no-run "\$\{pkgs\[@\]\}" "\$\{small\[@\]\}" --bin agentmux-srv\n/);
        // Same packages, so cargo resolves the same features and the archive reuses what these built.
        const listOf = (text) => [...text.matchAll(/-p (agentmux-[a-z-]+)/g)].map((m) => m[1]).sort();
        const archiveLine = job.slice(archive).split("\n").find((l) => l.includes("cargo nextest archive -p")) ?? "";
        expect(listOf(step.split("\n").find((l) => l.includes("pkgs=(")) ?? "")).toEqual(listOf(archiveLine));
    });

    it("gives the build time for the serial compiles", () => {
        expect(Number(/^ {4}timeout-minutes: (\d+)$/m.exec(job)?.[1])).toBeGreaterThanOrEqual(45);
    });
});
