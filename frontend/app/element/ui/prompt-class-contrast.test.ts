// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Every prompt class reads in every bundled theme (spec §2, "Accessibility"). The frame's surface is `--modal-bg-color`; the
 * header's tint is the class colour at PROMPT_FILL_PCT over it. WCAG AA: 4.5:1 for the label (the main text colour) on the
 * header's tint, and 3:1 for the bar (the class's edge token) against the surface, and for the icon (the edge token mixed
 * PROMPT_ICON_PCT into the text colour) against the tint and the surface. One
 * run names every pair that falls short, per theme. The frame's scss is pinned to the numbers measured here.
 */

import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
import { PROMPT_CLASS_LOOK, PROMPT_CLASSES, PROMPT_FILL_PCT, PROMPT_ICON_PCT } from "./prompt-class";
import { bundledThemeIds, contrast, over, resolveTheme } from "./theme-test-utils";

const TEXT_AA = 4.5;
const GRAPHIC_AA = 3;

const scss = readFileSync(new URL("./prompt-frame.scss", import.meta.url), "utf8");

describe("prompt-frame.scss paints the numbers the contrast test measures", () => {
    it("the surface is the modal colour and the tint is the class colour at the stated share", () => {
        expect(scss).toContain("--prompt-surface: var(--modal-bg-color)");
        expect(scss).toContain(`color-mix(in srgb, var(--prompt-edge) ${PROMPT_FILL_PCT}%, var(--prompt-surface))`);
        expect(scss).toContain(`color-mix(in srgb, var(--prompt-edge) ${PROMPT_ICON_PCT}%, var(--main-text-color))`);
        expect(scss).toMatch(/border-left:\s*4px solid var\(--prompt-edge\)/);
    });

    it("each class paints its edge token", () => {
        for (const cls of PROMPT_CLASSES) {
            const block = scss.match(new RegExp(`data-prompt-class="${cls}"\\]\\s*\\{([^}]*)\\}`))?.[1] ?? "";
            expect(block, cls).toContain(`--prompt-edge: var(--${PROMPT_CLASS_LOOK[cls].edge})`);
        }
    });
});

describe("prompt class colours", () => {
    for (const id of ["default", ...bundledThemeIds()]) {
        it(`read in ${id}`, () => {
            const theme = resolveTheme(id);
            const surface = theme.pick("modal-bg-color");
            const text = theme.pick("main-text-color");
            expect(surface && text, "the theme's surface and text resolve").toBeTruthy();

            const short: string[] = [];
            const check = (what: string, ratio: number, bar: number) => {
                if (ratio < bar) short.push(`${what}: ${ratio.toFixed(2)} < ${bar}`);
            };
            for (const cls of PROMPT_CLASSES) {
                const edge = theme.pick(PROMPT_CLASS_LOOK[cls].edge);
                expect(edge, `--${PROMPT_CLASS_LOOK[cls].edge} in ${id}`).toBeTruthy();
                const tint = over(edge!, surface!, PROMPT_FILL_PCT / 100);
                check(`${cls} label on its header`, contrast(text!, tint), TEXT_AA);
                check(`${cls} bar and icon on the surface`, contrast(edge!, surface!), GRAPHIC_AA);
                const icon = over(edge!, text!, PROMPT_ICON_PCT / 100);
                check(`${cls} icon on its header`, contrast(icon, tint), GRAPHIC_AA);
                check(`${cls} icon on the surface`, contrast(icon, surface!), GRAPHIC_AA);
            }
            expect(short, `prompt class colours below the bar in ${id}`).toEqual([]);
        });
    }
});
