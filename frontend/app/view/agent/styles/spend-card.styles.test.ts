// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { describe, expect, it } from "vitest";

const scss = readFileSync(resolve(__dirname, "_spend-card.scss"), "utf8");

/** The declarations of one rule in the card's stylesheet, from its selector to its closing brace. */
function rule(selector: string): string {
    const start = scss.indexOf(`${selector} {`);
    expect(start, `${selector} is in the stylesheet`).toBeGreaterThan(-1);
    return scss.slice(start, scss.indexOf("}", start));
}

describe("the spend card's action row", () => {
    it("can shrink to the card's width and wrap its buttons, so none runs past the edge in a narrow pane", () => {
        const actions = rule(".agent-spend-card-actions");
        expect(actions).not.toMatch(/flex-shrink:\s*0/);
        expect(actions).toMatch(/flex-wrap:\s*wrap/);
        expect(actions).toMatch(/min-width:\s*0/);
        expect(actions).toMatch(/max-width:\s*100%/);
    });
});
