// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Tests for the startup-splash toggle in the Appearance section.
 *
 * This row is the one control in Settings whose stored value is INVERTED
 * relative to its label: the key is `splash:disabled` (false by default)
 * because `agentmux-launcher` reads settings.json directly, before the
 * frontend exists, and "disabled" is the form that fail-safe read wants —
 * an unreadable or absent value must mean "show the splash"
 * (`crates/launcher/src/splash_config.rs`). A polarity slip here would
 * silently hide the splash for every user who ever opened Settings, so the
 * mapping is pinned in both directions.
 */

import { cleanup, fireEvent, render, screen } from "@solidjs/testing-library";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

// A SettingRow label: the (i) mark splits the label's text around its last word, so getByText sees no single node.
const labelText = (text: string) =>
    screen.queryByText((_, el) => el?.classList.contains("ui-field-label") && el.textContent === text);

const setConfig = vi.fn();
let settings: Record<string, unknown> = {};

vi.mock("@/app/store/rpc-api", () => ({
    RpcApi: {
        SetConfigCommand: (...args: unknown[]) => setConfig(...args),
    },
}));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
vi.mock("@/app/store/global", () => ({
    settingsAtom: () => settings,
    getSettingsKeyAtom: (key: string) => () => settings[key],
}));
vi.mock("@/app/menu/base-menus", () => ({ THEME_OPTIONS: [], DEFAULT_THEME_ID: "omarchy-a", isKnownTheme: (id: unknown) => id === "omarchy-a" }));
// The Language row asks whether dev mode is on; no language ships yet, so with it off the row is not rendered.
vi.mock("@/app/store/dev-mode", () => ({ devModeOn: () => false }));
// Has its own tests; it reads the pane registry and theme this file doesn't set up.
vi.mock("./widget-colors", () => ({ WidgetColorsSettings: () => null }));

import { makeTestHostApi } from "@/app/host/test-host";
import { AppearanceSection } from "./appearance-section";

describe("Appearance — startup splash toggle", () => {
    beforeEach(() => {
        setConfig.mockReset();
        settings = {};
    });
    afterEach(() => {
        cleanup();
    });

    function splashToggle(): HTMLElement {
        render(() => <AppearanceSection />);
        // The row's label is positive ("show the splash"), so find the switch
        // by that row rather than by index — adding a row above must not
        // silently retarget this test.
        const row = screen.getByText((_, el) => el?.classList.contains("ui-field-label") && el.textContent === "Startup splash screen").closest(".setting-row");
        expect(row).not.toBeNull();
        const toggle = row!.querySelector('[role="switch"]');
        expect(toggle).not.toBeNull();
        return toggle as HTMLElement;
    }

    it("shows as ON when the setting is absent, because the splash defaults to visible", () => {
        expect(splashToggle().getAttribute("aria-checked")).toBe("true");
    });

    it("shows as OFF when splash:disabled is true", () => {
        settings = { "splash:disabled": true };
        expect(splashToggle().getAttribute("aria-checked")).toBe("false");
    });

    it("writes splash:disabled=true when the user turns the splash OFF", () => {
        fireEvent.click(splashToggle());
        expect(setConfig).toHaveBeenCalledTimes(1);
        expect(setConfig.mock.calls[0][1]).toEqual({ "splash:disabled": true });
    });

    it("writes splash:disabled=false when the user turns the splash back ON", () => {
        settings = { "splash:disabled": true };
        fireEvent.click(splashToggle());
        expect(setConfig.mock.calls[0][1]).toEqual({ "splash:disabled": false });
    });
});

// SPEC_SETTINGS_PANE_SEARCH_2026_09_21.md §3.2/§6 — a search result's
// `id={`setting-${entry.id}`}` must resolve to a real DOM element, since
// that's the only link SettingsSearchBar's scrollIntoView/highlight has
// back to the actual rendered row; it isn't type-checked.
describe("Appearance — SettingRow ids for search scroll-to-result", () => {
    afterEach(() => cleanup());

    it("gives the Theme row a DOM id matching its registry entry's id", async () => {
        render(() => <AppearanceSection />);
        const { APPEARANCE_SETTINGS } = await import("./appearance-section");
        const el = document.getElementById(`setting-${APPEARANCE_SETTINGS.theme.id}`);
        expect(el).not.toBeNull();
        expect(el?.querySelector(".ui-field-label")?.textContent).toBe("Theme");
    });
});

describe("Appearance — window transparency rows", () => {
    afterEach(() => {
        cleanup();
        window.api = undefined as unknown as AppApi;
    });

    it("shows transparency on a host whose windows can be see-through", () => {
        window.api = makeTestHostApi({}, { windowTransparency: true });
        settings = { "window:transparent": true };
        render(() => <AppearanceSection />);
        expect(labelText("Window transparency")).not.toBeNull();
        expect(labelText("Opacity")).not.toBeNull();
    });

    it("hides transparency, opacity and blur on a host without windowTransparency", () => {
        window.api = makeTestHostApi();
        settings = { "window:transparent": true };
        render(() => <AppearanceSection />);
        expect(labelText("Window transparency")).toBeNull();
        expect(labelText("Opacity")).toBeNull();
        expect(labelText("Background blur")).toBeNull();
        expect(labelText("Startup splash screen")).not.toBeNull();
    });
});
