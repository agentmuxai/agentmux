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

    it.each(sheets)("%s compiles", (name) => {
        expect(() => sass.compile(join(__dirname, name))).not.toThrow();
    });
});
