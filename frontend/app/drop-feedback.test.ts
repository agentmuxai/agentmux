// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// Compile the real stylesheets and check the pane-header drop feedback.

import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import * as sass from "sass";
import {
    BLINK_COST,
    BLINK_COUNT,
    BLINK_PHASE_MS,
    CHANGES_PER_SECOND,
} from "./element/drop-blink-clock";
import { describe, expect, it } from "vitest";

const APP = dirname(fileURLToPath(import.meta.url));

function compile(file: string): string {
    return sass.compile(join(APP, file), { loadPaths: [APP] }).css;
}

/** The declarations of the first rule whose selector is exactly `selector`. */
function rule(css: string, selector: string): string {
    const start = css.split("\n").findIndex((line) => line.trim() === `${selector} {`);
    if (start < 0) throw new Error(`no rule for ${selector}`);
    const lines = css.split("\n").slice(start + 1);
    const end = lines.findIndex((line) => line.trim() === "}");
    return lines.slice(0, end).join("\n");
}

describe("the pane header's drop target", () => {
    const strip = compile("element/PaneTabStrip.scss");
    const indicators = compile("drag/drop-indicators.scss");

    it("costs at most three flashes in any one second, counting entry and exit (WCAG 2.3.1)", () => {
        const header = rule(strip, ".pane-header--foreign-hover");
        const m = /tab-drop-invert-strobe (\d+)ms steps\(1, end\) (\d+)/.exec(header);
        expect(m).not.toBeNull();
        const [cycleMs, count] = [Number(m![1]), Number(m![2])];
        expect(count).toBe(BLINK_COUNT);
        expect(cycleMs / 2).toBeGreaterThanOrEqual(BLINK_PHASE_MS);
        expect(cycleMs * count).toBeLessThanOrEqual(1000);
        const changes = 1 + 2 * count + 1;
        expect(changes).toBeLessThanOrEqual(CHANGES_PER_SECOND);
        expect(changes).toBe(BLINK_COST);
    });

    it("runs the outline pulse for 0.4 s", () => {
        expect(rule(strip, ".pane-header--foreign-hover")).toMatch(/tab-drop-pulse 0\.4s /);
    });

    it("holds the header inverted after a blink", () => {
        const start = indicators.indexOf("@keyframes tab-drop-invert-hold");
        expect(start).toBeGreaterThanOrEqual(0);
        const block = indicators.slice(start, indicators.indexOf("\n}", start));
        const steps = [...block.matchAll(/(\d+)%\s*\{\s*filter:\s*invert\((\d)\)/g)].map((m) => [m[1], m[2]]);
        expect(steps).toEqual([
            ["0", "1"],
            ["50", "0"],
            ["100", "1"],
        ]);
    });

    it("uses the same flash as the Window Tab", () => {
        const tabbar = compile("tab/tabbar.scss");
        expect(tabbar).toContain("tab-drop-invert-strobe 400ms steps(1, end) 2");
        expect(tabbar).not.toContain("tab-drop-invert-hold");
        const header = rule(strip, ".pane-header--foreign-hover");
        expect(header).toContain("tab-drop-invert-strobe 400ms steps(1, end) 2");
        expect(header).not.toContain("tab-drop-invert-hold");
        expect(header).toMatch(/tab-drop-pulse 0\.4s /);
    });

    it("takes the same flash mixin as the Window Tab, not a gradient", () => {
        const header = rule(strip, ".pane-header--foreign-hover");
        expect(header).toContain("outline: 2px solid var(--drop-target-border)");
        expect(header).not.toContain("gradient");
    });

    it("keeps the incoming tab label and its readable floor in stepped strips", () => {
        expect(strip).toMatch(
            /\.pane-tab-strip\[data-step=icon\][\s\S]*\.pane-tab:not\(\.pane-tab--active\):not\(\.doc-tab--no-icon\):not\(\.pane-tab--incoming\)/,
        );
        for (const step of ["icon-close", "icon"]) {
            expect(strip).toContain(`.pane-tab-strip[data-step=${step}] .pane-tab:not(.pane-tab--active):not(.pane-tab--incoming)`);
            expect(strip).toMatch(
                new RegExp(
                    `\\.pane-tab-strip\\[data-step=${step}\\][\\s\\S]*\\.pane-tab--incoming\\s*\\{\\s*width:\\s*max\\(76px,\\s*var\\(--pane-tab-active-floor,\\s*76px\\)\\);`,
                ),
            );
        }
        expect(strip).not.toContain(".pane-header--foreign-hover::");
    });

    it("with its budget short it is inverted without the blink, or with the budget spent shows the outline alone", () => {
        expect(rule(strip, ".pane-header--foreign-hover.pane-header--no-blink")).toContain("filter: invert(1)");
        for (const prefix of ["", ":root[data-motion-reduce~=feedback] "]) {
            expect(rule(strip, prefix + ".pane-header--foreign-hover.pane-header--no-invert")).toContain("filter: none");
        }
    });
});
