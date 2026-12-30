// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// A runner a pull request does not need: the review log guard asks for none after a review run that was skipped. It
// must err towards running.
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";

const ROOT = join(dirname(fileURLToPath(import.meta.url)), "..");
const guard = readFileSync(join(ROOT, ".github/workflows/reagent-review-log-guard.yml"), "utf8").replace(/\r\n/g, "\n");

describe("reagent-review-log-guard.yml", () => {
    it("starts no job only after a skipped run: a cancelled or failed one may have printed something", () => {
        expect(guard).toMatch(/\n  guard:\n(?: {4}#.*\n)* {4}if: github\.event\.workflow_run\.conclusion != 'skipped'\n/);
    });
});
