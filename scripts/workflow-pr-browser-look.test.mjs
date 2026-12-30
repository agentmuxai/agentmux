// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Browser watch and eval rest on what the CEF runtime does, so a new runtime must not merge when they no longer hold: the job
// that runs them in the real browser blocks, and a pull request can't get round it.
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";

const ROOT = join(dirname(fileURLToPath(import.meta.url)), "..");
const source = readFileSync(join(ROOT, ".github/workflows/ci-pr.yml"), "utf8").replace(/\r\n/g, "\n");
const start = source.indexOf("\n  browser-look:");
const job = source.slice(start, source.indexOf("\n  cef-windows:", start));

describe("the browser-look job", () => {
    it("runs when the classifier says look, or says nothing", () => {
        expect(start).toBeGreaterThan(0);
        expect(job).toMatch(/^ {4}needs: changes$/m);
        expect(job).toMatch(/^ {4}if: \$\{\{ !cancelled\(\) && needs\.changes\.outputs\.look != 'false' \}\}$/m);
        expect(source).toContain("look: ${{ steps.classify.outputs.look }}");
    });

    it("blocks through CI required when it fails", () => {
        expect(job).not.toMatch(/^ {4}continue-on-error:/m);
        expect(source).toMatch(/^ {4}needs: \[[^\]]*\bbrowser-look\b[^\]]*\]$/m);
    });

    it("runs the check, which takes the runtime the builds ship", () => {
        expect(job).toMatch(/^ {8}run: bash scripts\/browser-look-check\.sh$/m);
        expect(readFileSync(join(ROOT, "scripts/browser-look-check.sh"), "utf8")).toContain("scripts/resolve-cef-runtime.sh");
    });
});
