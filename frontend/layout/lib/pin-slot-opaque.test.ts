// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// A pinned pane is drawn over another tab's panes, so its background must be the theme colour's opaque form (the default
// --block-bg-color is translucent, and the tab under the pane showed through its whole body).
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";

const here = dirname(fileURLToPath(import.meta.url));
const read = (p: string) => readFileSync(join(here, p), "utf8").replace(/\r\n/g, "\n");
const scss = read("tilelayout.scss");
const blockScss = read("../../app/block/block.scss");

// A relative colour with no alpha keeps the source colour's alpha (Chromium: `rgb(from #d7d8dcb3 r g b)` is still 70%), so
// "opaque" needs an explicit `/ 1`.
const OPAQUE = String.raw`rgb\(from var\(--block-bg-color\) r g b / (?:1|100%)\);`;

describe("the pin slot", () => {
    it("draws the pinned pane with an opaque background, as a magnified pane is", () => {
        const rule = new RegExp(String.raw`&\.pin-slot \.block-frame-default \.block-frame-default-inner \{\n\s*background-color: ${OPAQUE}\n\s*\}`);
        expect(scss).toMatch(rule);
    });

    it("draws a magnified pane with an opaque background", () => {
        const rule = new RegExp(String.raw`&\.magnified \.block-frame-default-inner \{\n\s*background-color: ${OPAQUE}\n\s*\}`);
        expect(blockScss).toMatch(rule);
    });
});
