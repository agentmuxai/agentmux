// @vitest-environment jsdom
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The scoped theme token plan (SPEC_INSTANT_THEME_SWITCH_2026_12_10 §4.8, §10): which tokens change per theme,
 * the resolved value of each per theme (static runtime var()s kept symbolic), the consuming selectors, the local
 * scopes that need `--lx-*` shadows, and the generated theme stylesheet.
 */

import { readFileSync } from "node:fs";
import { join } from "node:path";
import * as sass from "sass";
import { describe, expect, it } from "vitest";
import { resolveTheme } from "@/app/element/ui/theme-test-utils";
import { buildThemeScopePlan, buildThemeScopeCss, parseDeclarations, type ScannedRule } from "./theme-scope-model";
import { planThemeRules, scanStyleRules } from "./theme-token-scope";

const APP = join(__dirname, "..");

const toyRules: ScannedRule[] = [
    { selector: ":root", declarations: parseDeclarations("--text: #eee; --bg: #111; --opacity: 0.5; --soft: rgba(0, 0, 0, var(--opacity));") },
    { selector: ":root[data-skin=\"omarchy\"]", declarations: parseDeclarations("--space: 5px;") },
    {
        selector: '[data-theme="t-dark"]',
        declarations: parseDeclarations("--text: #eee; --bg: #111; --shade: color-mix(in srgb, var(--text) 12%, transparent); --same: 1;"),
    },
    {
        selector: '[data-theme="t-light"]',
        declarations: parseDeclarations("--text: #111; --bg: #fff; --shade: color-mix(in srgb, var(--text) 12%, transparent); --same: 1;"),
    },
    { selector: ".card", declarations: parseDeclarations("color: var(--text); background: var(--bg); border-color: var(--shade);") },
    { selector: ".card::before", declarations: parseDeclarations("content: ''; color: var(--text);") },
    { selector: ".inverse", declarations: parseDeclarations("--text: var(--bg); color: var(--text);") },
    { selector: ".static-only", declarations: parseDeclarations("gap: var(--space); color: var(--soft);") },
];

const toyOptions = { themeIds: ["t-dark", "t-light"], lightThemes: new Set(["t-light"]), defaultTheme: "t-dark" };

describe("scoped theme token planning", () => {
    it("finds the tokens that differ between themes, ignoring static ones", () => {
        const plan = buildThemeScopePlan(toyRules, toyOptions);
        expect(plan.changing).toContain("--text");
        expect(plan.changing).toContain("--bg");
        expect(plan.changing).toContain("--shade");
        expect(plan.changing).not.toContain("--opacity");
        expect(plan.changing).not.toContain("--soft");
        expect(plan.changing).not.toContain("--space");
        // Declared in the per-theme blocks: even a token every theme gives the same value stays scoped, because its
        // declaration moves off the inherited root cascade on a switch.
        expect(plan.changing).toContain("--same");
    });

    it("resolves theme tokens per theme while leaving runtime var()s symbolic", () => {
        const rules: ScannedRule[] = [
            ...toyRules,
            { selector: ":root", declarations: parseDeclarations("--glass: rgba(10, 10, 10, var(--opacity));") },
            { selector: '[data-theme="t-dark"]', declarations: parseDeclarations("--glass: rgba(10, 10, 10, var(--opacity));") },
            { selector: '[data-theme="t-light"]', declarations: parseDeclarations("--glass: rgba(240, 240, 240, var(--opacity));") },
            { selector: ".glass", declarations: parseDeclarations("background: var(--glass);") },
        ];
        const plan = buildThemeScopePlan(rules, toyOptions);
        expect(plan.values.get("t-dark")!.get("--shade")).toBe("color-mix(in srgb, #eee 12%, transparent)");
        expect(plan.values.get("t-light")!.get("--shade")).toBe("color-mix(in srgb, #111 12%, transparent)");
        expect(plan.values.get("t-dark")!.get("--glass")).toBe("rgba(10, 10, 10, var(--opacity))");
        expect(plan.values.get("t-light")!.get("--glass")).toBe("rgba(240, 240, 240, var(--opacity))");
    });

    it("collects the consuming selectors (including pseudo-elements) and local token shadows", () => {
        const plan = buildThemeScopePlan(toyRules, toyOptions);
        expect(plan.consumers.get("--text")).toEqual(expect.arrayContaining([".card", ".inverse"]));
        expect(plan.consumers.get("--text")).toContain(".card::before");
        expect(plan.consumers.get("--shade")).toContain(".card");
        expect(plan.shadows.some((s) => s.selector === ".inverse" && s.declarations.some((d) => d.name === "--text"))).toBe(true);
        // The theme declaration blocks themselves are not consumers or local scopes.
        expect(plan.consumers.get("--text")).not.toContain(":root");
        expect(plan.shadows.some((s) => s.selector === ":root")).toBe(false);
    });

    it("builds a stylesheet with the local shadows, the per-token rules and the inline-style rule", () => {
        const plan = buildThemeScopePlan(toyRules, toyOptions);
        const css = buildThemeScopeCss(plan, "t-light");
        expect(css).toContain(".inverse{--lx-text:var(--bg)}");
        expect(css).toContain(".card,.card::before,.inverse{--text:var(--lx-text,#111)}");
        expect(css).toContain("--bg:var(--lx-bg,#fff)");
        expect(css).toContain('[style*="var(--"],[fill*="var(--"],[stroke*="var(--"]{');
        expect(css).toContain("--text:var(--lx-text,#111)");
    });
});

