// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";

import { formatMem } from "./blockstats";
import { FIGURE_CH, formatCpu, formatTokenFigure } from "@/util/figures";

const MIB = 1024 * 1024;

describe("the composer strip's figures fit the room they are given", () => {
    it("processor use", () => {
        expect([0, 9.9, 10, 99.9, 99.96, 100, 1600].map(formatCpu)).toEqual(["0.0%", "9.9%", "10.0%", "99.9%", "100%", "100%", "1600%"]);
    });

    it("memory", () => {
        const shown = [512 * 1024, 999 * 1024, 1000 * 1024, 999 * MIB, 1000 * MIB, 1229 * MIB, 12 * 1024 * MIB].map(formatMem);
        expect(shown).toEqual(["512K", "999K", "1M", "999M", "1.0G", "1.2G", "12G"]);
    });

    it("tokens", () => {
        expect([999, 9_000, 9_960, 10_000, 999_600, 1_000_000].map(formatTokenFigure)).toEqual(["999", "9.0k", "10k", "10k", "1.0m", "1.0m"]);
    });

    it("is never longer than its box, at any size", () => {
        for (let n = 1; n < 900_000_000; n = Math.ceil(n * 1.013)) {
            expect(formatTokenFigure(n).length, `${n} tokens`).toBeLessThanOrEqual(FIGURE_CH.tokens);
            expect(formatMem(n * 1024).length, `${n} KiB`).toBeLessThanOrEqual(FIGURE_CH.mem);
        }
        for (let percent = 0; percent <= 3200; percent += 0.05) {
            expect(formatCpu(percent).length, `${percent}%`).toBeLessThanOrEqual(FIGURE_CH.cpu);
        }
    });
});
