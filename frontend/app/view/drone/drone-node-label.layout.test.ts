// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// A node's tile has a fixed 144x76 footprint (TILE_W x TILE_H in drone-canvas-helpers.ts) that
// Auto layout relies on without measuring nodes. A long label or summary is truncated inside
// that footprint instead of growing the tile over the row below; the full label stays in the
// tile's hover tip and the selected node's editor. jsdom has no layout, so the rules are read
// from the stylesheet (the real-browser footprint test measures the result).
import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";

const scss = readFileSync(new URL("./drone-view.scss", import.meta.url), "utf8").replace(/\r\n/g, "\n");

/** The declarations of the first rule whose selector is exactly `selector`. */
function rule(selector: string): string {
    const at = scss.indexOf(`${selector} {`);
    expect(at, `a rule for ${selector}`).toBeGreaterThanOrEqual(0);
    return scss.slice(at, scss.indexOf("}", at));
}

describe("a node's fixed tile footprint", () => {
    it("fixes the tile at the layout's 144x76 size as a column", () => {
        const tile = rule(".drone-node");
        expect(tile).toMatch(/width:\s*144px;/);
        expect(tile).toMatch(/height:\s*76px;/);
        expect(tile).toMatch(/display:\s*flex;/);
        expect(tile).toMatch(/flex-direction:\s*column;/);
        // The editor overlay is a child positioned beside the tile; clipping the tile would hide it.
        expect(tile).not.toMatch(/overflow:\s*hidden/);
    });

    it("keeps a long label on one ellipsised line inside the tile", () => {
        const label = rule(".drone-node-label");
        expect(label).toMatch(/white-space:\s*nowrap;/);
        expect(label).toMatch(/overflow:\s*hidden;/);
        expect(label).toMatch(/text-overflow:\s*ellipsis;/);
        expect(label).toMatch(/max-width:\s*100%;/);
    });

    it("clamps the summary to two lines, and to one while a status row is shown", () => {
        const summary = rule(".drone-node-summary");
        expect(summary).toMatch(/-webkit-line-clamp:\s*2;/);
        expect(summary).toMatch(/overflow:\s*hidden;/);
        expect(summary).toMatch(/-webkit-box-orient:\s*vertical;/);
        const withStatus = rule(".drone-node-statusrow + .drone-node-summary");
        expect(withStatus).toMatch(/-webkit-line-clamp:\s*1;/);
    });
});
