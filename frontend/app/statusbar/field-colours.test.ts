// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The status bar's field colours (_field-colours.scss), on every theme: readable on the bar, no hue that looks like
 * the warning or error colour, units dimmer than numbers, and no two neighbouring fields in one colour.
 */

import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
import { bundledThemeIds, resolveTheme } from "@/app/element/ui/theme-test-utils";

type Rgb = [number, number, number];

const scss = readFileSync(new URL("./_field-colours.scss", import.meta.url), "utf8").replace(/\/\/.*$/gm, "");

const linear = (v: number) => (v / 255 <= 0.04045 ? v / 255 / 12.92 : ((v / 255 + 0.055) / 1.055) ** 2.4);
const luminance = ([r, g, b]: Rgb) => 0.2126 * linear(r) + 0.7152 * linear(g) + 0.0722 * linear(b);
const contrast = (a: Rgb, b: Rgb) => (Math.max(luminance(a), luminance(b)) + 0.05) / (Math.min(luminance(a), luminance(b)) + 0.05);

/** OKLab: distance there is close to how different two colours look. */
function oklab([r, g, b]: Rgb): number[] {
    const [R, G, B] = [linear(r), linear(g), linear(b)];
    const l = Math.cbrt(0.4122214708 * R + 0.5363325363 * G + 0.0514459929 * B);
    const m = Math.cbrt(0.2119034982 * R + 0.6806995451 * G + 0.1073969566 * B);
    const s = Math.cbrt(0.0883024619 * R + 0.2817188376 * G + 0.6299787005 * B);
    return [
        0.2104542553 * l + 0.793617785 * m - 0.0040720468 * s,
        1.9779984951 * l - 2.428592205 * m + 0.4505937099 * s,
        0.0259040371 * l + 0.7827717662 * m - 0.808675766 * s,
    ];
}
const apart = (a: Rgb, b: Rgb) => Math.hypot(...oklab(a).map((v, i) => v - oklab(b)[i])) * 100;

/** The `--sb-*` values that apply on theme `id`: the default block, then any block that names the theme. */
function barTokens(id: string): Record<string, string> {
    const out: Record<string, string> = {};
    for (const [, selector, body] of scss.matchAll(/([^{}]+)\{([^{}]*--sb-(?:a|b|c|unit):[^{}]*)\}/g)) {
        if (selector.includes("data-theme") && !selector.includes(`"${id}"`)) continue;
        for (const [, name, value] of body.matchAll(/--(sb-[a-z]+):\s*([^;]+);/g)) out[name] = value.trim();
    }
    return out;
}

/** Which of the three hues a field takes, as the style sheet says. */
function hueOf(field: string): string {
    for (const [, list, hue] of scss.matchAll(/&:is\(([^)]*)\)\s*\{\s*--sb-hue:\s*var\(--(sb-[abc])\)/g)) {
        if (list.includes(`"${field}"`)) return hue;
    }
    return "sb-b";
}

describe.each(bundledThemeIds())("the status bar's field colours on %s", (id) => {
    const theme = resolveTheme(id);
    const bar = theme.washOf("status-bar-bg", theme.pick("main-bg-color")!);
    const tokens = barTokens(id);
    const colour = (value: string): Rgb => {
        const name = value.match(/^var\(--([\w-]+)\)$/);
        if (name) return theme.pick(name[1])!;
        const mix = value.match(/^color-mix\(in srgb, var\(--([\w-]+)\) (\d+)%, var\(--([\w-]+)\)\)$/);
        expect(mix, `a value this test can read: ${value}`).not.toBeNull();
        const [a, b] = [theme.pick(mix![1])!, theme.pick(mix![3])!];
        const share = Number(mix![2]) / 100;
        return a.map((v, i) => v * share + b[i] * (1 - share)) as Rgb;
    };
    const hues = ["sb-a", "sb-b", "sb-c"].map((n) => colour(tokens[n]));
    const unit = colour(tokens["sb-unit"]);
    const number = theme.pick("main-text-color")!;

    it("can be read on the bar", () => {
        for (const [i, c] of [...hues, unit, number].entries()) expect(contrast(c, bar), ["hue a", "hue b", "hue c", "unit", "number"][i]).toBeGreaterThanOrEqual(4.5);
    });

    it("has no hue that looks like a warning or an error", () => {
        for (const kind of ["warning", "error"]) {
            const status = theme.pick(`${kind}-text-color`)!;
            for (const [i, hue] of hues.entries()) expect(apart(hue, status), `hue ${"abc"[i]} against ${kind}`).toBeGreaterThanOrEqual(10.5);
        }
    });

    it("gives a warned or critical readout text at least as strong as a healthy number's", () => {
        const text = colour(scss.match(/\.sb > span \{\s*color: ([^;]+);/)![1]);
        expect(contrast(text, bar)).toBeGreaterThanOrEqual(contrast(number, bar));
        const [warned, critical] = [...scss.matchAll(/\$wash: color-mix\(in srgb, currentColor (\d+)%/g)].map((m) => Number(m[1]) / 100);
        const wash = (kind: string, share: number) => theme.pick(`${kind}-text-color`)!.map((v, i) => v * share + bar[i] * (1 - share)) as Rgb;
        for (const [kind, share] of [["warning", warned], ["error", critical]] as const) {
            expect(contrast(text, wash(kind, share)), `${kind} text on its wash`).toBeGreaterThanOrEqual(4.5);
        }
        // The critical ring is the error colour at full strength.
        expect(apart(theme.pick("error-text-color")!, bar)).toBeGreaterThanOrEqual(apart(wash("warning", warned), bar));
    });

    it("keeps the three hues apart, and units dimmer than numbers", () => {
        for (const [a, b] of [[0, 1], [0, 2], [1, 2]]) expect(apart(hues[a], hues[b]), `hues ${"abc"[a]} and ${"abc"[b]}`).toBeGreaterThanOrEqual(10);
        expect(contrast(number, bar) / contrast(unit, bar)).toBeGreaterThanOrEqual(1.25);
    });
});

describe("neighbouring fields of the status bar", () => {
    // The bar's order; a machine with no GPU or no page file leaves that one out.
    it.each([
        ["all", ["cpu", "gpu", "mem", "pf", "free", "net", "io", "gfx"]],
        ["no GPU", ["cpu", "mem", "pf", "free", "net", "io", "gfx"]],
        ["no page file", ["cpu", "gpu", "mem", "free", "net", "io", "gfx"]],
        ["the right side", ["history", "tokens", "host", "version"]],
    ])("never share a hue (%s)", (_what, order) => {
        for (let i = 1; i < order.length; i++) expect(hueOf(order[i]), `${order[i - 1]} and ${order[i]}`).not.toBe(hueOf(order[i - 1]));
    });
});
