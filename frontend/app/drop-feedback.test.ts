// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// Compile the real stylesheets and check the pane-header drop feedback.

import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import * as sass from "sass";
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
