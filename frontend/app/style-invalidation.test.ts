// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * A style rule must not be an attribute selector on `class` (`[class]`, `[class*="x"]`, `[class^=…]`). The browser
 * then has to consider every change of the class attribute on every element in the page as one that can change what
 * the rule matches, and recalculates that element's whole subtree for it: one rule in modal.scss (`.modal-panel-body[class] > *`)
 * made each tool block that expanded or collapsed in a busy agent pane recalculate up to 16,000 elements (hundreds of
 * milliseconds a time, and the biggest part of the style work of a pane that streams). Use a class name; to raise a
 * rule's specificity repeat the class (`.a.a`).
 */

import { readdirSync, readFileSync } from "node:fs";
import { join, relative } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";

const FRONTEND = fileURLToPath(new URL("..", import.meta.url));

function styleFiles(dir: string, out: string[] = []): string[] {
    for (const entry of readdirSync(dir, { withFileTypes: true })) {
        if (entry.name === "node_modules" || entry.name.startsWith(".")) continue;
        const path = join(dir, entry.name);
        if (entry.isDirectory()) styleFiles(path, out);
        else if (/\.(scss|css)$/.test(entry.name)) out.push(path);
    }
    return out;
}

const withoutComments = (src: string): string => src.replace(/\/\*[\s\S]*?\*\//g, "").replace(/(^|[^:])\/\/.*$/gm, "$1");

describe("style rules", () => {
    it("have no attribute selector on `class`", () => {
        const found: string[] = [];
        for (const file of styleFiles(FRONTEND)) {
            const lines = withoutComments(readFileSync(file, "utf8")).split("\n");
            lines.forEach((line, i) => {
                if (/\[\s*class\s*([~|^$*]?=[^\]]*)?\]/.test(line)) found.push(`${relative(FRONTEND, file)}:${i + 1}: ${line.trim()}`);
            });
        }
        expect(found).toEqual([]);
    });

    it("keeps the compact modal body's min-width rule at the specificity it had, with a repeated class", () => {
        const modal = withoutComments(readFileSync(join(FRONTEND, "app/element/modal.scss"), "utf8"));
        expect(modal).toMatch(/\.modal-panel-body\.modal-panel-body\s*>\s*\*/);
    });
});
