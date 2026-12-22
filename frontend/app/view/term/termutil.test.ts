// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { createRoot, createSignal } from "solid-js";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { PaneTabVisibility } from "@/app/block/pane-tab-visibility";
import { DEFAULT_THEME_ID } from "@/app/menu/base-menus";
import { markWindowThemeSettled } from "@/app/store/window-appearance";
import { themeForSurface } from "@/app/store/surface-theme";
import { themeTokens } from "@/app/themes/theme-tokens";
import { computeTheme, termViewName, tryDeriveTermThemeFromCss } from "./termutil";

afterEach(() => {
    document.documentElement.removeAttribute("data-theme");
    vi.restoreAllMocks();
});

describe("tryDeriveTermThemeFromCss", () => {
    it("maps every --term-* token of the theme's generated table to the matching TermThemeType field", () => {
        const tokens = themeTokens("omarchy-anduril-bluechip");
        const theme = tryDeriveTermThemeFromCss("omarchy-anduril-bluechip");
        expect(theme).not.toBeNull();
        expect(theme!.black).toBe(tokens["--term-black"]);
        expect(theme!.brightWhite).toBe(tokens["--term-bright-white"]);
        expect(theme!.gray).toBe(tokens["--term-gray"]);
        expect((theme as any).cmdtext).toBe(tokens["--term-cmdtext"]);
        expect(theme!.foreground).toBe(tokens["--term-foreground"]);
        expect(theme!.background).toBe(tokens["--term-background"]);
        expect(theme!.selectionBackground).toBe(tokens["--term-selection-background"]);
        expect((theme as any).cursorAccent).toBe(tokens["--term-cursor-accent"]);
        expect(theme!["display:name"]).toBe("App theme (omarchy-anduril-bluechip)");
    });

    it("reads a light theme's palette too", () => {
        const tokens = themeTokens("omarchy-white");
        const theme = tryDeriveTermThemeFromCss("omarchy-white");
        expect(theme!.background).toBe(tokens["--term-background"]);
        expect(theme!.foreground).toBe(tokens["--term-foreground"]);
        expect(theme!.background).not.toBe(tryDeriveTermThemeFromCss("omarchy-anduril-bluechip")!.background);
    });

    it("falls back to the foreground color for cursor (no dedicated --term-cursor token)", () => {
        const theme = tryDeriveTermThemeFromCss("omarchy-anduril-bluechip");
        expect(theme!.cursor).toBe(theme!.foreground);
    });

    it("uses the html data-theme attribute when no theme id is given, and the default theme when it is unset", () => {
        document.documentElement.setAttribute("data-theme", "omarchy-white");
        expect(tryDeriveTermThemeFromCss()!["display:name"]).toBe("App theme (omarchy-white)");
        document.documentElement.removeAttribute("data-theme");
        expect(tryDeriveTermThemeFromCss()!["display:name"]).toBe(`App theme (${DEFAULT_THEME_ID})`);
    });

    it("reads nothing through getComputedStyle", () => {
        const spy = vi.spyOn(window, "getComputedStyle");
        tryDeriveTermThemeFromCss("omarchy-nord");
        computeTheme({} as any, "default-dark", 0, "omarchy-nord");
        expect(spy).not.toHaveBeenCalled();
    });
});

describe("computeTheme", () => {
    it("derives the terminal palette from the surface theme it is given", () => {
        const [, lightBg] = computeTheme({} as any, "default-dark", 0, "omarchy-white");
        const [, darkBg] = computeTheme({} as any, "default-dark", 0, "omarchy-anduril-bluechip");
        expect(lightBg).toBe(themeTokens("omarchy-white")["--term-background"]);
        expect(darkBg).toBe(themeTokens("omarchy-anduril-bluechip")["--term-background"]);
        expect(lightBg).not.toBe(darkBg);
    });

    it("a dormant terminal keeps its palette on a settle and takes the new one when shown", async () => {
        markWindowThemeSettled("omarchy-anduril-bluechip");
        const [visibility, setVisibility] = createSignal<PaneTabVisibility>("dormant");
        let theme!: () => string;
        const dispose = createRoot((d) => {
            theme = themeForSurface(visibility);
            return d;
        });
        try {
            expect(computeTheme({} as any, "default-dark", 0, theme())[1]).toBe("#0a0b0c");
            markWindowThemeSettled("omarchy-white");
            await Promise.resolve();
            expect(theme()).toBe("omarchy-anduril-bluechip");
            expect(computeTheme({} as any, "default-dark", 0, theme())[1]).toBe("#0a0b0c");
            setVisibility("active");
            expect(theme()).toBe("omarchy-white");
            expect(computeTheme({} as any, "default-dark", 0, theme())[1]).toBe("#ffffff");
        } finally {
            dispose();
            markWindowThemeSettled("omarchy-anduril-bluechip");
        }
    });
});

// Moved from BlockFrame's `view === "term"` special case (Pane Tab contract
// Phase 5): the terminal names itself after the agent CLI it runs.
describe("termViewName", () => {
    it("is the agent a terminal runs, from AGENTMUX_AGENT_ID in cmd:env", () => {
        expect(termViewName({ "cmd:env": { AGENTMUX_AGENT_ID: "claude" } } as any)).toBe("claude");
        expect(termViewName({ controller: "cmd", "cmd:env": { AGENTMUX_AGENT_ID: "codex" } } as any)).toBe("codex");
    });

    it("is empty for a cmd controller and \"Terminal\" otherwise", () => {
        expect(termViewName({ controller: "cmd" } as any)).toBe("");
        expect(termViewName({} as any)).toBe("Terminal");
        expect(termViewName(undefined)).toBe("Terminal");
        expect(termViewName({ "cmd:env": { AGENTMUX_AGENT_ID: "terminal" } } as any)).toBe("Terminal");
    });
});
