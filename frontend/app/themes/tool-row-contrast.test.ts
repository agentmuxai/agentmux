// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * A tool row's coloured words read at 4.5:1 or more over its backdrop on every light theme. The hues are too pale there
 * as they are, so the row darkens them by shares set in _document-nodes.scss; this reads those shares.
 */
import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import * as sass from "sass";
import { describe, expect, it } from "vitest";
import { LIGHT_THEME_IDS } from "@/app/menu/base-menus";
import { contrast, over, resolveTheme } from "@/app/element/ui/theme-test-utils";

const file = new URL("../view/agent/styles/_document-nodes.scss", import.meta.url);
const scss = readFileSync(file, "utf8");
const percent = (re: RegExp) => Number(scss.match(re)?.[1]) / 100;
const backdrop = percent(/\$tool-backdrop-share:\s*([\d.]+)%/);
const markShare = percent(/--tool-mark-share:\s*([\d.]+)%/);
const hueShare = (theme: string) =>
    percent(new RegExp(`\\[data-theme="${theme}"\\] & \\.agent-tool-block \\{\\s*--tool-hue-share:\\s*([\\d.]+)%`)) ||
    percent(/--tool-hue-share:\s*([\d.]+)%/);

const HUES = ["term-bright-green", "accent-color", "warning-color", "term-bright-cyan", "term-bright-magenta"];
const MARKS = ["success-text-color", "error-text-color", "warning-text-color", "link-color"];

describe("tool rows on light themes", () => {
    // The theme is named on <html>: a rule that puts it under the agent view matches nothing.
    it("puts the light theme condition above the agent view", () => {
        const css = sass.compile(fileURLToPath(file), { loadPaths: [fileURLToPath(new URL("../..", import.meta.url))] }).css;
        const rules = css.split("\n").filter((line) => line.includes("data-theme"));
        expect(rules.length).toBeGreaterThan(0);
        expect(rules.filter((line) => !line.startsWith("[data-theme"))).toEqual([]);
    });

    for (const id of LIGHT_THEME_IDS) {
        it(`keeps names and marks readable on ${id}`, () => {
            const theme = resolveTheme(id);
            const text = theme.pick("main-text-color")!;
            const under = over(text, theme.pick("main-bg-color")!, backdrop);
            const low = [
                ...HUES.map((name) => [name, hueShare(id)] as const),
                ...MARKS.map((name) => [name, markShare] as const),
            ]
                .map(([name, share]) => [name, contrast(over(theme.pick(name)!, text, share), under)] as const)
                .filter(([, ratio]) => !(ratio >= 4.5));
            expect(low).toEqual([]);
        });
    }
});