describe("the real theme cascade through the browser stylesheet model", () => {
    const compiled = ["theme.scss", "themes/index.scss", "backdrop/backdrop.scss", "notification/notificationbubbles.scss", "notification/notificationitem.scss"]
        .map((file) => {
            const path = join(APP, file);
            return sass.compile(path, { loadPaths: [APP], quietDeps: true, logger: sass.Logger.silent }).css;
        })
        .join("\n");

    document.head.innerHTML = `<style id="fixture">${compiled}</style>`;
    const rules = scanStyleRules(document.styleSheets);
    const plan = planThemeRules(rules);

    it("finds the bundled themes' changing tokens and their values", () => {
        expect(plan.changing.length).toBeGreaterThan(120);
        expect(plan.changing).toContain("--main-text-color");
        expect(plan.changing).toContain("--error-bg");
        expect(plan.changing).toContain("--color-background");
        expect(plan.changing).not.toContain("--font-mono");
        const dark = "omarchy-anduril-bluechip";
        const light = "omarchy-white";
        expect(plan.values.get(dark)!.get("--main-text-color")).toBe(resolveTheme(dark).raw("main-text-color"));
        expect(plan.values.get(light)!.get("--main-text-color")).toBe(resolveTheme(light).raw("main-text-color"));
        expect(plan.values.get(light)!.get("--syntax-keyword")).toBe("#9a2bb0");
        // The opacity stays a CSS variable so the window opacity setting still applies without a theme change.
        expect(plan.values.get(dark)!.get("--main-bg-color")).toContain("var(--window-opacity)");
    });

    it("gives the backdrop scope, the Tailwind sync tokens and the inverse toasts their inherited shadows", () => {
        const shadowed = new Set(plan.shadows.map((s) => s.selector));
        expect([...shadowed].some((s) => s.includes("[data-backdrop]"))).toBe(true);
        expect(shadowed.has(".notification-stack-bar")).toBe(true);
        expect([...shadowed].some((s) => s.includes(".notification-inner"))).toBe(true);
        const css = buildThemeScopeCss(plan, "omarchy-white");
        expect(css).toContain("--lx-main-text-color:var(--inverse-text-color)");
        expect(css).toContain(".notification-stack-bar{--lx-");
        expect(css).toContain("--color-background:var(--lx-color-background,");
        expect(css).not.toContain(":where([data-theme]){--lx-");
    });

    it("turns the real SCSS token rules into consumer rules for the backdrop hooks", () => {
        const css = buildThemeScopeCss(plan, "omarchy-anduril-bluechip");
        expect(css).toContain("--main-text-color:var(--lx-main-text-color,#efeeea)");
        expect(css).toContain("--main-bg-color:var(--lx-main-bg-color,rgba(10,11,12,var(--window-opacity)))");
        // The generated rules are compact and deterministic for the same theme.
        expect(buildThemeScopeCss(plan, "omarchy-anduril-bluechip")).toBe(css);
        expect(readFileSync(join(APP, "theme.scss"), "utf8")).toContain(":root");
    });
});
