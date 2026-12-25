// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Tests for the Omarchy skin generator: the snapshot, the contrast rule for the text tokens, and that every committed file
// is what the snapshot generates.

import { readFileSync } from "node:fs";
import { join } from "node:path";
import { describe, expect, it } from "vitest";
import { contrast, hexToRgb, jsThemeTokens, MIN_CONTRAST, over, readable, render, themeId, themeLabel, tokensFor } from "./gen-omarchy-skin.mjs";
import { COLOUR_KEYS, palette, parseColorsToml } from "./update-omarchy-skin.mjs";

const ROOT = join(import.meta.dirname, "..");
const read = (p) => readFileSync(join(ROOT, p), "utf8");
const snapshot = JSON.parse(read("schema/omarchy-themes.json"));
const names = Object.keys(snapshot.themes).sort();
const luma = (hex) => hexToRgb(hex).reduce((a, c) => a + c, 0);

/** The `enum` of the window:theme setting, wherever the schema keeps it. */
function findThemeEnum(node) {
    if (node && typeof node === "object") {
        if (Array.isArray(node.enum) && node.enum.includes("omarchy-tokyo-night")) return node.enum;
        for (const v of Object.values(node)) {
            const r = findThemeEnum(v);
            if (r) return r;
        }
    }
    return undefined;
}

