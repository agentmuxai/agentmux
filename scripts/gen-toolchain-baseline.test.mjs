// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";
import { BASELINE, render, RUST, TYPESCRIPT } from "./gen-toolchain-baseline.mjs";

const ROOT = join(dirname(fileURLToPath(import.meta.url)), "..");
const read = (path) => readFileSync(join(ROOT, path), "utf8").replace(/\r\n/g, "\n");

describe("the toolchain baseline", () => {
    it("is what the checked-in Rust and TypeScript pins were generated from", () => {
        const out = render(JSON.parse(read(BASELINE)));
        expect(read(RUST), `${RUST}: run node scripts/gen-toolchain-baseline.mjs`).toBe(out.rust);
        expect(read(TYPESCRIPT), `${TYPESCRIPT}: run node scripts/gen-toolchain-baseline.mjs`).toBe(out.ts);
    });

    it("refuses a version that is not concrete", () => {
        for (const version of ["latest", "^1.2.3", "1.2", ""]) {
            const baseline = { format: 1, providers: { claude: { version } } };
            expect(() => render(baseline), version).toThrow(/concrete version/);
        }
    });
});
