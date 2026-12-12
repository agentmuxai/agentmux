// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** Component tests don't load SCSS, so this compiles the real stylesheet and checks the layout
 *  contract the Shortcuts pane relies on: one centered square the size of the background logo, with
 *  the tiles and their icons/labels as fractions of it. */

import { join } from "node:path";
import * as sass from "sass";
import { describe, expect, it } from "vitest";

const css = sass.compile(join(__dirname, "shortcuts.scss"), { loadPaths: [join(__dirname, "..", "..", "..")] }).css;

const rule = (selector: string): string => {
    const escaped = selector.replace(/[.*+?^${}()|[\]\\]/g, "\\$&").replace(/\s+/g, "\\s+");
    const found = css.match(new RegExp(`${escaped}\\s*\\{([^}]*)\\}`));
    expect(found, selector).not.toBeNull();
    return found![1];
};

describe("the Shortcuts pane's stylesheet", () => {
    it("draws one centered square, the background logo's size, that grows and shrinks with the pane", () => {
        const square = rule(".shortcuts-square");
        // The logo's own rule (70% of the pane, up to 560px) with a floor so a tiny pane keeps usable buttons.
        expect(square).toMatch(/width:\s*clamp\(280px,\s*70%,\s*560px\);/);
        expect(square).toMatch(/aspect-ratio:\s*1;/);
        expect(square).toMatch(/margin:\s*auto;/);
    });

    it("makes the logo the square itself, so the two can never drift apart", () => {
        expect(rule(".shortcuts-square .empty-pane-logo")).toMatch(/width:\s*100%;/);
    });

    it("sizes the tiles, their icons and their labels as fractions of that square", () => {
        const grid = rule(".shortcuts-grid");
        expect(grid).toMatch(/grid-template-columns:\s*repeat\(auto-fit,\s*minmax\(min\(18cqw,\s*100%\),\s*1fr\)\);/);
        expect(grid).toMatch(/align-content:\s*safe center;/);
        expect(rule(".shortcuts-tile-icon")).toMatch(/font-size:\s*clamp\(16px,\s*5cqw,\s*36px\);/);
        expect(rule(".shortcuts-tile-label")).toMatch(/font-size:\s*clamp\(10px,\s*2\.1cqw,\s*15px\);/);
    });

    it("never clips a label: an ellipsis, and the tile's own tooltip names it", () => {
        const label = rule(".shortcuts-tile-label");
        expect(label).toMatch(/overflow:\s*hidden;/);
        expect(label).toMatch(/text-overflow:\s*ellipsis;/);
        expect(label).toMatch(/white-space:\s*nowrap;/);
    });
});
