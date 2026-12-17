// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The reveal dialog's rows in a narrow pane (#50367): at 200% chrome zoom a 320px pane leaves about 160px of room, and the
 * row (a label of 8em, the value, Hide, Copy) was a single line that ran past the dialog's right edge. A row wraps, and
 * Hide and Copy are one group that moves to a line of its own. jsdom loads no stylesheet, so the rules are read from the source.
 */

import { readFileSync } from "node:fs";
import { join } from "node:path";
import { describe, expect, it } from "vitest";

const scss = readFileSync(join(__dirname, "vault-view.scss"), "utf8");
const tsx = readFileSync(join(__dirname, "vault-reveal.tsx"), "utf8");

/** The declarations of the first rule whose selector is exactly `selector`. */
function ruleOf(selector: string): string {
    const at = scss.indexOf(`\n${selector} {`);
    expect(at, selector).toBeGreaterThanOrEqual(0);
    return scss.slice(at, scss.indexOf("\n}", at));
}

describe("a reveal row in a narrow pane", () => {
    it("wraps instead of running past the dialog's edge", () => {
        expect(ruleOf(".vault-reveal-part")).toMatch(/display: flex;\s*flex-wrap: wrap;/);
    });

    it("keeps Hide (or Reveal) and Copy together, on the right, wherever the row wraps them", () => {
        expect(ruleOf(".vault-reveal-actions")).toMatch(/display: flex;\s*flex: none;/);
        expect(ruleOf(".vault-reveal-actions")).toContain("margin-left: auto");
        const group = tsx.slice(tsx.indexOf('<span class="vault-reveal-actions">'), tsx.indexOf("</span>", tsx.indexOf('<span class="vault-reveal-actions">') + 40));
        expect(group).toContain("props.onHide");
        expect(group).toContain("props.onReveal");
        expect(group).toContain("props.onCopy");
    });

    it("lets the value take the room that is left and shrink below its own text", () => {
        expect(ruleOf(".vault-reveal-value")).toMatch(/flex: 1 1 6em;\s*min-width: 0;/);
    });
});
