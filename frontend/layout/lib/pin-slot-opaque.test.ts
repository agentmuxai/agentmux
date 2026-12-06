// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// A pinned pane is drawn over another tab's panes, so its background must be the theme colour's opaque form (the default
// --block-bg-color is translucent, and the tab under the pane showed through its whole body).
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";

const scss = readFileSync(join(dirname(fileURLToPath(import.meta.url)), "tilelayout.scss"), "utf8").replace(/\r\n/g, "\n");

describe("the pin slot", () => {
    it("draws the pinned pane with an opaque background, as a magnified pane is", () => {
        const rule = /&\.pin-slot \.block-frame-default \.block-frame-default-inner \{\n\s*background-color: rgb\(from var\(--block-bg-color\) r g b\);\n\s*\}/;
        expect(scss).toMatch(rule);
    });
});
