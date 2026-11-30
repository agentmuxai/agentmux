// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * How strong the agent pane's watermark is: the setting's three levels, the ink's opacity for each, and the check that the
 * ink really shows at that opacity, but not more. The opacities are checked, not trusted: `watermark-tone.test.ts` composites
 * the ink over every theme's surface for every palette slot and requires the step in lightness to stay inside `STEP_BAND`.
 * docs/specs/SPEC_AGENT_PANE_WATERMARK_2026_11_30.md §4.
 */

import { contrastRatio } from "@/app/block/pane-color-scheme";

export type WatermarkLevel = "off" | "subtle" | "strong";
export const WATERMARK_LEVELS: readonly WatermarkLevel[] = ["off", "subtle", "strong"];
export const WATERMARK_KEY = "agent:watermark";
/** The default: there without being asked; `off` is one setting away. */
export const DEFAULT_WATERMARK: WatermarkLevel = "subtle";

/** A stored value as a level: anything else is the default, so a typo in settings.json never turns the watermark into something odd. */
export function watermarkLevel(value: unknown): WatermarkLevel {
    return value === "off" || value === "subtle" || value === "strong" ? value : DEFAULT_WATERMARK;
}

/** The ink's opacity at each level, before the nudge. */
export const BASE_ALPHA: Record<Exclude<WatermarkLevel, "off">, number> = { subtle: 0.05, strong: 0.1 };

/**
 * The step (`inkStep`: the inked pixel's contrast ratio to the surface, less one) that each level must land in:
 * visible at a glance, never more than a quiet tint. The test holds every palette slot on every theme to it.
 */
export const STEP_BAND: Record<Exclude<WatermarkLevel, "off">, { min: number; max: number }> = {
    subtle: { min: 0.055, max: 0.12 },
    strong: { min: 0.13, max: 0.26 },
};

/** The most the opacity is changed from its base, either way, to bring the step into the band. A colour is never changed, only its opacity. */
export const NUDGE_LIMIT = 4;

/** The ink of a pane with no colour of its own: the muted text colour, by theme kind, so the name still shows. */
// colour: fixed (the tile is an SVG image: it cannot read a theme token)
export const FALLBACK_INK = { dark: "#a3a3a3", light: "#5b6270" } as const;

/** The pane surface to set the opacity against when the real one cannot be read: the default dark and light themes' `--main-bg-color`. */
// colour: fixed (the default themes' surfaces, read from the theme files by the test)
export const REFERENCE_SURFACE = { dark: "#222222", light: "#f6f6f7" } as const;

/** A computed `rgb(...)` or `rgba(...)` colour, or a `#rrggbb` or `#rgb` one, as `#rrggbb`; undefined for anything else (alpha is ignored). */
export function rgbToHex(value: string | undefined): string | undefined {
    const v = value?.trim();
    const hex = v?.match(/^#([0-9a-f]{3}|[0-9a-f]{6})$/i);
    if (hex) return `#${(hex[1].length === 3 ? [...hex[1]].map((c) => c + c).join("") : hex[1]).toLowerCase()}`;
    const m = v?.match(/rgba?\(\s*(\d+)[\s,]+(\d+)[\s,]+(\d+)/);
    return m ? `#${[m[1], m[2], m[3]].map((x) => Math.min(255, Number(x)).toString(16).padStart(2, "0")).join("")}` : undefined;
}

const clamp01 = (x: number) => Math.min(1, Math.max(0, x));

function hexChannels(hex: string): [number, number, number] | undefined {
    const m = /^#([0-9a-f]{6})$/i.exec(hex.trim());
    if (!m) return undefined;
    const n = parseInt(m[1], 16);
    return [(n >> 16) & 255, (n >> 8) & 255, n & 255];
}

/** `ink` laid over `surface` at `alpha`, as `#rrggbb` (what a fully inked pixel of the tile looks like). */
export function composite(ink: string, surface: string, alpha: number): string {
    const a = hexChannels(ink);
    const b = hexChannels(surface);
    if (!a || !b) return surface;
    const mix = (i: number) => Math.round(b[i] * (1 - alpha) + a[i] * alpha);
    return `#${[0, 1, 2].map((i) => mix(i).toString(16).padStart(2, "0")).join("")}`;
}

/**
 * How far the ink shows against `surface` at `alpha`: the WCAG contrast ratio of an inked pixel to the surface, less one (0 is
 * invisible). The ratio's own offset stands for the glare of a real screen, so a step on near-black, where a few levels of an
 * 8-bit channel look like nothing, counts for what it is worth to an eye, which a plain lightness difference does not.
 */
export function inkStep(ink: string, surface: string, alpha: number): number {
    return contrastRatio(composite(ink, surface, alpha), surface) - 1;
}

/**
 * The opacity to draw `ink` at for a level over a pane `surface` (`#rrggbb`): the level's base, nudged by whatever brings the
 * step into its band (a dim colour a little stronger, a loud one a little quieter), within `NUDGE_LIMIT`. 0 for `off`.
 */
export function watermarkAlpha(level: WatermarkLevel, ink: string, surface: string): number {
    if (level === "off") return 0;
    const base = BASE_ALPHA[level];
    const band = STEP_BAND[level];
    const step = inkStep(ink, surface, base);
    if (step >= band.min && step <= band.max) return base;
    // Outside the band: the opacity that puts the step just inside the nearer edge. The step only grows with the opacity, so the
    // search is a bisection, and it stays within the nudge limit either way.
    const target = step < band.min ? band.min * 1.05 : band.max * 0.95;
    let lo = base / NUDGE_LIMIT;
    let hi = Math.min(1, base * NUDGE_LIMIT);
    for (let i = 0; i < 24; i++) {
        const mid = (lo + hi) / 2;
        if (inkStep(ink, surface, mid) < target) lo = mid;
        else hi = mid;
    }
    // Whole thousandths (the opacity is a short number in the tile), then whatever a rounding or an 8-bit channel took off the margin.
    let alpha = Math.round(clamp01((lo + hi) / 2) * 1000) / 1000;
    const limits = [base / NUDGE_LIMIT, Math.min(1, base * NUDGE_LIMIT)];
    for (let i = 0; i < 40; i++) {
        const now = inkStep(ink, surface, alpha);
        if (now >= band.min && now <= band.max) break;
        const next = Math.round((alpha + (now < band.min ? 0.001 : -0.001)) * 1000) / 1000;
        if (next < limits[0] - 1e-9 || next > limits[1] + 1e-9) break;
        alpha = next;
    }
    return alpha;
}
