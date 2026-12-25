// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The words above the harness cards on New agent are small body text, so their colour has to reach 4.5:1 in every
 * bundled theme, on the window and on a panel. The bold words take the full text colour and a heavier weight: in
 * several themes the two colours are close, so it is the weight that keeps them standing out.
 */

import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
import { bundledThemeIds, contrast, resolveTheme } from "@/app/element/ui/theme-test-utils";

const TEXT_AA = 4.5;

const scss = readFileSync(new URL("./_picker.scss", import.meta.url), "utf8");
const rule = scss.split(".agent-picker-templates-intro {")[1] ?? "";
const token = rule.match(/^\s*color:\s*var\(--([\w-]+)\);/m)?.[1] ?? "";

describe("the New agent intro's words", () => {
    it("take a theme colour as it is, not a faded one", () => {
        expect(rule.match(/^\s*color:\s*(.*);/m)?.[1]).toBe("var(--secondary-text-color)");
    });

    it("keep their bold words heavier, in the full text colour", () => {
        expect(rule).toMatch(/strong \{\s*font-weight: 600;\s*color: var\(--main-text-color\);/);
    });

    for (const id of ["default", ...bundledThemeIds()]) {
        it(`read at 4.5:1 in ${id}`, () => {
            const theme = resolveTheme(id);
            const words = theme.pick(token)!;
            expect(words, `--${token} in ${id}`).toBeTruthy();
            for (const surface of ["main-bg-color", "modal-bg-color"]) {
                expect(contrast(words, theme.pick(surface)!), `on ${surface}`).toBeGreaterThanOrEqual(TEXT_AA);
            }
        });
    }
});

describe("the quiet one-line hint under them (Omarchy)", () => {
    it("takes the same theme colour, so it reads at 4.5:1 too", () => {
        const hint = scss.split(".agent-picker-templates-hint {")[1]?.split("}")[0] ?? "";
        expect(hint.match(/^\s*color:\s*(.*);/m)?.[1]).toBe(`var(--${token})`);
    });
});
