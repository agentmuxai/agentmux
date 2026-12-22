// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";

// A native browser pane is drawn above the DOM, so a pane that only moves (a swap, a neighbour closing) must be
// re-placed the frame its layout moves, not at the next 200 ms poll: until then the page sits off its chrome.
// Every platform's layout tells the panes (`notifyPaneReflow`) when a leaf's geometry changes.
describe("every platform's tile layout tells native panes when a leaf moves", () => {
    for (const platform of ["darwin", "linux", "win32"]) {
        it(platform, () => {
            const source = readFileSync(new URL(`./TileLayout.${platform}.tsx`, import.meta.url), "utf8");
            expect(source).toMatch(/onLeafGeometryChange:\s*notifyPaneReflow/);
        });
    }
});
