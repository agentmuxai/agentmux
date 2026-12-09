// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Tests for the loading animation's generator: the stops follow the spin and still lengths, every block ends as it began
// and finishes inside the spin, and the stylesheet partial and the splash in index.html are what the generator writes.

import { readFileSync } from "node:fs";
import { join } from "node:path";
import { describe, expect, it } from "vitest";
import { BLOCKS, INDEX_HTML, KEYFRAMES_SCSS, keyframesCss, keyframesRegion, MARK_SVG, markOf, OUT_SCSS, RUST_TABLE, rustTable, scss, SPIN_S, splashCss, STILL_S, stops, withKeyframes, withSplash } from "./gen-logo-flip.mjs";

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

describe("the generated files", () => {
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
        expect(rust).toContain(`MARK_RGB: [u8; 3] = [${mark.color.join(", ")}]`);
    });

    it("carries each block's stops as fractions of the cycle, in order", () => {
        const rust = readFileSync(RUST_TABLE, "utf8");
        for (const b of BLOCKS) {
            const s = stops(b);
            expect(rust).toContain(`t0: ${Number.isInteger(Number(s.t0) / 100) ? Number(s.t0) / 100 + ".0" : Number(s.t0) / 100}`);
        }
    });
});
