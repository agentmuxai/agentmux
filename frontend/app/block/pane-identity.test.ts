// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// SPEC_WIDGET_DEFAULT_PANE_COLORS_2026_10_05.md §3.1–3.2: a pane's own pick,
// then its agent's color, then its widget type's color (Settings, else
// built-in), then none.

import { createRoot, createSignal } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const [settings, setSettings] = createSignal<Record<string, unknown>>({});
vi.mock("@/app/store/block-atom-cache", () => ({
    getSettingsKeyAtom: (key: string) => () => settings()[key],
}));
// The window's theme, which window-appearance.ts resolves from the window's
// own value or the default; this test drives it directly.
const [windowTheme, setWindowTheme] = createSignal("default");
const [settledTheme, setSettledTheme] = createSignal("default");
vi.mock("@/app/store/window-appearance", () => ({
    currentWindowTheme: () => windowTheme(),
    settledWindowTheme: () => settledTheme(),
}));

import {
    blockRoleColor,
    isLightThemeActive,
    isLightThemeCurrent,
    resolvePaneIdentity,
    widgetColorView,
    widgetColorFor,
} from "./pane-identity";
import { paneRoleColor } from "./pane-color-scheme";
import { registerPaneTab } from "@/app/store/pane-tab-registry";

const meta = (m: Record<string, unknown>) => m as Block["meta"];

let unregister: Array<() => void> = [];
beforeEach(() => {
    setSettings({});
    setWindowTheme("default");
    setSettledTheme("default");
    const create = () => ({}) as never;
    unregister = [
        registerPaneTab({ apiVersion: 1, view: "t-term", aliases: ["t-old"], label: "T", icon: "terminal", defaultHue: 240, create }),
        registerPaneTab({ apiVersion: 1, view: "t-plain", label: "P", icon: "square", create }),
        registerPaneTab({ apiVersion: 1, view: "t-legacy", legacyOf: "t-term", label: "L", icon: "square", create }),
    ];
});
afterEach(() => unregister.forEach((u) => u()));

describe("resolvePaneIdentity", () => {
    it("takes the pane's pick over its agent color over its widget color", () => {
        const all = { view: "t-term", "frame:hue": 120, "frame:activebordercolor": "#ff0000" };
        expect(resolvePaneIdentity(meta(all))).toEqual({ hslHue: 120, source: "pick" });
        expect(resolvePaneIdentity(meta({ ...all, "frame:hue": null }))).toEqual({ hex: "#ff0000", source: "agent" });
        expect(resolvePaneIdentity(meta({ view: "t-term" }))).toEqual({ hslHue: 240, source: "widget" });
    });

    it("has no color for a widget type without one, or no view", () => {
        expect(resolvePaneIdentity(meta({ view: "t-plain" }))).toBeUndefined();
        expect(resolvePaneIdentity(meta({}))).toBeUndefined();
        expect(resolvePaneIdentity(undefined)).toBeUndefined();
    });

    it("skips the widget color when asked for identities only", () => {
        expect(resolvePaneIdentity(meta({ view: "t-term" }), { widget: false })).toBeUndefined();
        expect(resolvePaneIdentity(meta({ view: "t-term", "frame:hue": 30 }), { widget: false })?.source).toBe("pick");
    });
});

describe("widgetColorFor", () => {
    it("uses the user's setting over the built-in color, and null as none", () => {
        expect(widgetColorFor("t-term")).toBe(240);
        setSettings({ "pane:colors": { "t-term": 90 } });
        expect(widgetColorFor("t-term")).toBe(90);
        setSettings({ "pane:colors": { "t-term": null } });
        expect(widgetColorFor("t-term")).toBeUndefined();
        setSettings({ "pane:colors": { "t-plain": 300 } });
        expect(widgetColorFor("t-plain")).toBe(300);
    });

    it("resolves an alias to its view, for both the built-in color and the setting", () => {
        expect(widgetColorFor("t-old")).toBe(240);
        setSettings({ "pane:colors": { "t-term": 60 } });
        expect(widgetColorFor("t-old")).toBe(60);
    });

    it("keeps a color the user saved under the view's former id, an alias", () => {
        setSettings({ "pane:colors": { "t-old": 90 } });
        expect(widgetColorFor("t-term")).toBe(90);
        setSettings({ "pane:colors": { "t-old": null } });
        expect(widgetColorFor("t-term")).toBeUndefined();
        // A color saved under the current id wins over the old one.
        setSettings({ "pane:colors": { "t-term": 30, "t-old": 90 } });
        expect(widgetColorFor("t-term")).toBe(30);
    });

    it("gives a legacy view the color of the view it stands in for", () => {
        expect(widgetColorFor("t-legacy")).toBe(240);
        setSettings({ "pane:colors": { "t-term": 60, "t-legacy": 300 } });
        expect(widgetColorFor("t-legacy")).toBe(60);
    });
});

describe("widgetColorView", () => {
    it("is the canonical view, after aliases and legacyOf", () => {
        expect(widgetColorView("t-term")).toBe("t-term");
        expect(widgetColorView("t-old")).toBe("t-term");
        expect(widgetColorView("t-legacy")).toBe("t-term");
        expect(widgetColorView("t-unregistered")).toBe("t-unregistered");
        expect(widgetColorView(undefined)).toBeUndefined();
        expect(widgetColorView("")).toBeUndefined();
    });
});

describe("blockRoleColor", () => {
    it("colors a widget-default pane exactly like a pane with the same pick", () => {
        for (const light of [false, true]) {
            for (const role of ["identity", "border", "pill", "pillActive", "headerTint"] as const) {
                expect(blockRoleColor(meta({ view: "t-term" }), light, role)).toBe(paneRoleColor(240, undefined, light, role));
            }
        }
    });

    it("follows a settings change without being asked again", () => {
        createRoot((dispose) => {
            const color = () => blockRoleColor(meta({ view: "t-term" }), false, "identity");
            expect(color()).toBe(paneRoleColor(240, undefined, false, "identity"));
            setSettings({ "pane:colors": { "t-term": 0 } });
            expect(color()).toBe(paneRoleColor(0, undefined, false, "identity"));
            dispose();
        });
    });
});

describe("isLightThemeActive", () => {
    it("is true only when this window's settled theme is a light one", () => {
        setSettledTheme("omarchy-white");
        expect(isLightThemeActive()).toBe(true);
        setSettledTheme("omarchy-anduril-bluechip");
        expect(isLightThemeActive()).toBe(false);
        // The setting is only the default; the window's own theme decides.
        setWindowTheme("omarchy-anduril-bluechip");
        setSettings({ "window:theme": "omarchy-white" });
        expect(isLightThemeActive()).toBe(false);
    });
});

describe("isLightThemeCurrent", () => {
    it("follows the window's chosen theme before it settles", () => {
        setWindowTheme("omarchy-white");
        setSettledTheme("omarchy-anduril-bluechip");
        expect(isLightThemeCurrent()).toBe(true);
        expect(isLightThemeActive()).toBe(false);
        setWindowTheme("omarchy-anduril-bluechip");
        setSettledTheme("omarchy-white");
        expect(isLightThemeCurrent()).toBe(false);
        expect(isLightThemeActive()).toBe(true);
    });
});
