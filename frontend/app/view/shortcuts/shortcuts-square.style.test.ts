// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** Component tests don't load SCSS, so this compiles the real stylesheet and checks the layout
 *  contract the Shortcuts pane relies on: nothing in the pane scrolls, the tiles take the size the
 *  view sets (shortcuts-fit.ts), their icons and labels are fractions of the tile, and the key hints
 *  are small and on the pane's bottom edge. */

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
    it("never scrolls: the pane, its body and the tiles' room all clip", () => {
        for (const selector of [".shortcuts-view", ".shortcuts-body", ".shortcuts-scroll"]) {
            expect(rule(selector), selector).toMatch(/overflow:\s*hidden;/);
        }
        expect(css).not.toMatch(/overflow(-x|-y)?:\s*(auto|scroll)/);
    });

    it("has no square tied to the logo: the body fills the pane, the logo keeps its own size", () => {
        expect(css).not.toMatch(/\.shortcuts-square/);
        expect(css).not.toMatch(/\.empty-pane-logo/);
        const body = rule(".shortcuts-body");
        expect(body).toMatch(/flex:\s*1 1 auto;/);
        expect(body).not.toMatch(/aspect-ratio/);
    });

    it("lays the tiles out on the columns, tile size and gap the view sets", () => {
        const grid = rule(".shortcuts-grid");
        expect(grid).toMatch(/grid-template-columns:\s*repeat\(var\(--shortcuts-cols,\s*4\),\s*var\(--shortcuts-tile,\s*56px\)\);/);
        expect(grid).toMatch(/gap:\s*var\(--shortcuts-gap,\s*6px\);/);
        expect(grid).toMatch(/align-content:\s*center;/);
        const tile = rule(".shortcuts-tile");
        expect(tile).toMatch(/container-type:\s*inline-size;/);
    });

    it("sizes the icon and the label as fractions of the tile, and drops the label from a tile too small for it", () => {
        expect(rule(".shortcuts-tile-icon")).toMatch(/font-size:\s*38cqw;/);
        expect(rule(".shortcuts-tile-label")).toMatch(/font-size:\s*clamp\(9px,\s*12cqw,\s*15px\);/);
        expect(css).toMatch(/@container\s*\(max-width:\s*44px\)\s*\{\s*\.shortcuts-tile-label\s*\{\s*display:\s*none;/);
    });

    it("never clips a label: an ellipsis, and the tile's own tooltip names it", () => {
        const label = rule(".shortcuts-tile-label");
        expect(label).toMatch(/overflow:\s*hidden;/);
        expect(label).toMatch(/text-overflow:\s*ellipsis;/);
        expect(label).toMatch(/white-space:\s*nowrap;/);
    });

    it("makes the key hints small, and the last row of the pane's column", () => {
        const hints = rule(".shortcuts-hints");
        expect(hints).toMatch(/flex:\s*none;/);
        expect(hints).toMatch(/font-size:\s*var\(--text-2xs\);/);
        expect(rule(".shortcuts-hints .ui-kbd")).toMatch(/font-size:\s*var\(--text-3xs\);/);
    });

    it("keeps the key hints on one line: no wrap, the Esc hint goes first, the row goes below 190px unless it holds the no-match sentence, which goes below 140px", () => {
        expect(rule(".shortcuts-hints")).toMatch(/white-space:\s*nowrap;/);
        expect(css).toMatch(/@container shortcuts \(max-width:\s*300px\)\s*\{\s*\.shortcuts-hints \.shortcuts-hint-esc\s*\{\s*display:\s*none;/);
        expect(rule(".shortcuts-hints .shortcuts-hint-nomatch")).toMatch(/white-space:\s*normal;/);
        expect(css).toMatch(/@container shortcuts \(max-width:\s*190px\)\s*\{\s*\.shortcuts-hints:not\(:has\(\.shortcuts-hint-nomatch\)\)\s*\{\s*display:\s*none;/);
        expect(css).toMatch(/@container shortcuts \(max-width:\s*140px\)\s*\{\s*\.shortcuts-hints\s*\{\s*display:\s*none;/);
    });
});
