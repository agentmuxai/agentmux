// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// Faults seen in the macOS and Linux looks, held by the styles that fix them.

import { readFileSync } from "node:fs";
import { join } from "node:path";
import { describe, expect, it } from "vitest";

const read = (path: string) => readFileSync(join(__dirname, path), "utf8").replace(/\r\n/g, "\n");
/** The body of the first rule whose selector line is exactly `selector`, up to its closing brace. */
const rule = (scss: string, selector: string) => {
    const lines = scss.split("\n");
    const start = lines.findIndex((l) => l.trim() === `${selector} {`);
    if (start < 0) return "";
    const indent = lines[start].indexOf(selector);
    const end = lines.findIndex((l, i) => i > start && l === `${" ".repeat(indent)}}`);
    return lines.slice(start + 1, end).join("\n");
};

describe("the bottom of Agent History", () => {
    it("writes the line count in the theme's secondary text colour, so a light theme can read it", () => {
        const meta = rule(read("../agent-view.scss"), ".agent-history-meta");
        expect(meta).toContain("color: var(--secondary-text-color);");
        expect(meta).not.toContain("rgba(");
    });

    it("lets the session select shrink to a narrow or zoomed pane", () => {
        const select = rule(read("./history-navigator.scss"), "select");
        expect(select).toContain("max-width: min(28em, 100%);");
        expect(select).toContain("min-width: 0;");
    });
});

describe("the jump mark on a human's message", () => {
    it("lines the yellow ring with the message box's own text colour, which contrasts with its fill in every theme", () => {
        const mark = rule(read("../styles/_human-turn.scss"), ".agent-document-row.agent-jump-target:has(.agent-user-message)::after");
        expect(mark).toContain("box-shadow:");
        expect(mark).toContain("inset 0 0 0 calc(var(--jump-mark-outline) + 2px) var(--jump-mark-color)");
        expect(mark).toContain("inset 0 0 0 calc(var(--jump-mark-outline) + 4px) var(--human-turn-fg)");
    });
});
