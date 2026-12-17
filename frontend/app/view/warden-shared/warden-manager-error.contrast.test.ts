// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * An error line in a manager pane (the Vault's, the Audit's, the Kanban's) must read as an error in every theme (#50370).
 * It was drawn in the theme's warning colour, which is amber in Nord and a dark neutral in White, so an error looked like the
 * help line above it. It takes the theme's error colour and a bar of that colour on its edge. This measures that colour on
 * every bundled theme: it reads on the pane's background at the WCAG floor for text (the bar, a graphic, needs less), and it
 * is not the warning colour. Some themes are monochrome by design (White, Vantablack): their error colour is a neutral, which
 * is why the bar, not the hue, is what tells an error from the help line there.
 */

import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
import { bundledThemeIds, contrast, resolveTheme } from "@/app/element/ui/theme-test-utils";

const chrome = readFileSync(new URL("./warden-manager-chrome.scss", import.meta.url), "utf8");
const AA = 4.5;

describe("the manager panes' error line", () => {
    it("is drawn in the theme's error colour, with a bar of it, not in its warning colour", () => {
        const at = chrome.indexOf(".warden-manager-error {");
        const rule = chrome.slice(at, chrome.indexOf("\n}", at));
        expect(rule).toContain("color: var(--error-text-color)");
        expect(rule).toContain("border-left: 2px solid var(--error-text-color)");
        expect(rule).not.toContain("warning-text-color");
    });

    for (const id of bundledThemeIds()) {
        it(`${id}: reads on the pane's background and is not the warning colour`, () => {
            const theme = resolveTheme(id);
            const [ink, warning, page] = [theme.pick("error-text-color"), theme.pick("warning-text-color"), theme.pick("main-bg-color")];
            expect(ink && warning && page, "the tokens resolve").toBeTruthy();
            expect(contrast(ink!, page!)).toBeGreaterThanOrEqual(AA);
            expect(ink!.join(","), "an error is not drawn as a warning").not.toBe(warning!.join(","));
        });
    }
});
