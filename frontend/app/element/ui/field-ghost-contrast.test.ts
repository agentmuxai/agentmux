// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The ghost text of a compact Field is the shared placeholder token (ui.scss `--ghost-text-color: var(--placeholder-text-color)`)
 * at full strength: each theme derives it from its muted text pulled toward the surface as far as AA allows, so a hint
 * stays quieter than typed text and still reads WCAG AA, 4.5:1, on the two surfaces a form sits on (the window and a
 * panel), in every bundled theme, the Omarchy palettes included once they are added (the test lists the theme files).
 * Rules: .claude/skills/ui-form-fields.
 */

import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
import { bundledThemeIds, contrast, resolveTheme } from "./theme-test-utils";

const TEXT_AA = 4.5;
const scss = readFileSync(new URL("./ui.scss", import.meta.url), "utf8");

describe("a compact Field's ghost text", () => {
    it("is the shared placeholder token, at full strength", () => {
        expect(scss).toMatch(/--ghost-text-color:\s*var\(--placeholder-text-color\);/);
        expect(scss).toMatch(/\.ui-field--ghosted :is\(input, textarea\)::placeholder \{\s*color: var\(--ghost-text-color\);\s*opacity: 1;/);
    });

    it("reads at 4.5:1 on the window and on a panel, in every bundled theme", () => {
        const failures: string[] = [];
        for (const id of ["default", ...bundledThemeIds()]) {
            const theme = resolveTheme(id);
            const ghost = theme.pick("placeholder-text-color");
            const surfaces = { window: theme.pick("main-bg-color"), panel: theme.pick("modal-bg-color") };
            if (!ghost || !surfaces.window || !surfaces.panel) {
                failures.push(`${id}: a token could not be resolved`);
                continue;
            }
            for (const [name, surface] of Object.entries(surfaces)) {
                const ratio = contrast(ghost, surface!);
                if (ratio < TEXT_AA) failures.push(`${id} on the ${name}: ${ratio.toFixed(2)}`);
            }
        }
        expect(failures).toEqual([]);
    });
});
