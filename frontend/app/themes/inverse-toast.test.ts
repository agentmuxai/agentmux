// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * A toast is the opposite of the theme (#49797): light on a dark theme, dark on a light one, so it is never the same
 * colour as the page behind it. Its surface and its text are the theme's own tokens swapped (`--inverse-bg-color`,
 * `--inverse-text-color`), and the colours inside it are those tokens pulled a fifth back toward the theme's, so a
 * link, a status title or icon and a line-style button's label still read on the inverted surface. This measures the
 * pair and every content token on every bundled theme — light, dark and the extremes (White, Matte Black,
 * Vantablack) — and, because a toast about a pane with a backdrop gets that pane's inversion, on the built-in
 * backdrops too (whose ink is derived at run time, not held in the theme files).
 *
 * The same three things the toast stylesheet has to keep for any of this to hold: the pair is used for the card, the
 * content tokens are re-pointed for its content, and the line buttons keep no tint (a wash of the label's own colour
 * pulls the button's surface toward the label, spending the contrast the inversion bought).
 */

import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
import { deriveBuiltin } from "@/app/backdrop/builtins";
import type { DerivedBackdrop } from "@/app/backdrop/ink";
import { bundledThemeIds, contrast, luminance, over, resolveTheme, type Rgb } from "@/app/element/ui/theme-test-utils";

const read = (rel: string) => readFileSync(new URL(rel, import.meta.url), "utf8");

/** The WCAG floor for normal text: every token here is drawn as text (a title, a label, a link) or as an icon. */
const AA = 4.5;
/** How much of the theme's colour a content token keeps; the rest is the toast's own text colour (theme.scss). */
const KEEP = 0.2;
/** How much of the toast's text colour a hovered toast puts over its surface (notificationitem.scss). */
const HOVER = 0.04;

const CONTENT = [
    "secondary-text-color",
    "link-color",
    "accent-color",
    "accent-fg-color",
    "success-text-color",
    "warning-text-color",
    "error-text-color",
    "error-color",
] as const;

const themes = bundledThemeIds();

/** A content token's painted colour: the theme's colour `KEEP` over the toast's text colour, as theme.scss mixes it. */
const contentOn = (theme: { pick: (name: string, depth?: number) => Rgb | null }, name: string, ink: Rgb): Rgb =>
    over(theme.pick(name)!, ink, KEEP);

describe("the toast's inverted surface, on every bundled theme", () => {
    for (const id of themes) {
        const theme = resolveTheme(id);
        const surface = theme.pick("inverse-bg-color");
        const ink = theme.pick("inverse-text-color");
        const page = theme.pick("main-bg-color");
        const name = (what: string) => `${id}: ${what}`;

        it(name("has an inverted pair that is the opposite of its page"), () => {
            expect(surface && ink && page, "the tokens resolve").toBeTruthy();
            const [toast, background] = [luminance(surface!), luminance(page!)];
            // Light theme: the toast is darker than its page. Dark theme: lighter. Either way it stands off it.
            if (theme.light) expect(toast, "a light theme's toast is dark").toBeLessThan(background);
            else expect(toast, "a dark theme's toast is light").toBeGreaterThan(background);
            expect(contrast(surface!, page!), "the toast is not the page").toBeGreaterThanOrEqual(AA);
        });

        it(name("writes on it at AA"), () => {
            expect(contrast(ink!, surface!)).toBeGreaterThanOrEqual(AA);
            // The hovered card's surface is a step of its own text colour over that surface, which costs a little contrast.
            expect(contrast(ink!, over(ink!, surface!, HOVER)), "and hovered").toBeGreaterThanOrEqual(AA);
        });

        for (const token of CONTENT) {
            it(name(`${token} reads on it at AA, and on the hovered card`), () => {
                const colour = contentOn(theme, token, ink!);
                expect(contrast(colour, surface!)).toBeGreaterThanOrEqual(AA);
                expect(contrast(colour, over(ink!, surface!, HOVER))).toBeGreaterThanOrEqual(AA);
            });
        }
    }

    it("measures every bundled theme", () => {
        expect(themes.length).toBeGreaterThanOrEqual(24);
    });
});

describe("the toast's content on a pane's own inversion", () => {
    const backdrops: Array<[string, DerivedBackdrop | undefined]> = [];
    for (const scheme of ["dark", "light"] as const) {
        for (const id of ["black", "white", "rose", "teal", "blue", "yellow"]) {
            backdrops.push([`${id} under a ${scheme} app theme`, deriveBuiltin(id, scheme)]);
        }
    }

    for (const [where, backdrop] of backdrops) {
        it(`reads on ${where}`, () => {
            expect(backdrop, "the built-in's ink is derived").toBeTruthy();
            const { surfaces, ink } = backdrop!;
            const surface: Rgb = parse(ink.text);
            const text: Rgb = parse(surfaces.overlay);
            const hovered = over(text, surface, HOVER);
            expect(contrast(text, surface), "the pair is the pane's, inverted").toBeGreaterThanOrEqual(AA);
            expect(contrast(text, hovered), "and hovered").toBeGreaterThanOrEqual(AA);
            for (const [token, colour] of [
                ["secondary", ink.muted],
                ["link", ink.accent],
                ["accent", ink.accent],
                ["success", ink.success],
                ["warning", ink.warning],
                ["error", ink.error],
            ] as const) {
                expect(contrast(over(parse(colour), text, KEEP), surface), `${token} reads`).toBeGreaterThanOrEqual(AA);
                expect(contrast(over(parse(colour), text, KEEP), hovered), `${token} reads hovered`).toBeGreaterThanOrEqual(AA);
            }
        });
    }
});

describe("the toast stylesheet uses the pair", () => {
    const scss = read("../notification/notificationitem.scss");
    const stack = read("../notification/notificationbubbles.scss");

    it("paints the card and the stack's row on the inverted surface", () => {
        expect(scss).toContain("background: var(--inverse-bg-color)");
        expect(scss).toContain("color: var(--inverse-text-color)");
        expect(stack).toContain("background: var(--inverse-bg-color)");
        expect(stack).toContain("color: var(--inverse-text-color)");
    });

    it("re-points the content tokens for the card's content", () => {
        for (const [token, inverse] of [
            ["main-text-color", "text-color"],
            ["secondary-text-color", "secondary-text-color"],
            ["link-color", "link-color"],
            ["success-text-color", "success-text-color"],
            ["warning-text-color", "warning-text-color"],
            ["error-text-color", "error-text-color"],
            ["error-color", "error-color"],
            ["accent-color", "accent-color"],
            ["accent-fg-color", "accent-fg-color"],
        ]) {
            expect(scss).toContain(`--${token}: var(--inverse-${inverse})`);
        }
    });

    it("draws the line buttons' lines from the inverse colours, so a button reads as a button on the card", () => {
        // The rest lines are :root tokens built from the theme's colours: re-pointing the colour alone leaves them faint.
        expect(scss).toContain("--ui-line-accent: color-mix(in srgb, var(--inverse-accent-color) 55%, transparent)");
        expect(scss).toContain("--ui-line-danger: color-mix(in srgb, var(--inverse-error-color) 60%, transparent)");
        expect(scss).toContain("--border-color: color-mix(in srgb, var(--inverse-text-color) 35%, transparent)");
        expect(stack).toContain("--border-color: color-mix(in srgb, var(--inverse-text-color) 35%, transparent)");
        expect(stack).toContain("--accent-line: color-mix(in srgb, var(--inverse-accent-color) 55%, transparent)");
    });

    it("keeps the line buttons' tint off the inverted surface", () => {
        expect(scss).toContain("--ui-tint-rest: 0%;");
        expect(scss).toContain("--ui-tint-hover: 0%;");
        expect(stack).toContain("--ui-tint-rest: 0%;");
        expect(stack).toContain("--ui-tint-hover: 0%;");
    });
});

/** `#rrggbb` of an ink colour (the ink derivation's form), as the theme tests' RGB. */
function parse(hex: string): Rgb {
    return [1, 3, 5].map((i) => parseInt(hex.slice(i, i + 2), 16)) as Rgb;
}
