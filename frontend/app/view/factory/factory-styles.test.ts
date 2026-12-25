// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
// @vitest-environment node

/** The pane's stylesheets compile: one that does not keeps the whole pane from loading, and no render test reads them. */

import { readdirSync } from "node:fs";
import { join } from "node:path";
import * as sass from "sass";
import { describe, expect, it } from "vitest";

describe("the Factory pane's stylesheets", () => {
    const sheets = readdirSync(__dirname).filter((name) => name.endsWith(".scss"));

    it("shows a chart step that is selected as a fill, not as the ring that marks where the factory stops for you", () => {
        const css = sass.compile(join(__dirname, "factory-flow.scss")).css;
        const selected = css.match(/\.ui-button\[aria-pressed=true\] \{([^}]*)\}/)?.[1] ?? "";
        expect(selected).toContain("box-shadow: none");
        expect(selected).toContain("border-color: transparent");
    });

    it.each(sheets)("%s compiles", (name) => {
        expect(() => sass.compile(join(__dirname, name))).not.toThrow();
    });
});
