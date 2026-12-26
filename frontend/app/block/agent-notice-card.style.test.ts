// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** In a card too narrow for its buttons on one row they don't pin over the headline and text: one row of them does.
 *  Component tests don't load SCSS, so this compiles the real stylesheet; where each button lands is measured in
 *  agent-notice-card.layout.test.ts. */

import { join } from "node:path";
import * as sass from "sass";
import { describe, expect, it } from "vitest";

const css = sass.compile(join(__dirname, "agent-notice-card.scss"), { loadPaths: [join(__dirname, "..", "..")] }).css;

/** The rules of the container query that starts with `query` and pins a row. */
function pinning(query: string): { all: string; rule: (selector: string) => string } {
    const all = css.split(/(?=^@container )/m).filter((part) => part.startsWith(`@container ${query}`) && part.includes("sticky")).join("\n");
    return { all, rule: (selector) => all.match(new RegExp(`${selector}\\s*\\{([^}]*)\\}`))?.[1] ?? "" };
}

describe("the notice card, too narrow for its buttons on one row", () => {
    it("narrow: puts Stop before the text, the others after it, and pins only Stop's row", () => {
        const { all, rule } = pinning("(max-width: 280px)");
        expect(rule("\\.agent-notice-actions")).toMatch(/display:\s*contents;/);
        expect(rule("\\.agent-notice-body")).toMatch(/order:\s*1;/);
        expect(rule("\\.agent-notice-always,\\s*\\.agent-notice-now")).toMatch(/order:\s*2;/);
        expect(rule("\\.agent-notice-stop")).toMatch(/position:\s*sticky;/);
        expect(rule("\\.agent-notice-stop")).toMatch(/background:\s*var\(--prompt-surface/);
        expect(all.match(/position:\s*sticky/g)).toHaveLength(1);
    });

    it("middling: pins the row with Stop, and the text is what gives way", () => {
        const { all, rule } = pinning("(min-width: 280.02px) and (max-width: 560px)");
        expect(rule("\\.agent-notice-pinned")).toMatch(/position:\s*sticky;/);
        expect(rule("\\.agent-notice-body")).toMatch(/overflow-y:\s*auto;/);
        expect(all.match(/position:\s*sticky/g)).toHaveLength(1);
    });
});
