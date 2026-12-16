// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// A confirm panel's buttons wrap a long label inside the button, so a button never grows wider than a narrow panel
// (a 260px pane at 200% zoom cut the left edge of "Turn on lessons" off). The stylesheet is what holds it.

import { join } from "node:path";
import * as sass from "sass";
import { describe, expect, it } from "vitest";

const css = sass.compile(join(__dirname, "confirm-panel.scss")).css;

function rule(selector: string): string {
    const at = css.indexOf(`${selector} {`);
    expect(at, `${selector} is in the stylesheet`).toBeGreaterThan(-1);
    return css.slice(at, css.indexOf("}", at));
}

describe("confirm panel buttons", () => {
    it("let a long label wrap and stay inside the panel", () => {
        const body = rule(".ui-confirm-panel__actions > .ui-button");
        expect(body).toContain("white-space: normal");
        expect(body).toContain("max-width: 100%");
        expect(body).toContain("min-width: 0");
    });
});
