// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** In a very narrow card (a narrow pane, or a high app zoom) the stacked buttons don't pin over the headline and text.
 *  Component tests don't load SCSS, so this compiles the real stylesheet. */

import { join } from "node:path";
import * as sass from "sass";
import { describe, expect, it } from "vitest";

const css = sass.compile(join(__dirname, "agent-notice-card.scss"), { loadPaths: [join(__dirname, "..", "..")] }).css;

describe("the narrow notice card", () => {
    it("lets its stacked buttons scroll with the card", () => {
        const narrow = css.slice(css.indexOf("@container (max-width: 280px)"));
        const actions = narrow.match(/\.agent-notice-actions\s*\{([^}]*)\}/)?.[1] ?? "";
        expect(actions).toMatch(/flex-direction:\s*column;/);
        expect(actions).toMatch(/position:\s*static;/);
        expect(actions).toMatch(/margin-bottom:\s*0;/);
    });
});
