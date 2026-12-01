// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** A chip's own colour reaches it. Every chip that acts shares one rule that inherits the bar's colour
 *  (`.status-bar .status-bar-item.status-chip`); a chip's own colour rule must be at least as specific and come after
 *  it, or the chip loses its colour. Component tests don't load SCSS, so this compiles the real stylesheet. */

import { join } from "node:path";
import * as sass from "sass";
import { describe, expect, it } from "vitest";

const css = sass.compile(join(__dirname, "StatusBar.scss"), { loadPaths: [join(__dirname, "..")] }).css;

describe("the status chips' stylesheet", () => {
    it("lets the Viewing chip turn the warning colour while a device drives, over the chips' inherited colour", () => {
        const chip = css.search(/\.status-bar \.status-bar-item\.status-chip\s*\{[^}]*color:\s*inherit;/);
        const driving = css.search(/\.status-bar \.status-bar-item\.status-viewing--driving\s*\{[^}]*color:\s*var\(--warning-text-color\);/);
        expect(chip).toBeGreaterThanOrEqual(0);
        expect(driving).toBeGreaterThan(chip);
    });
});
