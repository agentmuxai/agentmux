// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Tests for the loading animation's generator: the stops follow the spin and still lengths, every block ends as it began
// and finishes inside the spin, and the stylesheet partial and the splash in index.html are what the generator writes.

import { readFileSync } from "node:fs";
import { join } from "node:path";
import { describe, expect, it } from "vitest";
import { BLOCKS, boxesHtml, boxesModule, DEPTH, facesOf, INDEX_HTML, KEYFRAMES_SCSS, keyframesCss, keyframesRegion, MARK_PX, MARK_SVG, markOf, OUT_BOXES, OUT_SCSS, PERSPECTIVE, RUST_TABLE, rustTable, scss, SPIN_S, splashCss, STILL_S, stops, withKeyframes, withSplash } from "./gen-logo-flip.mjs";

describe("the logo flip's stops", () => {
    it("are percentages of the cycle: the spin is spin / (spin + still) of it", () => {
        for (const b of BLOCKS) {
            const s = stops(b, 1, 2);
            expect(Number(s.t3)).toBeLessThanOrEqual(33.34);
        }
        const wide = stops(BLOCKS[0], 1, 0);
        expect(Number(wide.t3)).toBeCloseTo(84, 5);
    });

    it("move together when either length changes, and the last block still ends inside the spin", () => {
        for (const [spin, still] of [[0.15, 4], [1.5, 0], [0.67, 1.34], [1, 1]]) {
            const share = (spin / (spin + still)) * 100;
            for (const b of BLOCKS) {
                const s = stops(b, spin, still);
                expect(Number(s.t0)).toBeLessThanOrEqual(Number(s.t1));
                expect(Number(s.t1)).toBeLessThan(Number(s.t2));
                expect(Number(s.t2)).toBeLessThan(Number(s.t3));
                expect(Number(s.t3)).toBeLessThanOrEqual(share + 0.01);
            }
        }
    });

    it("give every block a whole number of turns, so it ends as it began", () => {
        for (const b of BLOCKS) expect(b.turn % 360).toBe(0);
    });

    it("write one keyframes rule per block, ending at rest", () => {
        const css = keyframesCss();
        for (let i = 1; i <= BLOCKS.length; i++) expect(css).toContain(`@keyframes logo-flip-${i} {`);
        for (const b of BLOCKS) expect(css).toContain(`${b.turn}deg)`);
    });
});

describe("the boxes", () => {
    const mark = markOf(readFileSync(MARK_SVG, "utf8"));
    const px = (units) => `${Number(((units * MARK_PX) / 512).toFixed(2))}px`;

    it("are thin: one depth, 40 of the mark's 512 units", () => {
        expect(DEPTH).toBe(40);
    });

    it("rest as exactly the flat logo: the turn is about the box's centre, and its two shifts cancel at a whole turn", () => {
        const h = px(DEPTH / 2);
        const stopsOf = [...keyframesCss().matchAll(/transform: ([^;]+);/g)].map((m) => m[1]);
        expect(stopsOf.length).toBeGreaterThan(BLOCKS.length * 3);
        for (const t of stopsOf) {
            expect(t.startsWith(`perspective(${px(PERSPECTIVE)}) translateZ(-${h}) rotate3d(`), t).toBe(true);
            expect(t.endsWith(` translateZ(${h})`), t).toBe(true);
        }
    });

    it("stand where the mark's own rectangles are, on whole pixels", () => {
        const css = splashCss();
        mark.rects.forEach(([x, y, w, hh], i) => {
            expect(css).toContain(`.logo-box:nth-child(${i + 1}) { left: ${px(x)}; top: ${px(y)}; width: ${px(w)}; height: ${px(hh)}; animation-name: logo-flip-${i + 1}; }`);
            for (const v of [x, y, w, hh]) expect((v * MARK_PX) % 512).toBe(0);
        });
    });

    it("have only the faces a turn can show: four for a block that turns on x or y, six for the others, twenty in all", () => {
        expect(BLOCKS.map((b) => facesOf(b).length)).toEqual([4, 4, 6, 6]);
        expect(facesOf(BLOCKS[0])).toEqual(["front", "back", "top", "bottom"]);
        expect(facesOf(BLOCKS[1])).toEqual(["front", "back", "left", "right"]);
        const html = boxesHtml();
        expect(html.match(/class="logo-box"/g)).toHaveLength(4);
        expect(html.match(/<i /g)).toHaveLength(24);
    });

    it("have a slice inside each box, which fills the join between two faces", () => {
        // Each face is antialiased on its own, so two that only meet let the background through along the join.
        const css = splashCss();
        expect(boxesHtml().match(/<div class="logo-box"><i class="face-core"><\/i>/g)).toHaveLength(4);
        expect(css).toContain(".logo-box .face-core { inset: 0; transform: translateZ(-3.75px); backface-visibility: visible; }");
        const rgb = (k) => `rgb(${mark.color.map((c) => Math.round(c * k)).join(", ")})`;
        // Each edge of the slice lies on a side face and can show along it, so it has that side's own shade
        // (top, right, bottom, left).
        expect(css).toContain(`.face-core { background: ${rgb(0.8)}; border: 1px solid; border-color: ${rgb(0.8)} ${rgb(0.55)} ${rgb(0.6)} ${rgb(0.72)}; }`);
    });

    it("show the logo's own colour on the front and the back, and darker sides", () => {
        const css = splashCss();
        const rgb = (k) => `rgb(${mark.color.map((c) => Math.round(c * k)).join(", ")})`;
        expect(css).toContain(rgb(1));
        const shades = [...css.matchAll(/\.face-(top|bottom|left|right) \{ background: rgb\((\d+), (\d+), (\d+)\); \}/g)];
        expect(shades).toHaveLength(4);
        for (const s of shades) expect(Number(s[4])).toBeLessThan(mark.color[2]);
    });
});

