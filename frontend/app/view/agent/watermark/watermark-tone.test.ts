// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The watermark's opacity is checked, not trusted (docs/specs/SPEC_AGENT_PANE_WATERMARK_2026_11_30.md §4, §6): over every theme's
 * real surface (read from the theme files), for every palette slot in that theme's identity tone, at each level, the ink's step in
 * lightness from the surface lands in the level's band, only the opacity was nudged (and within the limit), and the pane's text
 * keeps its contrast over the inked pixels.
 */

import { readdirSync, readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
import { LIGHT_THEME_IDS } from "@/app/menu/base-menus";
import { contrastRatio, slotRoleColor } from "@/app/block/pane-color-scheme";
import { PALETTE } from "@/app/theme/palette";
import {
    BASE_ALPHA,
    composite,
    DEFAULT_WATERMARK,
    FALLBACK_INK,
    inkStep,
    NUDGE_LIMIT,
    REFERENCE_SURFACE,
    rgbToHex,
    STEP_BAND,
    watermarkAlpha,
    watermarkLevel,
    type WatermarkLevel,
} from "./watermark-tone";

const read = (rel: string) => readFileSync(new URL(rel, import.meta.url), "utf8");
const token = (scss: string, name: string) => scss.match(new RegExp(`--${name}:\\s*([^;]+);`))?.[1];
/** `rgb(...)`, `rgba(...)` or `#rrggbb` as `#rrggbb`. */
const hexOf = (v: string | undefined): string | undefined => rgbToHex(v) ?? v?.match(/#[0-9a-f]{6}\b/i)?.[0];
const base = read("../../../theme.scss");
const themeDir = new URL("../../../themes/", import.meta.url);
const themeIds = readdirSync(themeDir)
    .filter((f) => f.endsWith(".scss") && f !== "index.scss")
    .map((f) => f.replace(/\.scss$/, ""));

/** Every theme's pane surface and text, as the theme files declare them (a theme that declares none uses the base's). */
const themes = ["default", ...themeIds].map((id) => {
    const own = id === "default" ? "" : readFileSync(new URL(`${id}.scss`, themeDir), "utf8");
    const pick = (name: string) => hexOf(token(own, name)) ?? hexOf(token(base, name));
    return { id, light: LIGHT_THEME_IDS.has(id), surface: pick("main-bg-color")!, text: pick("main-text-color")! };
});
const LEVELS: Array<Exclude<WatermarkLevel, "off">> = ["subtle", "strong"];
/** The share of the surface's own text contrast each level keeps over its ink. */
const KEEPS = { subtle: 0.88, strong: 0.78 } as const;

describe("the watermark setting", () => {
    it("is subtle unless set, and a value that is not a level is the default", () => {
        expect(DEFAULT_WATERMARK).toBe("subtle");
        expect(watermarkLevel(undefined)).toBe("subtle");
        for (const bad of ["", "loud", 5, null, {}]) expect(watermarkLevel(bad)).toBe("subtle");
        for (const level of ["off", "subtle", "strong"] as const) expect(watermarkLevel(level)).toBe(level);
    });

    it("starts at 5 and 10 percent, and is no ink at all when off", () => {
        expect(BASE_ALPHA).toEqual({ subtle: 0.05, strong: 0.1 });
        expect(watermarkAlpha("off", "#ff0000", "#222222")).toBe(0);
    });
});

describe("the ink over every theme's surface", () => {
    it("found each theme's surface and text colour", () => {
        expect(themes.length).toBeGreaterThanOrEqual(12);
        for (const t of themes) expect([t.id, t.surface, t.text], t.id).toSatisfy((v: string[]) => !!v[1] && !!v[2]);
    });

    for (const level of LEVELS) {
        it(`${level}: every palette slot lands in the band on every theme, with only its opacity nudged`, () => {
            const out: string[] = [];
            for (const t of themes) {
                for (const slot of PALETTE) {
                    const ink = slotRoleColor(slot, t.light, "identity");
                    const alpha = watermarkAlpha(level, ink, t.surface);
                    const step = inkStep(ink, t.surface, alpha);
                    const { min, max } = STEP_BAND[level];
                    if (step < min - 1e-4 || step > max + 1e-4) out.push(`${t.id}/${slot.id}: step ${step.toFixed(4)} at alpha ${alpha}`);
                    if (alpha < BASE_ALPHA[level] / NUDGE_LIMIT - 1e-3 || alpha > BASE_ALPHA[level] * NUDGE_LIMIT + 1e-3) out.push(`${t.id}/${slot.id}: alpha ${alpha} is past the nudge limit`);
                }
            }
            expect(out).toEqual([]);
        });

        it(`${level}: the pane's text stays readable over the inked pixels (never under AA, and most of what the surface gave it)`, () => {
            const out: string[] = [];
            for (const t of themes) {
                const before = contrastRatio(t.text, t.surface);
                for (const slot of PALETTE) {
                    const ink = slotRoleColor(slot, t.light, "identity");
                    const over = composite(ink, t.surface, watermarkAlpha(level, ink, t.surface));
                    const after = contrastRatio(t.text, over);
                    // Where a theme's own text is barely 7:1 (Solarized Light: 7.18), a tile cannot add to the pane's background
                    // without taking some of it; what is held is AA, and a share of the contrast: more of it for the quieter level.
                    if (after < 4.5 || after < before * KEEPS[level]) out.push(`${t.id}/${slot.id}: ${after.toFixed(2)}:1 over the ink, ${before.toFixed(2)}:1 on the surface`);
                }
            }
            expect(out).toEqual([]);
        });
    }

    it("strong is a stronger step than subtle for every colour and theme", () => {
        for (const t of themes) {
            for (const slot of PALETTE) {
                const ink = slotRoleColor(slot, t.light, "identity");
                const subtle = inkStep(ink, t.surface, watermarkAlpha("subtle", ink, t.surface));
                const strong = inkStep(ink, t.surface, watermarkAlpha("strong", ink, t.surface));
                expect(strong, `${t.id}/${slot.id}`).toBeGreaterThan(subtle);
            }
        }
    });

    it("a pane with no colour of its own draws in the muted ink, which is in the band on every theme", () => {
        for (const t of themes) {
            const ink = FALLBACK_INK[t.light ? "light" : "dark"];
            for (const level of LEVELS) {
                const step = inkStep(ink, t.surface, watermarkAlpha(level, ink, t.surface));
                expect(step, `${t.id} ${level}`).toBeGreaterThanOrEqual(STEP_BAND[level].min - 1e-4);
                expect(step, `${t.id} ${level}`).toBeLessThanOrEqual(STEP_BAND[level].max + 1e-4);
            }
        }
    });

    it("the reference surfaces, used when the real one cannot be read, are the default themes' own", () => {
        const dark = themes.find((t) => t.id === "default")!;
        const light = themes.find((t) => t.id === "light")!;
        expect(REFERENCE_SURFACE.dark).toBe(dark.surface);
        expect(REFERENCE_SURFACE.light).toBe(light.surface);
    });
});

describe("rgbToHex", () => {
    it("reads a drawn surface, with or without alpha", () => {
        expect(rgbToHex("rgba(34, 34, 34, 1)")).toBe("#222222");
        expect(rgbToHex("rgb(246 246 247)")).toBe("#f6f6f7");
        expect(rgbToHex("rgba(10,12,22,0.5)")).toBe("#0a0c16");
        expect(rgbToHex("#1A1A1A")).toBe("#1a1a1a");
        expect(rgbToHex(" #fff ")).toBe("#ffffff");
        expect(rgbToHex("#12345")).toBeUndefined();
        expect(rgbToHex("var(--x)")).toBeUndefined();
        expect(rgbToHex(undefined)).toBeUndefined();
    });
});
