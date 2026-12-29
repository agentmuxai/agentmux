// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * "Load earlier messages" is an ordinary first item above the rows, so it is never drawn over one (the layout test
 * measures that). Read as text, like NewActivityPill.style.test.ts, so it is checked with no browser too.
 */
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";

const here = dirname(fileURLToPath(import.meta.url));
const css = readFileSync(join(here, "../styles/_document-nodes.scss"), "utf8").replace(/\r\n/g, "\n");

describe("the Load earlier messages box", () => {
    const at = css.indexOf("\n.agent-load-earlier {");
    const rule = css.slice(at, css.indexOf("\n}", at));

    it("is not positioned: it has its own room and scrolls with the rows", () => {
        expect(at).toBeGreaterThanOrEqual(0);
        expect(rule).not.toMatch(/position:/);
        expect(rule).not.toMatch(/(^|\s)height: 0;/);
    });

    it("is not what the browser holds a reader's place by", () => {
        expect(rule).toMatch(/overflow-anchor: none;/);
    });
});
