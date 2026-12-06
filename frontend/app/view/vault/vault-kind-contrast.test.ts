// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The kind chip's icon reads on its own chip in every bundled theme, the Omarchy palettes included: the chip is a 20% wash of the
// section's hue over the surface, the icon the hue mixed 50% with the main text colour (vault-view.scss `.vault-kind-chip`), and the
// icon is a meaningful graphic, so WCAG 1.4.11 asks 3:1 of it against the chip.
// The hues are the section's (`--vault-type-*` come from the terminal palette through `--process-kind-*`, theme.scss).

import { describe, expect, it } from "vitest";
import { bundledThemeIds, contrast, resolveTheme, type Rgb } from "@/app/element/ui/theme-test-utils";

const NON_TEXT = 3;
/** How much of the hue the icon keeps; the rest is the main text colour (the pale yellow of two light palettes needs the text). */
const ICON_HUE = 0.5;
const HUES = { personal: "term-cyan", cards: "term-yellow", "api-keys": "term-magenta", logins: "term-blue", notes: "term-green" } as const;

/** `color-mix(in srgb, a pct%, b)`: `pct` of `a`, the rest `b`. */
const mix = (a: Rgb, b: Rgb, pct: number): Rgb => [0, 1, 2].map((i) => Math.round(a[i] * pct + b[i] * (1 - pct))) as Rgb;

describe("the kind chips", () => {
    const themes = bundledThemeIds();

    it("cover every theme, the Omarchy palettes included", () => {
        expect(themes.filter((id) => id.startsWith("omarchy-")).length).toBeGreaterThanOrEqual(24);
    });

    for (const id of ["default", ...themes]) {
        it(`read in ${id}`, () => {
            const { pick } = resolveTheme(id);
            const surface = pick("main-bg-color");
            const text = pick("main-text-color");
            expect(surface && text, "the theme's surface and text resolve").toBeTruthy();
            for (const [section, token] of Object.entries(HUES)) {
                const hue = pick(token);
                expect(hue, `${token} resolves in ${id}`).toBeTruthy();
                const fill = mix(hue!, surface!, 0.2);
                const icon = mix(hue!, text!, ICON_HUE);
                expect(contrast(icon, fill), `the ${section} chip's icon in ${id}`).toBeGreaterThanOrEqual(NON_TEXT);
            }
        });
    }
});
