// The tab-switch cover draws the mark at the startup splash's 96px (tab-switch-cover.scss), while the spinner's base
// rule fits its box up to 64px so a small slot keeps a small mark. jsdom runs no CSS, so this compiles the cover's
// real stylesheet and checks it lifts that cap (task #49770), and the cover animation stays on the compositor
// (task #50236): its own layer and opacity-only fade, never a layout-affecting transition.

import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import * as sass from "sass";
import { describe, expect, it } from "vitest";

const APP = dirname(fileURLToPath(import.meta.url));
const css = sass.compile(join(APP, "tab-switch-cover.scss"), { loadPaths: [APP] }).css;

type Rule = { selectors: string[]; body: string };
function rules(source: string): Rule[] {
    const out: Rule[] = [];
    const re = /([^{}]+)\{([^{}]*)\}/g;
    for (let m = re.exec(source); m; m = re.exec(source)) {
        out.push({ selectors: m[1].split(",").map((s) => s.trim()), body: m[2] });
    }
    return out;
}
const all = rules(css);
const rule = (selector: string) => all.find((r) => r.selectors.includes(selector));

describe("the tab-switch cover's mark", () => {
    it("keeps the splash's 96px size, lifting the spinner's 64px fit cap", () => {
        const svg = rule(".tab-switch-cover .brain-spinner svg");
        expect(svg).toBeDefined();
        expect(svg!.body).toMatch(/width:\s*96px/);
        expect(svg!.body).toMatch(/height:\s*96px/);
        expect(svg!.body).toMatch(/max-width:\s*none/);
        expect(svg!.body).toMatch(/max-height:\s*none/);
    });
});

describe("the tab-switch cover animation", () => {
    it("has its own compositor layer from the start", () => {
        const cover = rule(".tab-switch-cover");
        expect(cover).toBeDefined();
        expect(cover!.body).toMatch(/will-change:\s*opacity/);
        expect(cover!.body).toMatch(/transform:\s*translateZ\(0\)/);
    });

    it("fades opacity only, and transitions nothing while opaque or hidden", () => {
        const cover = rule(".tab-switch-cover")!;
        expect(cover.body).toMatch(/transition-property:\s*none/);
        const fading = rule(".tab-switch-cover.is-fading")!;
        expect(fading.body).toMatch(/transition-property:\s*opacity/);
        expect(fading.body).not.toMatch(/transition-property:\s*all/);
        expect(fading.body).not.toMatch(/width|height|top|left|inset|margin|padding|font-size/);
        const hidden = rule(".tab-switch-cover.is-hidden")!;
        expect(hidden.body).toMatch(/visibility:\s*hidden/);
        expect(hidden.body).toMatch(/pointer-events:\s*none/);
    });
});
