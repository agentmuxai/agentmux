// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * A failed gate mark is the whole line in the task drawer, including the word "failed".
 * The drawer is a side panel, so that line sits on the menu surface. It must read at
 * 4.5:1 there, in every bundled theme and the unthemed window, and the colour must be
 * a theme token. The plain error text is just under 4.5:1 on that surface in several
 * dark themes.
 */

import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
import { bundledThemeIds, contrast, resolveTheme } from "@/app/element/ui/theme-test-utils";

const TEXT_AA = 4.5;
const scss = readFileSync(new URL("./kanban.scss", import.meta.url), "utf8");

/** The theme token `.kanban-gate-marks__failed` paints with. */
function failedMarkToken(source: string): string {
    const at = source.indexOf(".kanban-gate-marks__failed {");
    const rule = source.slice(at, source.indexOf("}", at));
    const named = rule.match(/color:\s*var\(--([a-z0-9-]+)\)/);
    if (!named) throw new Error(`the failed mark colour is not a theme token: ${rule.trim()}`);
    return named[1];
}

describe("a failed gate mark on the drawer", () => {
    it("reads at 4.5:1 on the menu surface in every theme", () => {
        const token = failedMarkToken(scss);
        const failures: string[] = [];
        for (const id of ["default", ...bundledThemeIds()]) {
            const theme = resolveTheme(id);
            const ink = theme.pick(token);
            const surface = theme.pick("menu-bg-color");
            if (!ink || !surface) {
                failures.push(`${id}: ${token} or the menu surface could not be resolved`);
                continue;
            }
            const ratio = contrast(ink, surface);
            if (ratio < TEXT_AA) failures.push(`${id}: ${ratio.toFixed(2)}:1`);
        }
        expect(failures).toEqual([]);
    });
});
