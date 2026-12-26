// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** In a very narrow card (a narrow pane, or a high app zoom) the buttons don't pin over the headline and text.
 *  Component tests don't load SCSS, so this compiles the real stylesheet; where each button lands is measured in
 *  agent-notice-card.layout.test.ts. */

import { join } from "node:path";
import * as sass from "sass";
import { describe, expect, it } from "vitest";

const css = sass.compile(join(__dirname, "agent-notice-card.scss"), { loadPaths: [join(__dirname, "..", "..")] }).css;

describe("the narrow notice card", () => {
    it("puts Stop before the text, the others after it, and pins only Stop's row", () => {
        const narrow = css.slice(css.indexOf("@container (max-width: 280px)"));
        const rule = (selector: string) => narrow.match(new RegExp(`${selector}\\s*\\{([^}]*)\\}`))?.[1] ?? "";
        expect(rule("\\.agent-notice-actions")).toMatch(/display:\s*contents;/);
        expect(rule("\\.agent-notice-body")).toMatch(/order:\s*1;/);
        expect(rule("\\.agent-notice-actions > button")).toMatch(/order:\s*2;/);
        expect(rule("\\.agent-notice-stop")).toMatch(/position:\s*sticky;/);
        expect(rule("\\.agent-notice-stop")).toMatch(/background:\s*var\(--prompt-surface/);
        expect(narrow.match(/position:\s*sticky/g)).toHaveLength(1);
    });
});
