// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The Atlas's strips, cards and lines stay readable on every theme, with each colour a computer can have. Reads the
 * shares from element/ui/_color-section.scss and view/atlas/atlas-frames.scss.
 */

import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
import { bundledThemeIds, contrast, over, resolveTheme, type Rgb } from "@/app/element/ui/theme-test-utils";
import { LIGHT_THEME_IDS } from "@/app/menu/base-menus";

const shared = readFileSync(new URL("../element/ui/_color-section.scss", import.meta.url), "utf8");
const atlas = readFileSync(new URL("../view/atlas/atlas-frames.scss", import.meta.url), "utf8");
const percent = (css: string, re: RegExp) => {
    const found = css.match(re)?.[1];
    if (!found) throw new Error(`no share for ${re}`);
    return Number(found) / 100;
};
const lightAt = shared.indexOf('[data-theme-polarity="light"] &');
const polarity = { dark: shared.slice(shared.indexOf("@mixin framed-shares"), lightAt), light: shared.slice(lightAt, shared.indexOf("@each $theme")) };
const cardShare = percent(shared, /@mixin framed-card[^]*?background: color-mix\(in srgb, var\(--main-text-color\) ([\d.]+)%/);
const leadHead = percent(atlas, /--section-head-share: ([\d.]+)%/);
const needsWash = { dark: percent(atlas, /--atlas-needs-wash: ([\d.]+)%/), light: percent(atlas, /polarity="light"\] \.atlas \{\s*--atlas-needs-wash: ([\d.]+)%/) };
/** How much of `color` is left where the style `what` mixes it with the text's. */
const toText = (what: string, color: string) => percent(atlas, new RegExp(`${what}: color-mix\\(in srgb, var\\(--${color}\\) ([\\d.]+)%, var\\(--main-text-color\\)\\)`));
const needsWord = toText("--atlas-state-word", "atlas-needs");
const stuckWord = toText("--atlas-state-word", "atlas-stuck");
const needsPlate = toText("background", "atlas-needs");
const linkShare = toText("--atlas-link", "accent-color");

/** The share of a computer's colour in its strip on theme `id`. */
function headShare(id: string): number {
    const css = polarity[LIGHT_THEME_IDS.has(id) ? "light" : "dark"];
    const own = shared.match(new RegExp(`"${id.replace("omarchy-", "")}": ([\\d.]+)%`))?.[1];
    const cap = own ? Number(own) / 100 : percent(css, /--section-head-cap: ([\d.]+)%/);
    return Math.min(percent(css, /--section-head-share: min\(([\d.]+)%/), cap - percent(css, /calc\(var\(--section-head-cap\) - ([\d.]+)%\)/));
}

describe("Atlas look", () => {
    for (const id of bundledThemeIds()) {
        it(`reads on ${id}`, () => {
            const theme = resolveTheme(id);
            const light = LIGHT_THEME_IDS.has(id);
            const pick = (name: string): Rgb => theme.pick(name)!;
            const [text, muted, pane, accent] = ["main-text-color", "secondary-text-color", "main-bg-color", "accent-color"].map(pick);
            const [works, idles, stuck, needs] = ["error-text-color", "success-text-color", "warning-text-color", "attention-color"].map(pick);
            const low: string[] = [];
            const check = (what: string, color: Rgb, under: Rgb, min = 4.5) => {
                const ratio = contrast(color, under);
                if (!(ratio >= min)) low.push(`${what} ${ratio.toFixed(2)}`);
            };

            // The third is mixed in OKLCH in the app; any mix of the two lies between them, so both ends stand for it.
            const hosts = { magenta: pick("term-magenta"), cyan: pick("term-cyan"), blue: pick("term-blue") };
            for (const [name, host] of Object.entries(hosts)) check(`strip of ${name}`, text, over(host, pane, headShare(id)));
            check("strip of a lead", text, over(muted, pane, leadHead));

            const card = over(text, pane, cardShare);
            const asks = over(needs, pane, needsWash[light ? "light" : "dark"]);
            check("name", text, card);
            check("area, lead, elsewhere, working", muted, card);
            check("name on a card that needs the person", text, asks);
            check("the other words on it", muted, asks);
            check("needs you", over(needs, text, needsWord), asks);
            check("no quota", over(stuck, text, stuckWord), card);
            check("count on the plate that needs the person", pane, over(needs, text, needsPlate));

            // Shapes and lines.
            for (const [what, mark] of Object.entries({ works, idles, stuck })) {
                check(`mark: ${what}`, mark, card, 3);
                check(`mark on a plate: ${what}`, mark, pane, 3);
            }
            check("mark: needs", needs, asks, 3);
            const link = over(accent, text, linkShare);
            check("a link", link, pane, 3);
            for (const [name, host] of Object.entries(hosts)) check(`a link over the wash of ${name}`, link, over(host, pane, 0.05), 3);
            expect(low).toEqual([]);
        });
    }
});
