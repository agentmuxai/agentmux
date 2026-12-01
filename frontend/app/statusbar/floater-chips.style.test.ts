// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** The floater icons' rules reach the markup. Component tests don't load SCSS, so rules nested under `.status-bar-item`
 *  (where the group is not, and the chip is the item itself) once compiled to selectors that matched nothing: the icons
 *  stacked in a column and the bar grew. This compiles the real stylesheet and checks the selectors. */

import { join } from "node:path";
import * as sass from "sass";
import { describe, expect, it } from "vitest";

const css = sass.compile(join(__dirname, "StatusBar.scss"), { loadPaths: [join(__dirname, "..")] }).css;

describe("the floater icons' stylesheet", () => {
    it("lays the group out as one row, as a rule of the bar and not of an item", () => {
        expect(css).toMatch(/\.status-bar \.floater-chips\s*\{[^}]*display:\s*flex;[^}]*flex-direction:\s*row;/);
        expect(css).not.toMatch(/\.status-bar-item \.floater-chips/);
    });

    it("draws a chip, which is itself the item, at the bar's height with no frame", () => {
        expect(css).not.toMatch(/\.status-bar-item \.floater-chip\b/);
        // Every chip that acts (StatusChip.tsx, which the floater icons use) shares the one rule.
        const chip = css.match(/\.status-bar \.status-bar-item\.status-chip\s*\{([^}]*)\}/);
        expect(chip).not.toBeNull();
        expect(chip![1]).toMatch(/height:\s*100%;/);
        expect(chip![1]).toMatch(/min-height:\s*0;/);
        expect(chip![1]).toMatch(/background:\s*transparent;/);
    });

    it("styles the count badge", () => {
        expect(css).toMatch(/\.status-bar \.floater-chip-count\s*\{[^}]*font-size/);
    });
});
