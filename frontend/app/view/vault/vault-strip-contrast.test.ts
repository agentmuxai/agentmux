// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The strip's band and count badge are washes of the warning or accent colour with the main text on them
// (SPEC_VAULT_PANE_READABILITY... §4.4); every bundled theme must keep that text at 4.5:1.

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
