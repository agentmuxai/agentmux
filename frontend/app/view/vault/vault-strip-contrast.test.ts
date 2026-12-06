// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The changes strip reads in every theme (docs/specs/SPEC_VAULT_PANE_READABILITY_COLOUR_ESSENTIALS_AND_INSTANT_DETAILS_2026_12_05.md
// §4.3, §4.4): its band is a wash of the theme's warning or accent colour over the pane's surface, its count badge a heavier
// wash of the same colour over the band, and the text on both is the main text colour (never the semantic colour, which
// the themes do not tune for small text). This resolves the tokens the way the cascade does and checks 4.5:1 for each, so
// a theme tweak cannot push the strip below the bar unnoticed. The row's own pills are the kit's Pill, which
// pill-colors.test.ts already measures.

import { describe, expect, it } from "vitest";
import { bundledThemeIds, contrast, resolveTheme } from "@/app/element/ui/theme-test-utils";

const AA = 4.5;

describe("the changes strip", () => {
    const themes = bundledThemeIds();

    it("covers every theme, the Omarchy palettes included", () => {
        expect(themes.length).toBeGreaterThanOrEqual(12);
        expect(themes.filter((id) => id.startsWith("omarchy-")).length).toBeGreaterThanOrEqual(24);
    });

    for (const id of ["default", ...themes]) {
        it(`reads in ${id}`, () => {
            const { pick, washOf } = resolveTheme(id);
            const surface = pick("main-bg-color");
            const text = pick("main-text-color");
            expect(surface, "the theme's surface resolves").toBeTruthy();
            expect(text, "the theme's text colour resolves").toBeTruthy();
            for (const [tone, band] of [
                ["warning", "warning-bg"],
                ["accent", "accent-bg"],
            ] as const) {
                const bandColour = washOf(band, surface!);
                expect(contrast(text!, bandColour), `strip text on the ${tone} band in ${id}`).toBeGreaterThanOrEqual(AA);
                const badge = washOf(`${tone}-bg-strong`, bandColour);
                expect(contrast(text!, badge), `count on the ${tone} badge in ${id}`).toBeGreaterThanOrEqual(AA);
            }
        });
    }
});