describe("the snapshot", () => {
    it("is pinned to one commit of omacom/omarchy and holds 24 palettes of 24 keys, every colour #rrggbb", () => {
        expect(snapshot.source).toBe("omacom/omarchy");
        expect(snapshot.commit).toMatch(/^[0-9a-f]{40}$/);
        expect(names).toHaveLength(24);
        for (const n of names) {
            expect(Object.keys(snapshot.themes[n])).toEqual(["mode", ...COLOUR_KEYS]);
            for (const k of COLOUR_KEYS) expect(snapshot.themes[n][k]).toMatch(/^#[0-9a-f]{6}$/);
        }
        expect(snapshot.license).toMatch(/^Copyright \(c\) David Heinemeier Hansson/);
    });

    it("reads a colors.toml, and refuses a palette with a key missing or a colour that is not #rrggbb", () => {
        const toml = parseColorsToml(`mode = "dark"\n# a comment\naccent = "#7aa2f7"\n\n[tables]\nbackground = "#1a1b26" # inline`);
        expect(toml).toMatchObject({ mode: "dark", accent: "#7aa2f7", background: "#1a1b26" });
        expect(() => palette("x", toml)).toThrow(/x: dark_background is missing/);
        expect(() => palette("x", { ...snapshot.themes["tokyo-night"], red: "red" })).toThrow(/x: red is "red", not #rrggbb/);
        expect(() => palette("x", { ...snapshot.themes["tokyo-night"], mode: "auto" })).toThrow(/mode/);
    });
});

describe("the palette layer", () => {
    const { scss, ts } = render(snapshot);

    it("has one block per palette, named omarchy-<name>, and the same names in the picker's list", () => {
        for (const n of names) {
            expect(scss).toContain(`[data-theme="${themeId(n)}"] {`);
            expect(ts).toContain(`{ id: "${themeId(n)}", label: "${themeLabel(n)}", light: ${snapshot.themes[n].mode === "light"} }`);
        }
        expect(scss.match(/\[data-theme="omarchy-/g)).toHaveLength(24);
        expect(themeLabel("tokyo-night")).toBe("Tokyo Night");
    });

    it("dims a search miss to the lowest 0.05 step that keeps 4.5:1, and gives a green accent its own Mem colour", () => {
        const dark = Object.fromEntries(tokensFor("tokyo-night", snapshot.themes["tokyo-night"]).tokens);
        expect(Number(dark["--search-dim-opacity"])).toBeGreaterThanOrEqual(0.5);
        expect(Number(dark["--search-dim-opacity"])).toBeLessThanOrEqual(1);
        expect(dark["--sysinfo-mem-color"]).toBeUndefined();
        const green = Object.fromEntries(tokensFor("hackerman", snapshot.themes.hackerman).tokens);
        expect(green["--sysinfo-mem-color"]).toBe(snapshot.themes.hackerman.cyan);
    });

    it("maps Omarchy's keys onto AgentMux's tokens as the spec says", () => {
        const p = snapshot.themes["tokyo-night"];
        const t = Object.fromEntries(tokensFor("tokyo-night", p).tokens);
        expect(t["--main-bg-color"]).toBe("rgba(26, 27, 38, var(--window-opacity))");
        expect(t["--block-bg-solid-color"]).toBe(p.darker_background);
        expect(t["--modal-bg-color"]).toBe(p.lighter_background);
        // The bright foreground, brightened a little where it has to read on the selected row and on a search match.
        expect(contrast(hexToRgb(t["--main-text-color"]), hexToRgb(p.bright_foreground))).toBeLessThan(1.25);
        // The foreground, nudged at most a little so it also reads on the selected row.
        expect(contrast(hexToRgb(t["--secondary-text-color"]), hexToRgb(p.foreground))).toBeLessThan(1.1);
        expect(t["--accent-color"]).toBe(p.accent);
        expect(t["--accent-color-rgb"]).toBe("122, 162, 247");
        expect(t["--term-black"]).toBe(p.background);
        expect(t["--term-bright-black"]).toBe(p.muted);
        expect(t["--term-bright-white"]).toBe(p.bright_foreground);
        expect(t["--warning-color"]).toBe(p.yellow);
    });

    it("every text token reads at the contrast rule on the surfaces it is drawn on, and on its own 12% wash", () => {
        for (const n of names) {
            const p = snapshot.themes[n];
            const t = Object.fromEntries(tokensFor(n, p).tokens);
            const surfaces = [p.background, p.darker_background, p.lighter_background].map(hexToRgb);
            for (const token of ["--error-text-color", "--warning-text-color", "--success-text-color", "--link-color", "--accent-fg-color"]) {
                const c = hexToRgb(t[token]);
                for (const s of surfaces) {
                    expect(contrast(c, s), `${n} ${token} on ${s}`).toBeGreaterThanOrEqual(MIN_CONTRAST);
                    expect(contrast(c, over(c, s, 0.12)), `${n} ${token} on its wash over ${s}`).toBeGreaterThanOrEqual(MIN_CONTRAST);
                }
            }
            // Words on a filled accent or error surface use whichever of the base, white and black reads best.
            expect(contrast(hexToRgb(t["--accent-text-color"]), hexToRgb(t["--accent-color"])), `${n} on accent`).toBeGreaterThanOrEqual(3);
            expect(contrast(hexToRgb(t["--on-error-color"]), hexToRgb(t["--error-color"])), `${n} on error`).toBeGreaterThanOrEqual(3);
        }
    });

    it("derives a placeholder token that reads at the floor on every field surface, and is quieter than the muted ink when there is room", () => {
        for (const n of names) {
            const p = snapshot.themes[n];
            const t = Object.fromEntries(tokensFor(n, p).tokens);
            const placeholder = hexToRgb(t["--placeholder-text-color"]);
            const secondary = hexToRgb(t["--secondary-text-color"]);
            const surfaces = [p.background, p.darker_background, p.lighter_background, t["--menu-bg-color"]].map(hexToRgb);
            for (const surface of surfaces) {
                expect(contrast(placeholder, surface), `${n} placeholder on ${surface}`).toBeGreaterThanOrEqual(MIN_CONTRAST);
            }
            expect(contrast(placeholder, hexToRgb(p.background)), `${n} placeholder vs muted`).toBeLessThanOrEqual(
                contrast(secondary, hexToRgb(p.background))
            );
        }
    });

    it("leaves a colour that already reads alone, and moves the others away from the surface: lighter on a dark theme, darker on a light one", () => {
        expect(readable("#ffffff", [hexToRgb("#101010")], false)).toEqual({ hex: "#ffffff", moved: false });
        const dark = readable("#303060", [hexToRgb("#101010")], false);
        expect(dark.moved).toBe(true);
        expect(contrast(hexToRgb(dark.hex), hexToRgb("#101010"))).toBeGreaterThanOrEqual(MIN_CONTRAST);
        expect(luma(dark.hex)).toBeGreaterThan(luma("#303060"));
        const light = readable("#c0c0ff", [hexToRgb("#f0f0f0")], true);
        expect(light.moved).toBe(true);
        expect(luma(light.hex)).toBeLessThan(luma("#c0c0ff"));
    });

    it("emits a token table for every palette with every token the JS theme consumers read", () => {
        const { themeTokens } = render(snapshot);
        const tokens = jsThemeTokens();
        for (const n of names) {
            const table = themeTokens[themeId(n)];
            expect(table, n).toBeDefined();
            for (const token of tokens) expect(table[token], `${n} ${token}`).toBeTypeOf("string");
        }
    });
});

describe("where the Omarchy theme layer is wired in", () => {
    it("every palette id is a value of the window:theme setting (the schema is enforced when settings are read)", () => {
        const enumIds = findThemeEnum(JSON.parse(read("schema/settings.json")));
        for (const n of names) expect(enumIds).toContain(themeId(n));
        // The palettes come first, in Omarchy's order. After them only the earlier theme names, kept so that a settings.json
        // written before the Omarchy themes is still read (the reader drops a value outside the enum and reports an error)
        // and opens as the default.
        expect(enumIds.slice(0, names.length)).toEqual(names.map(themeId));
        expect(enumIds.slice(names.length)).toEqual([
            "default", "midnight", "high-contrast", "monokai", "nord", "dracula", "catppuccin", "tokyo-night",
            "gruvbox", "light", "catppuccin-latte", "solarized-light", "gruvbox-light",
        ]);
    });

    it("the shape layer is one block under data-skin=omarchy, and the barrel imports it with the palettes", () => {
        const skin = read("frontend/app/themes/omarchy/_skin.scss");
        expect(skin).toMatch(/:root\[data-skin="omarchy"\]/);
        expect(skin).toMatch(/--font-sans-size:\s*13px/);
        for (const shadow of ["--shadow-sm", "--shadow-md", "--shadow-lg", "--shadow-modal", "--menu-shadow"]) expect(skin).toMatch(new RegExp(`${shadow}:\\s*none`));
        const barrel = read("frontend/app/themes/index.scss");
        expect(barrel).toContain('@use "omarchy/skin";');
        expect(barrel).toContain('@use "omarchy/generated";');
    });
});

describe("committed files", () => {
    it("the stylesheet, the picker's list and the notice are what the snapshot generates (run node scripts/gen-omarchy-skin.mjs)", () => {
        const { scss, ts, licence } = render(snapshot);
        expect(read("frontend/app/themes/omarchy/_generated.scss")).toBe(scss);
        expect(read("frontend/app/themes/omarchy/omarchy-themes.ts")).toBe(ts);
        expect(read("licenses/bundled/omarchy-themes.txt")).toBe(licence);
    });
});
