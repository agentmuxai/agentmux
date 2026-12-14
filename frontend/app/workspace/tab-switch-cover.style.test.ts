// The tab-switch cover draws the mark at the startup splash's 96px (tab-switch-cover.scss), while the spinner's base
// rule (BrainSpinner.scss) now fits its box up to 64px so a small slot keeps a small mark. jsdom runs no CSS, so this
// compiles the cover's real stylesheet and checks it lifts that cap (task #49770).

import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import * as sass from "sass";
import { describe, expect, it } from "vitest";

const APP = dirname(fileURLToPath(import.meta.url));
const css = sass.compile(join(APP, "tab-switch-cover.scss"), { loadPaths: [APP] }).css;

describe("the tab-switch cover's mark", () => {
    it("keeps the splash's 96px size, lifting the spinner's 64px fit cap", () => {
        const rule = /([^{}]*\.brain-spinner svg[^{}]*)\{([^{}]*)\}/.exec(css);
        expect(rule).not.toBeNull();
        const body = rule![2];
        expect(body).toMatch(/width:\s*96px/);
        expect(body).toMatch(/height:\s*96px/);
        expect(body).toMatch(/max-width:\s*none/);
        expect(body).toMatch(/max-height:\s*none/);
    });
});