describe("the generated files", () => {
    it("the app's boxes are what the generator writes, and the splash draws the same ones", () => {
        expect(readFileSync(OUT_BOXES, "utf8")).toBe(boxesModule());
        const html = readFileSync(INDEX_HTML, "utf8");
        expect(html).toContain(boxesHtml());
        expect(html.match(/class="logo-boxes"/g)).toHaveLength(1);
        expect(html).not.toMatch(/<svg/);
    });

    it("the stylesheet partial is what the generator writes", () => {
        expect(readFileSync(OUT_SCSS, "utf8")).toBe(scss());
    });

    it("the keyframes in app/_keyframes.scss (where the motion gate keeps every @keyframes) are what the generator writes", () => {
        const src = readFileSync(KEYFRAMES_SCSS, "utf8");
        expect(withKeyframes(src)).toBe(src);
        expect(src).toContain(keyframesRegion());
        expect(src.match(/@keyframes logo-flip-1 /g)).toHaveLength(1);
        expect(scss()).not.toContain("@keyframes");
    });

    it("the splash's block in index.html is what the generator writes, and it is the only copy", () => {
        const html = readFileSync(INDEX_HTML, "utf8");
        expect(withSplash(html)).toBe(html);
        expect(html).toContain(splashCss());
        expect(html.match(/@keyframes logo-flip-1 /g)).toHaveLength(1);
        expect(html).toContain(`animation-duration: ${SPIN_S + STILL_S}s;`);
    });

    it("the splash and the app share one cycle and one set of keyframes", () => {
        expect(readFileSync(KEYFRAMES_SCSS, "utf8")).toContain(keyframesCss());
        expect(scss()).toContain(`$logo-flip-cycle: ${SPIN_S + STILL_S}s;`);
        expect(splashCss().replace(/^ {6}/gm, "")).toContain(keyframesCss());
    });
});

describe("the launcher's native splash table", () => {
    it("is what the generator writes, from the same stops and the mark's own svg", () => {
        expect(readFileSync(RUST_TABLE, "utf8")).toBe(rustTable(readFileSync(MARK_SVG, "utf8")));
    });

    it("has one entry per block, the cycle, and the mark's four rects and colour", () => {
        const rust = readFileSync(RUST_TABLE, "utf8");
        expect(rust).toContain(`pub const CYCLE_S: f32 = ${SPIN_S + STILL_S}`);
        expect(rust.match(/Block \{ axis:/g)).toHaveLength(BLOCKS.length);
        const mark = markOf(readFileSync(MARK_SVG, "utf8"));
        expect(mark.rects).toHaveLength(BLOCKS.length);
        expect(rust).toContain(`FACE_RGB: [[u8; 3]; 6] = [\n    [${mark.color.join(", ")}],`);
        expect(rust).toContain(`pub const DEPTH: f32 = ${DEPTH}.0;`);
    });

    it("carries each block's stops as fractions of the cycle, in order", () => {
        const rust = readFileSync(RUST_TABLE, "utf8");
        for (const b of BLOCKS) {
            const s = stops(b);
            expect(rust).toContain(`t0: ${Number.isInteger(Number(s.t0) / 100) ? Number(s.t0) / 100 + ".0" : Number(s.t0) / 100}`);
        }
    });
});
