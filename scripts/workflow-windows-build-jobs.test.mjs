// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The Windows build job of the pull-request workflow compiles the whole test suite on a 4-core, 16 GB runner. At four
// rustc processes at once it ran out of memory (`rustc-LLVM ERROR: out of memory`) twice, so the job caps cargo's
// parallel jobs below the core count; this keeps that cap from being dropped by accident.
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
});
