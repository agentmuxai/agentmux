// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** SPEC_INSTANT_THEME_SWITCH_2026_12_10 §4.5: a hidden surface holds no subscription to the settled theme. */

import { createEffect, createRoot, createSignal } from "solid-js";
import { afterEach, describe, expect, it } from "vitest";
import type { PaneTabVisibility } from "@/app/block/pane-tab-visibility";
import { markWindowThemeSettled, settledWindowTheme } from "./window-appearance";
import { themeForSurface } from "./surface-theme";

const tick = () => new Promise((r) => setTimeout(r, 0));

afterEach(() => markWindowThemeSettled("omarchy-anduril-bluechip"));

describe("themeForSurface", () => {
    it("does not follow a settle while hidden, and follows the settled theme when shown", async () => {
        markWindowThemeSettled("omarchy-anduril-bluechip");
        const [visibility, setVisibility] = createSignal<PaneTabVisibility>("dormant");
        const seen: string[] = [];
        let theme!: () => string;
        const dispose = createRoot((d) => {
            theme = themeForSurface(visibility);
            createEffect(() => seen.push(theme()));
            return d;
        });
        await tick();
        expect(theme()).toBe("omarchy-anduril-bluechip");
        expect(seen).toEqual(["omarchy-anduril-bluechip"]);

        markWindowThemeSettled("omarchy-white");
        await tick();
        expect(theme()).toBe("omarchy-anduril-bluechip"); // held: no subscription while hidden
        expect(seen).toEqual(["omarchy-anduril-bluechip"]);

        setVisibility("active");
        await tick();
        expect(theme()).toBe("omarchy-white");
        expect(seen).toEqual(["omarchy-anduril-bluechip", "omarchy-white"]);

        // Active: follows the next settle.
        markWindowThemeSettled("omarchy-nord");
        await tick();
        expect(theme()).toBe("omarchy-nord");

        // Hidden again: keeps the last theme it applied and ignores further settles until shown.
        setVisibility("windowHidden");
        await tick();
        markWindowThemeSettled("omarchy-lupine");
        await tick();
        expect(theme()).toBe("omarchy-nord");
        dispose();
    });

    it("a surface created while hidden starts on the settled theme without subscribing to it", async () => {
        markWindowThemeSettled("omarchy-anduril-bluechip");
        const [visibility] = createSignal<PaneTabVisibility>("windowHidden");
        let theme!: () => string;
        const dispose = createRoot((d) => {
            theme = themeForSurface(visibility);
            return d;
        });
        expect(theme()).toBe(settledWindowTheme());
        markWindowThemeSettled("omarchy-white");
        await tick();
        expect(theme()).toBe("omarchy-anduril-bluechip");
        dispose();
    });
});
