// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Omarchy rounds nothing, pills and tags included (the operator's call on the look check of the Omarchy themes): the skin squares
 * every text chip and count badge, and only those. Each class in the skin's list must still exist in a stylesheet and still be
 * round there (so a renamed chip drops out of the list loudly, and a chip squared in its own sheet is not listed twice); the
 * shapes that stay round (status dots, switches' thumbs and so on) are not in the list.
 */
import { readFileSync, readdirSync, statSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";

const APP = new URL("../", import.meta.url);
const skin = readFileSync(new URL("themes/omarchy/_skin.scss", APP), "utf8").replace(/\r\n/g, "\n");

function scssFiles(dir: string): string[] {
    return readdirSync(dir).flatMap((name) => {
        const p = join(dir, name);
        return statSync(p).isDirectory() ? scssFiles(p) : p.endsWith(".scss") ? [p] : [];
    });
}

const block = /:root\[data-skin="omarchy"\] \{\n([^{]+)\{\n\s*border-radius: 0;/.exec(skin.slice(skin.indexOf("Pills, tags and chips")));
const chips = (block?.[1] ?? "").split(",").map((s) => s.trim().replace(/^\./, "")).filter(Boolean);

describe("the Omarchy skin squares the text chips", () => {
    it("has the list", () => {
        expect(chips.length).toBeGreaterThan(10);
        expect(chips).toEqual(expect.arrayContaining(["ui-pill", "ui-tag", "kanban-needs-badge", "kanban-section-bar__link", "agent-session-outcome-label"]));
    });

    it("names only classes that a stylesheet still defines with a round corner", () => {
        const sheets = scssFiles(fileURLToPath(APP)).filter((f) => !f.includes("_skin.scss"));
        const all = sheets.map((f) => readFileSync(f, "utf8")).join("\n");
        for (const c of chips) {
            const name = c.replace(/[-_]/g, "[-_]");
            const re = new RegExp(String.raw`\.${name}\b[^{]*\{[^}]*border-radius:\s*var\(--radius-full\)`);
            expect(re.test(all), `.${c} is defined with border-radius: var(--radius-full)`).toBe(true);
        }
    });

    it("leaves the shapes that stay round alone", () => {
        for (const c of ["ui-status-dot", "ui-switch", "ui-switch-thumb", "atlas-node__dot", "token-usage-indicator-dot"]) {
            expect(chips, c).not.toContain(c);
        }
    });
});
