// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// The Pane Tab strip's drop-target hover lands inverted and stays so until the
// hover ends: docs/specs/SPEC_DROP_TARGET_LANDS_INVERTED_2026_10_21.md. jsdom
// runs no CSS animations, so this compiles the real stylesheets and checks the
// rules that make it so.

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

describe("drop target hover that lands inverted", () => {
    const strip = compile("element/PaneTabStrip.scss");
    const indicators = compile("drag/drop-indicators.scss");

    it("a hover costs at most three flashes in any one second, counting its entry and its exit (WCAG 2.3.1)", () => {
        const own = rule(strip, ".pane-tab-strip--foreign-hover");
        const m = /tab-drop-invert-strobe (\d+)ms steps\(1, end\) (\d+)/.exec(own);
        expect(m).not.toBeNull();
        const [cycleMs, count] = [Number(m![1]), Number(m![2])];
        // The stylesheet and the clock that budgets it must agree on the blinks, and a phase is no faster than the clock's.
        expect(count).toBe(BLINK_COUNT);
        expect(cycleMs / 2).toBeGreaterThanOrEqual(BLINK_PHASE_MS);
        // The burst is the only flashing, and it ends normal: entering (1) and two per blink at the most (the clock's cost).
        expect(cycleMs * count).toBeLessThanOrEqual(1000);
        const changes = 1 + 2 * count + 1;
        expect(changes).toBeLessThanOrEqual(CHANGES_PER_SECOND);
        expect(changes).toBe(BLINK_COST);
    });

    it("the outline pulse runs at 0.4 s a direction, twice as fast as before", () => {
        expect(rule(strip, ".pane-tab-strip--foreign-hover")).toMatch(/tab-drop-pulse 0\.4s /);
    });

    it("a strip used as its own drop zone that finds room for its two changes but not a burst is inverted without the blink", () => {
        expect(rule(strip, ".pane-tab-strip--foreign-hover.pane-tab-strip--no-blink")).toContain("filter: invert(1)");
    });

    it("a strip used as its own drop zone that finds the flash budget spent shows the outline alone", () => {
        for (const prefix of ["", ":root[data-motion-reduce~=feedback] "]) {
            const own = rule(strip, prefix + ".pane-tab-strip--foreign-hover.pane-tab-strip--no-invert");
            expect(own).toContain("filter: none");
        }
    });

    it("the hold keyframes end inverted, after a blink", () => {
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

    it("the Pane Tab strip, the pane header and the Window Tab run the same flash, which settles back to normal", () => {
        const tabbar = compile("tab/tabbar.scss");
        expect(tabbar).toContain("tab-drop-invert-strobe 400ms steps(1, end) 2");
        expect(tabbar).not.toContain("tab-drop-invert-hold");
        for (const sel of [".pane-tab-strip--foreign-hover", ".pane-header--foreign-hover"]) {
            const own = rule(strip, sel);
            expect(own, sel).toContain("tab-drop-invert-strobe 400ms steps(1, end) 2");
            expect(own, sel).not.toContain("tab-drop-invert-hold");
            expect(own, sel).toMatch(/tab-drop-pulse 0\.4s /);
        }
    });
});

describe("the pane header's drop target", () => {
    const strip = compile("element/PaneTabStrip.scss");

    it("takes the strip's flash, not a gradient: the same mixin, so one look with the Window Tab", () => {
        const header = rule(strip, ".pane-header--foreign-hover");
        expect(header).toContain("outline: 2px solid var(--drop-target-border)");
        expect(header).not.toContain("gradient");
        expect(strip).not.toContain(".pane-header--foreign-hover::");
    });

    it("with its budget short it is inverted without the blink, or with the budget spent shows the outline alone", () => {
        expect(rule(strip, ".pane-header--foreign-hover.pane-header--no-blink")).toContain("filter: invert(1)");
        for (const prefix of ["", ":root[data-motion-reduce~=feedback] "]) {
            expect(rule(strip, prefix + ".pane-header--foreign-hover.pane-header--no-invert")).toContain("filter: none");
        }
    });
});
