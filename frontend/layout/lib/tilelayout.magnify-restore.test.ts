// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * A maximized pane is drawn in the magnify overlay; the tiles behind it keep their layout and are hidden by visibility
 * only. `display: none` on a hidden tile collapsed it to 0×0, so restoring had to lay out and render every pane in the
 * tab again in the frame after the click — 301 ms for a nine-pane tab, where maximizing took 17 ms
 * (docs/specs/SPEC_INSTANT_CONTROL_PATH_MINIMIZE_MAXIMIZE_CLOSE_2026_11_27.md §5.4). This is the ratchet for that:
 * the hiding rule stays a visibility toggle, and a browser pane behind the maximized one is made dormant in JS instead
 * (`pane-magnify-hidden.ts`), because CSS cannot hide a native page.
 */

import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";

const scss = readFileSync(new URL("./tilelayout.scss", import.meta.url), "utf8").replace(/\r\n/g, "\n");

/** The body of the first rule whose selector is exactly `selector`, or null. */
function ruleBody(selector: string): string | null {
    const escaped = selector.replace(/[.[\]()>~+*#:^$=|\\]/g, "\\$&").replace(/\s+/g, "\\s+");
    const match = new RegExp(`(?:^|\\n)\\s*${escaped}\\s*\\{([^}]*)\\}`).exec(scss);
    return match ? match[1] : null;
}

describe("a maximized pane's hidden tiles keep their layout", () => {
    it("hides the tile-leaf with visibility, not the tile with display: none", () => {
        const body = ruleBody(".tile-node.tile-hidden > .tile-leaf");
        expect(body, "the rule that hides a tile behind a maximized pane is gone").not.toBeNull();
        expect(body!.replace(/\/\/.*$/gm, "")).toMatch(/visibility:\s*hidden/);
        expect(body!.replace(/\/\/.*$/gm, "")).not.toMatch(/display:\s*none/);
    });

    it("also makes the leaf transparent and pointer-free, so a visible descendant cannot escape it", () => {
        // An explicit `visibility: visible` on a descendant escapes `visibility: hidden` on its ancestor (a settings
        // Reset button does this); a transparent container is the only thing nothing escapes (pane-leaf-members.tsx).
        const body = ruleBody(".tile-node.tile-hidden > .tile-leaf")!.replace(/\/\/.*$/gm, "");
        expect(body).toMatch(/opacity:\s*0\b/);
        expect(body).toMatch(/pointer-events:\s*none/);
    });

    it("never puts display: none on the tile itself for the maximized state", () => {
        const body = ruleBody(".tile-node.tile-hidden");
        expect(body, ".tile-node.tile-hidden must not have a rule of its own: it would collapse the layout").toBeNull();
    });
});
