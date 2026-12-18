// @vitest-environment jsdom
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The scoped theme token stylesheet's lifecycle (SPEC_INSTANT_THEME_SWITCH_2026_12_10 §4.8, §10): it is installed
 * from the document's stylesheets, registers the changing tokens non-inherited, swaps its text per theme, and picks
 * up stylesheets injected later (CodeMirror's theme module).
 */

import { join } from "node:path";
import * as sass from "sass";
import { afterEach, describe, expect, it, vi } from "vitest";
import {
    applyThemeTokenScope,
    initThemeTokenScope,
    resetThemeTokenScopeForTest,
    scanStyleRules,
    THEME_SCOPE_STYLE_ID,
} from "./theme-token-scope";

const APP = join(__dirname, "..");
const css = ["theme.scss", "themes/index.scss", "backdrop/backdrop.scss"]
    .map((f) => sass.compile(join(APP, f), { loadPaths: [APP], quietDeps: true, logger: sass.Logger.silent }).css)
    .join("\n");

function addCss(id: string, text: string): HTMLStyleElement {
    const el = document.createElement("style");
    el.id = id;
    el.textContent = text;
    document.head.appendChild(el);
    return el;
}

afterEach(() => {
    resetThemeTokenScopeForTest();
    document.head.innerHTML = "";
    document.documentElement.removeAttribute("data-theme");
    delete (globalThis as { CSS?: unknown }).CSS;
});

describe("the theme token scope lifecycle", () => {
    it("registers the changing tokens non-inherited and installs the theme's stylesheet", () => {
        addCss("fixture", css);
        document.documentElement.setAttribute("data-theme", "omarchy-anduril-bluechip");
        const registerProperty = vi.fn();
        (globalThis as { CSS?: unknown }).CSS = { registerProperty };
        initThemeTokenScope();
        const sheet = document.getElementById(THEME_SCOPE_STYLE_ID);
        expect(sheet).toBeTruthy();
        expect(sheet!.tagName).toBe("STYLE");
        expect(sheet!.textContent).toContain("--main-text-color:var(--lx-main-text-color,#efeeea)");
        expect(registerProperty).toHaveBeenCalledWith({ name: "--main-text-color", syntax: "*", inherits: false });
        expect(registerProperty).toHaveBeenCalledWith({ name: "--main-bg-color", syntax: "*", inherits: false });
    });

    it("swaps the stylesheet text when the theme changes, and ignores an unchanged theme", () => {
        addCss("fixture", css);
        initThemeTokenScope();
        const sheet = document.getElementById(THEME_SCOPE_STYLE_ID)!;
        const dark = sheet.textContent;
        expect(dark).toContain("--main-text-color:var(--lx-main-text-color,#efeeea)");
        applyThemeTokenScope("omarchy-white");
        expect(sheet.textContent).toContain("--main-text-color:var(--lx-main-text-color,#000000)");
        const light = sheet.textContent;
        applyThemeTokenScope("omarchy-white");
        expect(sheet.textContent).toBe(light);
    });

    it("rescans when a stylesheet is injected later (CodeMirror's runtime theme) and stops on reset", async () => {
        addCss("fixture", css);
        initThemeTokenScope();
        const sheet = document.getElementById(THEME_SCOPE_STYLE_ID)!;
        expect(sheet.textContent).not.toContain(".dynamic-probe");
        addCss("dynamic", ".dynamic-probe { color: var(--main-text-color); }");
        await new Promise((resolve) => setTimeout(resolve, 0));
        expect(sheet.textContent).toContain(".dynamic-probe{--main-text-color:var(--lx-main-text-color,#efeeea)}");
    });

    it("rescans when an existing stylesheet's contents are rewritten (CodeMirror reuses its style element)", async () => {
        addCss("fixture", css);
        initThemeTokenScope();
        const sheet = document.getElementById(THEME_SCOPE_STYLE_ID)!;
        const dynamic = addCss("dynamic", ".first-probe { color: var(--main-text-color); }");
        await new Promise((resolve) => setTimeout(resolve, 0));
        expect(sheet.textContent).toContain(".first-probe{--main-text-color:var(--lx-main-text-color,#efeeea)}");
        dynamic.textContent = ".second-probe { color: var(--main-text-color); }";
        await new Promise((resolve) => setTimeout(resolve, 0));
        expect(sheet.textContent).not.toContain(".first-probe");
        expect(sheet.textContent).toContain(".second-probe{--main-text-color:var(--lx-main-text-color,#efeeea)}");
    });

    it("does nothing where no stylesheet has theme rules", () => {
        expect(() => initThemeTokenScope()).not.toThrow();
        expect(() => applyThemeTokenScope("omarchy-white")).not.toThrow();
        expect(document.getElementById(THEME_SCOPE_STYLE_ID)).toBeNull();
    });

    it("scans into @layer blocks and reads @keyframes as frames, not selectors", () => {
        const fakeSheets = [
            {
                cssRules: [
                    {
                        type: 0,
                        name: "utilities",
                        cssRules: [{ selectorText: ".dynamic-probe", style: { cssText: "color: var(--main-text-color);" } }],
                    },
                    {
                        type: 7,
                        name: "probe-anim",
                        cssRules: [{ keyText: "0%", style: { cssText: "color: var(--accent-color);" } }],
                    },
                ],
            },
        ];
        const rules = scanStyleRules(fakeSheets as unknown as StyleSheetList);
        expect(rules.map((r) => r.selector)).toEqual([".dynamic-probe", "@keyframes probe-anim"]);
    });
});
