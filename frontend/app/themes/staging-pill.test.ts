// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The status bar's Cloud pill while the gateway is not production is a bright yellow fill with dark words
 * (`--staging-pill-bg`, `--staging-pill-text`, theme.scss). The words read at 4.5:1 or better on every theme, and no theme
 * mutes the fill to something that is no longer a bright yellow. Read from the theme files, so a later tweak can't drop one.
 */

import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
import { bundledThemeIds, paletteBlock } from "@/app/element/ui/theme-test-utils";

type Rgb = [number, number, number];

const read = (rel: string) => readFileSync(new URL(rel, import.meta.url), "utf8");

function parse(value: string | undefined): Rgb | null {
    const h = value?.match(/#([0-9a-f]{3}|[0-9a-f]{6})\b/i);
    if (!h) return null;
    const hex = h[1].length === 3 ? [...h[1]].map((c) => c + c).join("") : h[1];
    return [0, 2, 4].map((i) => parseInt(hex.slice(i, i + 2), 16)) as Rgb;
}

function luminance([r, g, b]: Rgb): number {
    const ch = (c: number) => {
        const s = c / 255;
        return s <= 0.03928 ? s / 12.92 : ((s + 0.055) / 1.055) ** 2.4;
    };
    return 0.2126 * ch(r) + 0.7152 * ch(g) + 0.0722 * ch(b);
}

function contrast(a: Rgb, b: Rgb): number {
    const [hi, lo] = [luminance(a), luminance(b)].sort((x, y) => y - x);
    return (hi + 0.05) / (lo + 0.05);
}

const token = (scss: string, name: string) => scss.match(new RegExp(`--${name}:\s*([^;]+);`))?.[1];

const base = read("../theme.scss");

describe("the Cloud pill of a gateway that is not production", () => {
    it("is defined once, in the base theme", () => {
        expect(parse(token(base, "staging-pill-bg"))).toBeTruthy();
        expect(parse(token(base, "staging-pill-text"))).toBeTruthy();
    });

    for (const id of bundledThemeIds()) {
        it(`is bright yellow with words at 4.5:1 on ${id}`, () => {
            const own = paletteBlock(id);
            const pick = (name: string) => parse(token(own, name)) ?? parse(token(base, name));
            const [fill, words] = [pick("staging-pill-bg"), pick("staging-pill-text")];
            expect(fill && words, "the fill and the words resolve").toBeTruthy();
            expect(contrast(words!, fill!)).toBeGreaterThanOrEqual(4.5);
            const [r, g, b] = fill!;
            expect(r > 200 && g > 180 && b < 80, "still a bright yellow").toBe(true);
        });
    }
});
