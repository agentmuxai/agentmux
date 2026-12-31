// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * A tool row's coloured words read at 4.5:1 or more over its backdrop on every theme. Some colours don't as they are,
 * so the row mixes them toward the text colour by shares set in _document-nodes.scss; this reads those shares.
 */
import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import * as sass from "sass";
import { describe, expect, it } from "vitest";
import { LIGHT_THEME_IDS } from "@/app/menu/base-menus";
import { bundledThemeIds, contrast, over, resolveTheme, type Rgb } from "@/app/element/ui/theme-test-utils";

const file = new URL("../view/agent/styles/_document-nodes.scss", import.meta.url);
const scss = readFileSync(file, "utf8");
const percent = (re: RegExp) => Number(scss.match(re)?.[1]) / 100;
// At rest and under the pointer.
const shades = [percent(/\$tool-backdrop-share:\s*([\d.]+)%/), percent(/\$tool-backdrop-hover-share:\s*([\d.]+)%/)];
const share = (rule: string, name: string) => percent(new RegExp(`${rule} \\{[^}]*--${name}:\\s*([\\d.]+)%`));
const BASE = "\\n    \\.agent-tool-block";
const LIGHT = '\\[data-theme-polarity="light"\\] & \\.agent-tool-block';
function shares(theme: string) {
    const rule = LIGHT_THEME_IDS.has(theme) ? LIGHT : BASE;
    const own = percent(new RegExp(`"${theme.replace("omarchy-", "")}": ([\\d.]+)%`));
    return { hue: own || share(rule, "tool-hue-share"), mark: share(rule, "tool-mark-share") };
}

const HUES = ["term-bright-green", "accent-color", "warning-color", "term-bright-cyan", "term-bright-magenta"];
const MARKS = ["success-text-color", "error-text-color", "warning-text-color", "link-color"];

describe("tool rows", () => {
    // The theme is named on <html>: a rule that puts it under the agent view matches nothing.
    it("puts the light theme condition above the agent view", () => {
        const css = sass.compile(fileURLToPath(file), { loadPaths: [fileURLToPath(new URL("../..", import.meta.url))] }).css;
        const rules = css.split("\n").filter((line) => line.includes("data-theme"));
        expect(rules.length).toBeGreaterThan(0);
        expect(rules.filter((line) => !line.startsWith("[data-theme"))).toEqual([]);
    });

    for (const id of bundledThemeIds()) {
        it(`keeps names and marks readable on ${id}`, () => {
            const theme = resolveTheme(id);
            const text = theme.pick("main-text-color")!;
            const pane = theme.pick("main-bg-color")!;
            const { hue, mark } = shares(id);
            const low: string[] = [];
            const check = (what: string, name: string, share: number, under: Rgb) => {
                const ratio = contrast(over(theme.pick(name)!, text, share), under);
                if (!(ratio >= 4.5)) low.push(`${what} ${name} ${ratio.toFixed(2)}`);
            };
            for (const shade of shades) {
                const row = over(text, pane, shade);
                for (const name of HUES) check("row", name, hue, row);
                for (const name of MARKS) check("row", name, mark, row);
                check("row", "secondary-text-color", 1, row);
            }
            // Each tint of its own lies over the pane colour.
            for (const state of ["success", "error", "warning"]) {
                check("pill", `${state}-text-color`, mark, theme.washOf(`${state}-bg`, pane));
            }
            for (const name of ["term-bright-cyan", "term-bright-magenta"]) {
                check("pill", name, hue, over(theme.pick(name)!, pane, 0.12));
            }
            check("live line", "accent-color", hue, theme.washOf("accent-bg-subtle", pane));
            const card = over(theme.pick("term-bright-magenta")!, pane, 0.14);
            check("card", "accent-color", hue, card);
            check("card", "success-text-color", mark, card);
            check("card", "warning-text-color", mark, card);
            check("card", "secondary-text-color", 1, card);
            expect(low).toEqual([]);
        });
    }
});
