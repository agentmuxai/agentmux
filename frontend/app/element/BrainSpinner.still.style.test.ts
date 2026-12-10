// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// A pane's loading cover shows the mark solid and still (BrainSpinner's `still` prop, class `is-still`). jsdom runs no
// CSS, and the component tests only see the class, so this compiles the real stylesheet and checks the rules that make
// the mark still: no animation on any block, full opacity, and a selector that outranks the per-block flip rules
// whatever order they come in.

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

/** (classes and pseudo-classes, elements) of a compound selector: enough to order two rules on the same elements. */
function specificity(selector: string): [number, number] {
    const classes = (selector.match(/\.[\w-]+|:[\w-]+(\([^)]*\))?/g) ?? []).filter((s) => !s.startsWith("::")).length;
    const elements = (selector.replace(/\.[\w-]+|:[\w-]+(\([^)]*\))?|[>+~]/g, " ").match(/\b[a-z][\w-]*\b/gi) ?? []).length;
    return [classes, elements];
}

const higher = (a: [number, number], b: [number, number]): boolean => a[0] > b[0] || (a[0] === b[0] && a[1] > b[1]);

const all = rules(css);
const stillRects = all.filter((r) => r.selectors.some((s) => /\.is-still svg rect/.test(s)));
const flipRules = all.filter((r) => r.selectors.some((s) => /^\.brain-spinner svg rect:nth-of-type\(\d\)$/.test(s)));

describe("BrainSpinner's still mark (the pane loading cover)", () => {
    it("stops every block: no animation, and no layer kept for one", () => {
        expect(stillRects.length).toBeGreaterThan(0);
        const body = stillRects.map((r) => r.body).join(";");
        expect(body).toMatch(/animation:\s*none/);
        expect(body).toMatch(/will-change:\s*auto/);
    });

    it("draws the mark at full opacity, not the turning mark's 0.9", () => {
        const still = all.find((r) => r.selectors.includes(".brain-spinner.is-still svg"));
        expect(still?.body).toMatch(/opacity:\s*1\b/);
        const turning = all.find((r) => r.selectors.includes(".brain-spinner svg"));
        expect(turning?.body).toMatch(/opacity:\s*0\.9/);
    });

    it("fits the box the spinner was given, so a small slot keeps a small centred mark", () => {
        const svg = all.find((r) => r.selectors.includes(".brain-spinner svg"));
        expect(svg?.body).toMatch(/width:\s*100%/);
        expect(svg?.body).toMatch(/height:\s*100%/);
        expect(svg?.body).toMatch(/max-width:\s*64px/);
        expect(svg?.body).toMatch(/max-height:\s*64px/);
    });

    it("outranks each block's flip rule, so the order of the rules does not matter", () => {
        expect(flipRules.length).toBe(4);
        const stillSelector = stillRects.flatMap((r) => r.selectors).find((s) => s.includes(":nth-of-type(n)"));
        expect(stillSelector).toBeDefined();
        for (const flip of flipRules) {
            expect(flip.body).toMatch(/animation-name:\s*logo-flip-\d/);
            expect(higher(specificity(stillSelector as string), specificity(flip.selectors[0]))).toBe(true);
        }
    });
});
