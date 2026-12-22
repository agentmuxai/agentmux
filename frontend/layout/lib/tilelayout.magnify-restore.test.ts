// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * A maximized pane is drawn in the magnify overlay; the tiles behind it keep their layout and are hidden by opacity
 * only. The history matters, because each step was measured (docs/specs/SPEC_INSTANT_CONTROL_PATH_MINIMIZE_MAXIMIZE_CLOSE_2026_11_27.md §5.4):
 *
 * - `display: none` on a hidden tile collapsed it to 0×0, so restoring had to lay out and render every pane in the tab
 *   again in the frame after the click — 301 ms for a nine-pane tab, where maximizing took 17 ms.
 * - `visibility: hidden` on the leaf kept the layout, but it is inherited: hiding thirteen tiles recomputed the style of
 *   every descendant, and the layout read that moves the magnified leaf paid for it (21 → 120 ms in that read), which
 *   made maximizing slower than before (worst frame 84 → 167 ms).
 * - Opacity is a group property: only the leaf is recomputed, nothing inside paints through it (a descendant cannot
 *   escape it, unlike an explicit `visibility: visible`), and the restore is one compositor change. The tile is `inert`
 *   while hidden (TileLayout.core.tsx) so its controls leave the tab order and the pointer, as `display: none` did.
 *
 * This is the ratchet for that: the hiding rule stays a layout-preserving, non-inherited group hide.
 */

import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";

const scss = readFileSync(new URL("./tilelayout.scss", import.meta.url), "utf8").replace(/\r\n/g, "\n");

/** The body of the first rule whose selector is exactly `selector`, or null. */
function ruleBody(selector: string): string | null {
    const escaped = selector.replace(/[.[\]()>~+*#:^$=|\\]/g, "\\$&").replace(/\s+/g, "\\s+");
    const match = new RegExp(`(?:^|\\n)\\s*${escaped}\\s*\\{([^}]*)\\}`).exec(scss);
    return match ? match[1].replace(/\/\/.*$/gm, "") : null;
}

describe("a maximized pane's hidden tiles keep their layout", () => {
    it("hides the tile-leaf by opacity, not by display: none and not by inherited visibility", () => {
        const body = ruleBody(".tile-node.tile-hidden > .tile-leaf");
        expect(body, "the rule that hides a tile behind a maximized pane is gone").not.toBeNull();
        expect(body).toMatch(/opacity:\s*0\b/);
        expect(body).toMatch(/pointer-events:\s*none/);
        // Not layout: both would bring back the restore's re-layout.
        expect(body).not.toMatch(/display:\s*none/);
        // Not visibility: it inherits, so hiding many tiles recomputes every descendant and slows the maximize.
        expect(body).not.toMatch(/visibility:\s*hidden/);
    });

    it("never puts display: none on the tile itself for the maximized state", () => {
        const body = ruleBody(".tile-node.tile-hidden");
        expect(body, ".tile-node.tile-hidden must not have a rule of its own: it would collapse the layout").toBeNull();
    });
});

describe("the Restore click's preview (layoutRestorePreview.ts)", () => {
    it("hides the maximized pane and its backdrop by opacity alone, so the click's frame is one compositor change", () => {
        const body = ruleBody(".magnified-node-backdrop.is-restoring, .magnify-container.is-restoring");
        expect(body, "the rule that clears the overlay for the preview is gone").not.toBeNull();
        expect(body).toMatch(/opacity:\s*0\b/);
        expect(body).toMatch(/pointer-events:\s*none/);
        expect(body).not.toMatch(/display:\s*none/);
        expect(body).not.toMatch(/visibility:\s*hidden/);
    });
});
