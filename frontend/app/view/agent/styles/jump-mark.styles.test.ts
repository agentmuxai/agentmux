// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// The mark on the message a jump goes to is the same yellow in every theme, live pane and Agent History.

import { readFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { pathToFileURL } from "node:url";
import * as sass from "sass";
import { describe, expect, it } from "vitest";
import { deriveInk } from "../../../backdrop/ink";
import { scopeVars } from "../../../backdrop/scope";

const app = resolve(__dirname, "../../..");
const read = (path: string) => readFileSync(join(app, path), "utf8").replace(/\r\n/g, "\n");

const css = sass.compile(join(app, "view/agent/agent-view.scss"), {
    importers: [{ findFileUrl: (url) => (url.startsWith("@/") ? pathToFileURL(join(app, "..", url.slice(2))) : null) }],
}).css;
/** Every rule of the pane's styles that draws the mark. */
const marks = [...css.matchAll(/([^{}]*\.agent-jump-target[^{}]*::after)\s*\{([^}]*)\}/g)].map((m) => m[2]);

describe("the jump mark", () => {
    it("is drawn in its own yellow, not in the theme's warning colour", () => {
        expect(marks).toHaveLength(3);
        for (const mark of marks) {
            expect(mark).toContain("inset 0 0 0 var(--jump-mark-outline) var(--jump-mark-edge)");
            expect(mark).toContain("inset 0 0 0 calc(var(--jump-mark-outline) + 2px) var(--jump-mark-color)");
            expect(mark).toContain("inset 0 0 0 calc(var(--jump-mark-outline) + 3px) var(--jump-mark-edge)");
            expect(mark).not.toContain("--warning-color");
        }
    });

    it("has one yellow that no theme recolours", () => {
        const sheets = ["theme.scss", "themes/omarchy/_skin.scss", "themes/omarchy/_generated.scss"].map(read).join("\n");
        expect([...sheets.matchAll(/--jump-mark-color\s*:\s*([^;]+);/g)].map((m) => m[1])).toEqual(["rgb(224, 185, 86)"]);
    });

    it("outlines the yellow with a dark line on each side on light themes only", () => {
        const theme = read("theme.scss");
        const start = theme.indexOf('[data-theme-polarity="light"] {');
        const light = theme.slice(start, theme.indexOf("\n}", start));
        const values = (token: string) => [...theme.matchAll(new RegExp(`${token}\\s*:\\s*([^;]+);`, "g"))].map((m) => m[1]);
        expect(values("--jump-mark-edge-pale")).toEqual(["rgba(0, 0, 0, 0.55)"]);
        expect(values("--jump-mark-edge")).toEqual(["transparent", "var(--jump-mark-edge-pale)"]);
        expect(values("--jump-mark-outline")).toEqual(["0px", "1px"]);
        expect(light).toContain("--jump-mark-edge: var(--jump-mark-edge-pale);");
        expect(light).toContain("--jump-mark-outline: 1px;");
    });

    it("follows a pane's backdrop, not the window's theme, for the dark line", () => {
        const pale = scopeVars(deriveInk("#ffffff"));
        expect([pale["--jump-mark-edge"], pale["--jump-mark-outline"]]).toEqual(["var(--jump-mark-edge-pale)", "1px"]);
        const dark = scopeVars(deriveInk("#101014"));
        expect([dark["--jump-mark-edge"], dark["--jump-mark-outline"]]).toEqual(["transparent", "0px"]);
    });
});
