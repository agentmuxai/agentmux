// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The Kanban's tinted heads and raised cards stay readable on every theme, with any of the eight stage colours on any
 * stage (a person can change them). Reads the shares from element/ui/_color-section.scss.
 */

import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";

import { bundledThemeIds, contrast, over, resolveTheme, type Rgb } from "@/app/element/ui/theme-test-utils";
import { LIGHT_THEME_IDS } from "@/app/menu/base-menus";

const scss = readFileSync(new URL("../element/ui/_color-section.scss", import.meta.url), "utf8");
const card = readFileSync(new URL("../view/kanban/kanban.scss", import.meta.url), "utf8");
const percent = (css: string, re: RegExp) => Number(css.match(re)?.[1]) / 100;
const dark = scss.slice(scss.indexOf("@mixin framed-shares"), scss.indexOf('[data-theme-polarity="light"] &'));
const light = scss.slice(scss.indexOf('[data-theme-polarity="light"] &'), scss.indexOf("@each $theme"));
const cardShare = percent(scss, /@mixin framed-card[^]*?background: color-mix\(in srgb, var\(--main-text-color\) ([\d.]+)%/);
const reasonShare = percent(card, /color-mix\(in srgb, var\(--kanban-stage-needs\) ([\d.]+)%, var\(--main-text-color\)\)/);
const epics = readFileSync(new URL("../view/kanban/kanban-epics.scss", import.meta.url), "utf8");
const epicShare = percent(epics, /color-mix\(in srgb, var\(--kanban-stage-needs\) ([\d.]+)%, var\(--main-text-color\)\)/);
const linkShare = percent(card, /color-mix\(in srgb, var\(--accent-color\) ([\d.]+)%, var\(--main-text-color\)\)/);

/** What `framed-shares` gives a theme: its head's share, and the strong head's. */
function shares(id: string): { head: number; strong: number } {
    const css = LIGHT_THEME_IDS.has(id) ? light : dark;
    const own = percent(scss, new RegExp(`"${id.replace("omarchy-", "")}": ([\\d.]+)%`));
    const cap = own || percent(css, /--section-head-cap: ([\d.]+)%/);
    const base = percent(css, /--section-head-share: min\(([\d.]+)%/);
    const under = percent(css, /calc\(var\(--section-head-cap\) - ([\d.]+)%\)/);
    return { head: Math.min(base, cap - under), strong: cap };
}

const STAGES = ["backlog", "research", "specd", "progress", "needs", "review", "merged", "released"];

function lowIn(id: string, run: (check: (what: string, color: Rgb, under: Rgb, min?: number) => void) => void) {
    const low: string[] = [];
    run((what, color, under, min = 4.5) => {
        const ratio = contrast(color, under);
        if (!(ratio >= min)) low.push(`${what} ${ratio.toFixed(2)}`);
    });
    return low;
}

describe("Kanban look", () => {
    for (const id of bundledThemeIds()) {
        const theme = resolveTheme(id);
        const text = theme.pick("main-text-color")!;
        const pane = theme.pick("main-bg-color")!;

        it(`reads a head on every stage colour on ${id}`, () => {
            const { head, strong } = shares(id);
            expect(head).toBeGreaterThan(0.2);
            const low = lowIn(id, (check) => {
                for (const stage of STAGES) {
                    const color = theme.pick(`kanban-stage-${stage}`)!;
                    check(`head on ${stage}`, text, over(color, pane, head));
                    check(`strong head on ${stage}`, text, over(color, pane, strong));
                }
            });
            expect(low).toEqual([]);
        });

        it(`reads a card's words on ${id}`, () => {
            const under = over(text, pane, cardShare);
            const low = lowIn(id, (check) => {
                check("title", text, under);
                check("note, number, age", theme.pick("secondary-text-color")!, under);
                check("question", over(theme.pick("kanban-stage-needs")!, text, reasonShare), under);
                check("an epic that waits on you", over(theme.pick("kanban-stage-needs")!, text, epicShare), under);
                check("link", over(theme.pick("accent-color")!, text, linkShare), under);
            });
            expect(low).toEqual([]);
        });
    }
});
