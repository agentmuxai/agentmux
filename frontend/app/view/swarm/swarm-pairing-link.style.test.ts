// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** The Swarm's pairing link wraps inside a narrow pane instead of being cut at its edge. Component tests don't load SCSS, so this
 *  compiles the real stylesheet and checks the rule swarm-pairing-link.tsx relies on. */

import { join } from "node:path";
import * as sass from "sass";
import { describe, expect, it } from "vitest";

const css = sass.compile(join(__dirname, "swarm-view.scss"), { loadPaths: [join(__dirname, "..", "..", "..")] }).css;

describe("the Swarm pairing link's stylesheet", () => {
    it("lets the button's words wrap and shrink with the pane", () => {
        const rule = css.match(/\.swarm-pairing-link \.ui-button\s*\{([^}]*)\}/);
        expect(rule).not.toBeNull();
        expect(rule![1]).toMatch(/white-space:\s*normal;/);
        expect(rule![1]).toMatch(/min-width:\s*0;/);
        expect(rule![1]).toMatch(/max-width:\s*100%;/);
    });

    it("lets the line itself shrink", () => {
        const rule = css.match(/\.swarm-pairing-link\s*\{([^}]*)\}/);
        expect(rule).not.toBeNull();
        expect(rule![1]).toMatch(/min-width:\s*0;/);
    });
});
