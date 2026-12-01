// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** The chips that act look like the plain readouts they replaced. Every chip that acts shares one rule
 *  (`.status-bar .status-bar-item.status-chip`): no border (the kit's 1px line would make each chip 2px bigger than a
 *  readout), the bar's colour, and a press that keeps the hover tint instead of the kit's accent frame. A chip's own
 *  colour rule must outrank the pressed rule and come after it, or the chip loses its colour. Component tests don't
 *  load SCSS, so this compiles the real stylesheet. */

import { join } from "node:path";
import * as sass from "sass";
import { describe, expect, it } from "vitest";

const css = sass.compile(join(__dirname, "StatusBar.scss"), { loadPaths: [join(__dirname, "..")] }).css;

function ruleBody(selector: RegExp): string {
    const m = css.match(new RegExp(`(?:^|\\})\\s*${selector.source}\\s*\\{([^}]*)\\}`, "m"));
    return m?.[1] ?? "";
}

describe("the status chips' stylesheet", () => {
    it("draws no border on a chip, so it is the size of a plain readout", () => {
        expect(ruleBody(/\.status-bar \.status-bar-item\.status-chip/)).toMatch(/border:\s*0;/);
    });

    it("keeps the floating panes' icons at their size, with the kit's unseen 1px line they always had", () => {
        const floater = css.search(/\.status-bar \.status-bar-item\.status-chip\.floater-chip\s*\{[^}]*border:\s*1px solid transparent;/);
        const chip = css.search(/\.status-bar \.status-bar-item\.status-chip\s*\{[^}]*border:\s*0;/);
        expect(chip).toBeGreaterThanOrEqual(0);
        expect(floater).toBeGreaterThan(chip);
    });

    it("keeps the hover tint on a press, with no accent frame and the bar's colour", () => {
        const pressed = css.match(/\.status-bar \.status-bar-item\.status-chip:active\s*\{[^}]*\}/g)?.join("\n") ?? "";
        expect(pressed).toMatch(/box-shadow:\s*none;/);
        expect(pressed).toMatch(/background:\s*var\(--hover-bg-color\);/);
        expect(pressed).toMatch(/color:\s*inherit;/);
    });

    it("lets the Viewing chip turn the warning colour while a device drives, pressed or not", () => {
        const pressed = css.search(/\.status-bar \.status-bar-item\.status-chip:active\s*\{[^}]*color:\s*inherit;/);
        const driving = css.search(
            /\.status-bar \.status-bar-item\.status-chip\.status-viewing--driving\s*\{[^}]*color:\s*var\(--warning-text-color\);/
        );
        expect(pressed).toBeGreaterThanOrEqual(0);
        expect(driving).toBeGreaterThan(pressed);
    });
});
