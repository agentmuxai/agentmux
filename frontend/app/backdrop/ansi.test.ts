// @vitest-environment jsdom
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** The active theme's terminal palette: read from the generated token table, cached, and re-read once the theme settles. */

import { createRoot, createEffect } from "solid-js";
import { afterEach, describe, expect, it, vi } from "vitest";
import { markWindowThemeSettled } from "@/app/store/window-appearance";
import { themeTokens } from "@/app/themes/theme-tokens";
import { ANSI_TOKENS, resetThemeAnsi, themeAnsi, TONE_TOKENS } from "./ansi";

const tick = () => new Promise((r) => setTimeout(r, 0));
const expected = (id: string) => Object.fromEntries(TONE_TOKENS.map((t) => [t, themeTokens(id)[t]]));

afterEach(() => {
    markWindowThemeSettled("omarchy-anduril-bluechip");
    resetThemeAnsi();
    vi.restoreAllMocks();
});

describe("themeAnsi", () => {
    it("reads the nine tokens the transcript uses from the settled theme's table", () => {
        expect(ANSI_TOKENS).toHaveLength(9);
        markWindowThemeSettled("omarchy-anduril-bluechip");
        expect(themeAnsi()).toEqual(expected("omarchy-anduril-bluechip"));
        for (const value of Object.values(themeAnsi())) expect(value).toMatch(/^#[0-9a-f]{6}$/);
    });

    it("is read once however often it is asked, with no computed-style read", () => {
        const spy = vi.spyOn(window, "getComputedStyle");
        const first = themeAnsi();
        for (let i = 0; i < 50; i++) expect(themeAnsi()).toBe(first);
        expect(spy).not.toHaveBeenCalled();
    });

    it("is read again after the theme settles, and an effect that reads it runs again", async () => {
        markWindowThemeSettled("omarchy-anduril-bluechip");
        const seen: string[] = [];
        const dispose = createRoot((d) => {
            createEffect(() => seen.push(themeAnsi()["--term-green"]));
            return d;
        });
        const spy = vi.spyOn(window, "getComputedStyle");
        markWindowThemeSettled("omarchy-white");
        await tick();
        expect(seen).toEqual([expected("omarchy-anduril-bluechip")["--term-green"], expected("omarchy-white")["--term-green"]]);
        expect(seen[0]).not.toBe(seen[1]);
        expect(spy).not.toHaveBeenCalled();
        dispose();
    });

    it("is not read, and nothing is watched, until something asks", async () => {
        const spy = vi.spyOn(window, "getComputedStyle");
        markWindowThemeSettled("omarchy-white");
        await tick();
        expect(spy).not.toHaveBeenCalled();
    });
});
