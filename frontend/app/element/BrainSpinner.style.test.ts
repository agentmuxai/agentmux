// The mark is fixed unless it is told to flip (BrainSpinner's `flip` prop, class `is-flipping`): jsdom runs no CSS, and the
// component tests only see the class, so this compiles the real stylesheet and checks that nothing animates a block
// outside `.is-flipping`, that the fixed mark is at full opacity, and that the flip rules are all behind that class.

import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import * as sass from "sass";
import { describe, expect, it } from "vitest";

const APP = dirname(fileURLToPath(import.meta.url));
const css = sass.compile(join(APP, "BrainSpinner.scss"), { loadPaths: [APP] }).css;

type Rule = { selectors: string[]; body: string };

/** The flat rules of the compiled stylesheet (it has no nested blocks at-rules here): selector list and declarations. */
function rules(source: string): Rule[] {
    const out: Rule[] = [];
    const re = /([^{}]+)\{([^{}]*)\}/g;
    for (let m = re.exec(source); m; m = re.exec(source)) {
        out.push({ selectors: m[1].split(",").map((s) => s.trim()), body: m[2] });
    }
    return out;
}

const all = rules(css);

describe("BrainSpinner's fixed mark", () => {
    it("animates a block only behind .is-flipping", () => {
        const animated = all.filter((r) => /animation-name|animation-duration|will-change:\s*transform/.test(r.body));
        expect(animated.length).toBeGreaterThan(0);
        for (const r of animated) {
            for (const selector of r.selectors) {
                expect(selector, selector).toMatch(/\.brain-spinner\.is-flipping \.logo-box/);
            }
        }
        // Each of the four blocks has its own flip rule, and all four are behind the class.
        expect(all.filter((r) => /animation-name:\s*logo-flip-\d/.test(r.body)).length).toBe(4);
    });

    it("draws the fixed mark at full opacity, and the turning one at 0.9", () => {
        const fixed = all.find((r) => r.selectors.includes(".brain-spinner svg"));
        expect(fixed?.body).toMatch(/opacity:\s*1\b/);
        const turning = all.find((r) => r.selectors.includes(".brain-spinner.is-flipping .logo-boxes"));
        expect(turning?.body).toMatch(/opacity:\s*0\.9/);
    });

    it("fits the box the spinner was given, so a small slot keeps a small centred mark", () => {
        const svg = all.find((r) => r.selectors.includes(".brain-spinner svg"));
        expect(svg?.body).toMatch(/width:\s*100%/);
        expect(svg?.body).toMatch(/height:\s*100%/);
        expect(svg?.body).toMatch(/max-width:\s*64px/);
        expect(svg?.body).toMatch(/max-height:\s*64px/);
    });
});
