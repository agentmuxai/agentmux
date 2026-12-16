// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// A selector in the Dreams controls never grows past the pane: a long label (an agent's name, the long mode) is cut inside the
// selector, not the selector run past the pane's edge at a narrow width or a high zoom. The stylesheet is what holds it.

import { join } from "node:path";
import * as sass from "sass";
import { describe, expect, it } from "vitest";

const css = sass.compile(join(__dirname, "dreams-manager.scss")).css;

describe("Dreams controls selectors", () => {
    it("are held to the width of their row", () => {
        const at = css.indexOf(".dreams-control-row select {");
        expect(at, "the rule is in the stylesheet").toBeGreaterThan(-1);
        const body = css.slice(at, css.indexOf("}", at));
        expect(body).toContain("max-width: 100%");
        expect(body).toContain("min-width: 0");
    });
});
