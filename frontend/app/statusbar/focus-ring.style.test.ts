// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** Every button in the status bar shows where the keyboard is. The summary items and the version chip took Tab
 *  focus with no ring. Component tests don't load SCSS, so this compiles the real stylesheet. */

import { join } from "node:path";
import * as sass from "sass";
import { describe, expect, it } from "vitest";

const css = sass.compile(join(__dirname, "StatusBar.scss"), { loadPaths: [join(__dirname, "..")] }).css;

/** The body of the rule whose selector list has exactly `selector` among it. */
function ruleBody(selector: string): string {
    for (const [, selectors, body] of css.matchAll(/([^{}]+)\{([^{}]*)\}/g)) {
        if (selectors.split(",").some((s) => s.trim() === selector)) return body;
    }
    return "";
}

describe("the status bar's keyboard focus", () => {
    it("rings a button inside an item (the summary items)", () => {
        expect(ruleBody(".status-bar .status-bar-item button:focus-visible")).toMatch(/outline:\s*2px solid var\(--accent-color\);/);
    });

    it("rings the version chip, at full strength so the ring can be seen", () => {
        const body = ruleBody(".status-bar .status-version.clickable:focus-visible");
        expect(body).toMatch(/outline:\s*2px solid var\(--accent-color\);/);
        expect(body).toMatch(/outline-offset:\s*-2px;/);
        expect(body).toMatch(/opacity:\s*1;/);
    });
});
