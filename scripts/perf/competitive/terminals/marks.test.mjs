// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";
import { messageReader } from "./eyes.mjs";
import { brightShare, firstEcho, firstTyped, mainContent } from "./marks.mjs";

const W = 300, H = 160;
/** A dark window with `n` letters after a prompt, a caret behind them and, when asked, a spinner elsewhere. */
function frame(t, { n = 0, prompt = true, ink = 200, spin = 0, win = 1, fill = 10, line = false, clock = 0 } = {}) {
    const px = new Uint8Array(W * H).fill(fill);
    const box = (x, y, w, h, v) => { for (let j = y; j < y + h; j++) for (let i = x; i < x + w; i++) px[j * W + i] = v; };
    if (prompt) box(10, 60, 40, 7, 150);
    for (let k = 0; k < n; k++) { const x = Math.round(54 + k * 4.2); box(x, 62, 3, 1, ink); box(x + 1, 63, 1, 3, ink); box(x, 66, 3, 1, ink); }
    if (prompt) box(Math.round(54 + n * 4.2), 60, 4, 8, 220);
    if (line === "strong") box(54, 68, Math.round(n * 4.2), 1, 255);
    else if (line) for (let x = 54; x < 54 + n * 4.2; x += 3) box(x + (n % 2), 68, 2, 1, 170); // redrawn under the whole word at every letter
    if (clock) box(250, 150, 6, 5, 100 + clock * 20);
    if (spin) box(200 + (spin % 7) * 9, 20, 8, 8, 180);
    return { t, seen: t, win, w: W, h: H, px };
}

describe("the first typed letter", () => {
    it("is the first frame that shows it, not the frame that proved the run", () => {
        const frames = [frame(0, { prompt: false }), frame(100), ...Array.from({ length: 14 }, (_, i) => frame(200 + i * 100, { n: i + 1 }))];
        expect(firstTyped(frames).frame.t).toBe(200);
    });

    it("is found when the first letters were held back and appear together", () => {
        const frames = [frame(0), ...Array.from({ length: 14 }, (_, i) => i + 4).map((n, i) => frame(500 + i * 100, { n }))];
        const got = firstTyped(frames);
        expect(got.frame.t).toBe(500);
    });

    it("is found in a word the app underlines, and beside a clock that ticks in another row", () => {
        const frames = [frame(0), ...Array.from({ length: 9 }, (_, i) => frame(300 + i * 100, { n: i + 1, line: true })), frame(1250, { n: 9, line: true, clock: 1 }), ...Array.from({ length: 6 }, (_, i) => frame(1300 + i * 100, { n: 10 + i, line: true, clock: 1 }))];
        expect(firstTyped(frames).frame.t).toBe(300);
    });

    it("is found in a row where something wider was drawn before", () => {
        const wide = frame(50);
        wide.px.fill(150, 62 * W + 60, 62 * W + 290); // the row painted once to its end
        const frames = [frame(0), wide, ...Array.from({ length: 14 }, (_, i) => frame(200 + i * 100, { n: i + 1 }))];
        expect(firstTyped(frames).frame.t).toBe(200);
    });

    it("is the letter's own time when the app underlines and brightens the word only later", () => {
        const frames = [frame(0), ...Array.from({ length: 16 }, (_, i) => frame(300 + i * 100, { n: i + 1, line: i >= 8 && "strong", ink: i >= 8 ? 250 : 110 }))];
        expect(firstTyped(frames).frame.t).toBe(300);
    });

    it("is not taken from a moving spinner", () => {
        expect(firstTyped(Array.from({ length: 30 }, (_, i) => frame(i * 50, { spin: i + 1 })))).toBeNull();
    });
});

describe("the other marks", () => {
    it("content is the first drawn picture of the window that stays: not a splash, not an empty window", () => {
        const splash = frame(0, { win: 1, n: 40 });
        expect(mainContent([splash, frame(10, { win: 2, prompt: false }), frame(20, { win: 2, n: 40 }), frame(30, { win: 2, n: 41 })]).t).toBe(20);
        expect(mainContent([frame(5, { n: 40 }), frame(10, { n: 41 })]).t).toBe(5);
        expect(mainContent([frame(0, { prompt: false })])).toBeNull();
    });

    it("a window over a third white is the end of the printed file", () => {
        const f = frame(0);
        f.px.fill(255, 0, (W * H) / 2);
        expect(brightShare(f)).toBeGreaterThan(0.33);
        expect(brightShare(frame(0, { n: 10 }))).toBeLessThan(0.05);
    });

    it("reads frames whose bytes arrive in pieces", () => {
        const got = [];
        const read = messageReader((m) => got.push(m));
        const all = Buffer.concat([Buffer.from('{"event":"ready","t":1}\n{"event":"frame","t":2,"w":2,"h":2,"same":false}\n'), Buffer.from([1, 10, 3, 4]), Buffer.from('{"event":"gone","t":3}\n')]);
        for (const b of all) read(Buffer.from([b]));
        expect(got.map((m) => m.event)).toEqual(["ready", "frame", "gone"]);
        expect([...got[1].px]).toEqual([1, 10, 3, 4]);
    });
});

describe("firstEcho", () => {
    // Letters 8 wide, each change box covering the new letter and the caret after it.
    const typing = (from, y) => [0, 1, 2, 3, 4].map((i) => ({ t: from + i * 100, win: 1, x0: 20 + i * 8, x1: 36 + i * 8, y0: y - 9, y1: y }));

    it("takes the letters a terminal showed before its prompt, and otherwise the time at the prompt", () => {
        expect(firstEcho(typing(700, 50), 8, 2300)).toBe(700);
        expect(firstEcho(typing(700, 50).slice(0, 3), 8, 2300)).toBe(2300);
    });
});
