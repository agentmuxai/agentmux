// @vitest-environment jsdom
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * SPEC_INSTANT_THEME_SWITCH_2026_12_10 §4.4 and §7: the generated token table matches every palette's
 * `[data-theme]` block, every token the JS reads exists in every theme, and resolving it needs no
 * computed-style read.
 */

import { afterEach, describe, expect, it, vi } from "vitest";
import { paletteBlock, parseColor } from "@/app/element/ui/theme-test-utils";
import { OMARCHY_THEMES, OMARCHY_THEME_TOKENS } from "./omarchy/omarchy-themes";
import { resolveCssValue, themeTokens, windowOpacity } from "./theme-tokens";

/** The tokens the JS theme consumers read (the generator's full list is asserted in scripts/gen-omarchy-skin.test.mjs). */
const JS_READ_TOKENS = [
    "--term-background",
    "--term-foreground",
    "--term-green",
    "--term-gray",
    "--term-cmdtext",
    "--term-selection-background",
    "--term-cursor-accent",
    "--syntax-keyword",
    "--syntax-plain",
    "--file-icon-yellow",
    "--main-bg-color",
    "--main-text-color",
    "--secondary-text-color",
    "--accent-color",
    "--border-color",
    "--elevated-bg-color",
    "--tertiary-text-color",
    "--info-color",
    "--error-color",
    "--warning-color",
    "--success-color",
    "--font-sans",
    "--font-mono",
    "--radius-md",
    "--grey-text-color",
    "--sysinfo-cpu-color",
    "--window-opacity",
];

const root = document.documentElement;

afterEach(() => {
    root.style.removeProperty("--window-opacity");
    root.removeAttribute("data-theme");
    root.classList.remove("am-uniform-fade");
});

/** The custom-property declarations in a palette's generated SCSS block. */
function blockDeclarations(id: string): Record<string, string> {
    const out: Record<string, string> = {};
    for (const m of paletteBlock(id).matchAll(/^\s*(--[a-z0-9-]+)\s*:\s*([^;]+);/gm)) out[m[1]] = m[2].trim();
    return out;
}

describe("the generated theme token table", () => {
    const first = OMARCHY_THEMES[0].id;
    const firstKeys = Object.keys(OMARCHY_THEME_TOKENS[first]).sort();

    it("has a table for every bundled theme with the same tokens, including every token the JS reads", () => {
        for (const theme of OMARCHY_THEMES) {
            const table = OMARCHY_THEME_TOKENS[theme.id];
            expect(table, theme.id).toBeDefined();
            expect(Object.keys(table).sort(), theme.id).toEqual(firstKeys);
            for (const token of JS_READ_TOKENS) expect(table[token], `${theme.id} ${token}`).toBeTypeOf("string");
        }
        expect(firstKeys.length).toBeGreaterThan(50);
    });

    it("agrees with each theme's [data-theme] block for every token the block sets and the table carries", () => {
        for (const theme of OMARCHY_THEMES) {
            const block = blockDeclarations(theme.id);
            const table = OMARCHY_THEME_TOKENS[theme.id];
            for (const [token, value] of Object.entries(block)) {
                if (!(token in table)) continue;
                expect(table[token], `${theme.id} ${token}`).toBe(value);
            }
        }
    });

    it("falls back to the base and light-polarity tokens a palette does not set", () => {
        const dark = OMARCHY_THEME_TOKENS["omarchy-anduril-bluechip"];
        const light = OMARCHY_THEME_TOKENS["omarchy-white"];
        expect(dark["--term-gray"]).toBe("#8b918a");
        expect(dark["--syntax-keyword"]).toBe("#cb84e0");
        expect(light["--syntax-keyword"]).toBe("#9a2bb0");
        expect(light["--file-icon-yellow"]).toBe("#a2852f");
        expect(dark["--font-sans"]).toContain("JetBrains Mono NL");
        expect(dark["--sysinfo-cpu-color"]).toBe(dark["--accent-color"]);
    });

    it("resolves to concrete colours for JS with no var() left and no getComputedStyle", () => {
        const spy = vi.spyOn(window, "getComputedStyle");
        for (const theme of OMARCHY_THEMES) {
            const tokens = themeTokens(theme.id);
            for (const [name, value] of Object.entries(tokens)) {
                expect(value, `${theme.id} ${name}`).not.toContain("var(");
                expect(value, `${theme.id} ${name}`).not.toContain("color-mix(");
            }
            expect(tokens["--main-bg-color"]).toMatch(/^rgba\(/);
            expect(parseColor(tokens["--term-green"])).not.toBeNull();
        }
        expect(themeTokens("omarchy-white")["--tertiary-text-color"]).toBe("rgba(0, 0, 0, 0.5)");
        expect(spy).not.toHaveBeenCalled();
    });

    it("substitutes the window's current opacity, and falls back to the default theme for an unknown id", () => {
        root.style.setProperty("--window-opacity", "0.8");
        expect(windowOpacity()).toBe("0.8");
        expect(themeTokens("omarchy-white")["--main-bg-color"]).toBe("rgba(255, 255, 255, 0.8)");
        root.style.removeProperty("--window-opacity");
        expect(themeTokens("omarchy-white")["--main-bg-color"]).toBe("rgba(255, 255, 255, 0.45)");
        expect(themeTokens("not-a-theme")).toEqual(themeTokens("omarchy-anduril-bluechip"));
    });

    it("uses opacity 1 while am-uniform-fade is set, before the inline --window-opacity", () => {
        root.style.setProperty("--window-opacity", "0.8");
        root.classList.add("am-uniform-fade");
        expect(windowOpacity()).toBe("1");
        expect(themeTokens("omarchy-white")["--main-bg-color"]).toBe("rgba(255, 255, 255, 1)");
        root.classList.remove("am-uniform-fade");
        expect(windowOpacity()).toBe("0.8");
    });

    it("resolves scope-style var() and color-mix values", () => {
        const vars: Record<string, string> = { "--surface": "#102030", "--window-opacity": "1" };
        const lookup = (name: string) => vars[name];
        expect(
            resolveCssValue("color-mix(in srgb, var(--surface) calc(var(--window-opacity, 1) * 100%), transparent)", lookup)
        ).toBe("rgb(16, 32, 48)");
    });
});
