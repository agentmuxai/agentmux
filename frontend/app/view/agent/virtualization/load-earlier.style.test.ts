// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * "Load earlier messages" sits above the first row, which in Agent History is a date divider: it needs a height of
 * its own, or the two are drawn over each other. The stylesheet is read as text, like NewActivityPill.style.test.ts.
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

    it("takes its own room above the first row, and stays at the top", () => {
        expect(at).toBeGreaterThanOrEqual(0);
        expect(rule).toMatch(/position: sticky;/);
        expect(rule).not.toMatch(/(^|\s)height: 0;/);
    });
});
