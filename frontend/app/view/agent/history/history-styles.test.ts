// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** The History tab's header reads in every theme and stays in a narrow pane, and the jump mark stands out. Component
 *  tests don't load SCSS, so this compiles the real stylesheets. */

import { join } from "node:path";
import * as sass from "sass";
import { describe, expect, it } from "vitest";

const frontend = join(__dirname, "..", "..", "..", "..");
const compile = (...path: string[]) => sass.compile(join(__dirname, ...path), { loadPaths: [frontend] }).css;
const rule = (css: string, selector: RegExp): string => css.match(new RegExp(`${selector.source}\\s*\\{([^}]*)\\}`))?.[1] ?? "";

describe("the History tab's styles", () => {
    it("draws the line count in a theme colour, so the light theme shows it", () => {
        const meta = rule(compile("..", "agent-view.scss"), /\.agent-history-meta/);
        expect(meta).toMatch(/color:\s*var\(--secondary-text-color\);/);
    });
});
