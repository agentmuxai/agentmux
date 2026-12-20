// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// A node's label lives in its header tile: one long unbroken identifier (an id or a path) must wrap inside the
// tile instead of widening the label past it and covering neighbouring nodes. jsdom has no layout, so the
// rules are read from the stylesheet.
import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";

const scss = readFileSync(new URL("./drone-view.scss", import.meta.url), "utf8").replace(/\r\n/g, "\n");

/** The declarations of the first rule whose selector is exactly `selector`. */
function rule(selector: string): string {
    const at = scss.indexOf(`${selector} {`);
    expect(at, `a rule for ${selector}`).toBeGreaterThanOrEqual(0);
    return scss.slice(at, scss.indexOf("}", at));
}

describe("a node's label in its header tile", () => {
    it("wraps at spaces and breaks a long unbroken word inside the tile", () => {
        const label = rule(".drone-node-label");
        expect(label).toMatch(/overflow-wrap:\s*anywhere;/);
        expect(label).toMatch(/word-break:\s*normal;/);
        expect(label).not.toMatch(/white-space:\s*nowrap/);
    });
});
