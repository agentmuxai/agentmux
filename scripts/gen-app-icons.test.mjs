// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Tests for gen-app-icons.mjs: the SVG reader, the pixel grid of the icon, the PNG and ICO encoders, and that
// every committed icon is what the SVGs draw.

import { readFileSync } from "node:fs";
import { join } from "node:path";
import { inflateSync } from "node:zlib";
import { describe, expect, it } from "vitest";
import { encodeIco, encodePng, outputs, readRects } from "./gen-app-icons.mjs";

const ROOT = join(import.meta.dirname, "..");
const read = (p) => readFileSync(join(ROOT, p), "utf8");

/** Decode an 8-bit RGBA PNG written by encodePng: `{ w, h, at(x, y) -> [r, g, b, a] }`. */
function decode(png) {
    const w = png.readUInt32BE(16);
    const h = png.readUInt32BE(20);
    let idat = Buffer.alloc(0);
    for (let o = 8; o < png.length; ) {
        const len = png.readUInt32BE(o);
        if (png.toString("ascii", o + 4, o + 8) === "IDAT") idat = Buffer.concat([idat, png.subarray(o + 8, o + 8 + len)]);
        o += 12 + len;
    }
    const raw = inflateSync(idat);
    return { w, h, at: (x, y) => [...raw.subarray(y * (w * 4 + 1) + 1 + x * 4, y * (w * 4 + 1) + 1 + x * 4 + 4)] };
}
const out = (path) => outputs().find((o) => o.path === path)?.bytes;

describe("the icon sources", () => {
    it("read as rectangles: each of the four blocks is a dark outline and its colour, flat; the tile source is a tile and four blocks", () => {
        for (const f of ["assets/icon/agentmux-dark.svg", "assets/icon/agentmux-light.svg"]) {
            const rects = readRects(read(f));
            expect(rects).toHaveLength(8);
            for (const r of rects) expect(r.fill).toHaveLength(3);
            for (let i = 0; i < 8; i += 2) expect(rects[i].fill).toEqual([17, 16, 22]); // the outline, then the block's colour
        }
        // The dark-taskbar icon is the dark icon with a white outline: same rectangles, same block colour.
        const bar = readRects(read("assets/icon/agentmux-dark-taskbar.svg"));
        const dark = readRects(read("assets/icon/agentmux-dark.svg"));
        expect(bar.map((r, i) => (i % 2 === 0 ? { ...r, fill: [255, 255, 255] } : r))).toEqual(bar);
        expect(bar.map((r) => ({ ...r, fill: 0 }))).toEqual(dark.map((r) => ({ ...r, fill: 0 })));
        for (let i = 1; i < 8; i += 2) expect(bar[i].fill).toEqual(dark[i].fill);
        expect(readRects(read("assets/icon/agentmux-tile.svg"))).toHaveLength(5);
        expect(() => readRects('<svg><rect width="4" height="4" fill="url(#g)"/></svg>')).toThrow(/fill/);
    });

    it("sit on the 16 px grid: the outer edge of every block is a whole pixel at 16 px, and the colour is the outline's ring inside it", () => {
        for (const f of ["assets/icon/agentmux-dark.svg", "assets/icon/agentmux-light.svg", "assets/icon/agentmux-dark-taskbar.svg"]) {
            const rects = readRects(read(f));
            for (let i = 0; i < rects.length; i += 2) {
                const [outer, inner] = [rects[i], rects[i + 1]];
                for (const v of [outer.x, outer.y, outer.w, outer.h]) expect(v % 32).toBe(0);
                expect([inner.x - outer.x, inner.y - outer.y, outer.w - inner.w, outer.h - inner.h]).toEqual([12, 12, 24, 24]);
            }
        }
        for (const r of readRects(read("assets/icon/agentmux-tile.svg"))) for (const v of [r.x, r.y, r.w, r.h]) expect(v % 32).toBe(0);
    });

    it("reach the canvas edges: the blocks span the whole 512 grid, with the gaps between them", () => {
        const outer = readRects(read("assets/icon/agentmux-dark.svg")).filter((_, i) => i % 2 === 0);
        expect(Math.min(...outer.map((r) => r.x))).toBe(0);
        expect(Math.min(...outer.map((r) => r.y))).toBe(0);
        expect(Math.max(...outer.map((r) => r.x + r.w))).toBe(512);
        expect(Math.max(...outer.map((r) => r.y + r.h))).toBe(512);
    });
});

describe("drawing", () => {
    it("at 16 px the dark icon is bare blocks to the edges, the gaps are transparent and the outline is a thin dark ring", () => {
        const img = decode(out("assets/linux/icons/hicolor/16x16/apps/agentmux.png"));
        expect(img.at(0, 0)[3]).toBe(255); // the bar reaches the corner
        expect(img.at(15, 0)[3]).toBe(255);
        expect(img.at(3, 10)).toEqual([107, 130, 222, 255]); // inside the tall block
        expect(img.at(7, 10)[3]).toBe(0); // the gap between the columns (2 px)
        expect(img.at(8, 10)[3]).toBe(0);
        expect(img.at(3, 3)[3]).toBe(0); // the gap under the bar
        expect(img.at(12, 10)[3]).toBe(0); // the gap between the two right blocks (rows 9 to 12)
    });

    it("keeps the same layout at 48 px (3 px per 32 units)", () => {
        const img = decode(out("packaging/msix/assets/Square44x44Logo.targetsize-48_altform-unplated.png"));
        expect(img.at(24, 4)).toEqual([107, 130, 222, 255]); // the bar
        expect(img.at(0, 0)).toEqual([255, 255, 255, 255]); // the white outline of the dark-taskbar icon, a little more than a pixel
        expect(img.at(24, 12)[3]).toBe(0); // the gap under the bar (rows 9 to 14)
        expect(img.at(23, 30)[3]).toBe(0); // the gap between the columns
    });

    it("the light icon is the same shape in the deeper colour, still bare", () => {
        const img = decode(out("packaging/msix/assets/Square44x44Logo.targetsize-32_altform-lightunplated.png"));
        expect(img.at(6, 20)).toEqual([75, 95, 207, 255]);
        expect(img.at(15, 20)[3]).toBe(0);
        expect(img.at(16, 2)).toEqual([75, 95, 207, 255]);
    });

    it("the macOS icon keeps Apple's rounded template tile with the blocks inside it (macOS 26 plates a bare icon)", () => {
        const img = decode(out("assets/macos/agentmux-1024.png"));
        expect(img.at(0, 0)[3]).toBe(0); // the template leaves the canvas corner clear
        expect(img.at(512, 512)).toEqual([17, 16, 22, 255]); // the dark tile
        expect(img.at(512, 250)).toEqual([107, 130, 222, 255]); // the bar, inside the tile
    });

    it("the tile and the Store logos keep the opaque tile, and so does the apple-touch icon (iOS puts transparent pixels on black)", () => {
        for (const p of ["packaging/msix/assets/Square150x150Logo.png", "assets/icon/web/apple-touch-icon-180.png"]) {
            const img = decode(out(p));
            expect(img.at(0, 0)).toEqual([17, 16, 22, 255]);
        }
    });

    it("the web favicon is one icon, with no colour-scheme switch", () => {
        const svg = out("assets/icon/web/favicon.svg").toString();
        expect(svg).not.toMatch(/<style|prefers-color-scheme/);
        expect(readRects(svg)).toEqual(readRects(read("assets/icon/agentmux-dark.svg")));
    });

    it("the menu-bar glyph is black ink on transparent, 36 x 36", () => {
        const img = decode(out("crates/launcher/resources/menubar-template.png"));
        expect([img.w, img.h]).toEqual([36, 36]);
        expect(img.at(0, 0)[3]).toBe(0);
        expect(img.at(4, 4)).toEqual([0, 0, 0, 255]);
    });

    it("the Wide logo is the square icon centred on a transparent canvas", () => {
        const img = decode(out("packaging/msix/assets/Wide310x150Logo.png"));
        expect([img.w, img.h]).toEqual([310, 150]);
        expect(img.at(0, 75)[3]).toBe(0);
        expect(img.at(155, 75)[3]).toBe(255);
    });
});

describe("the mark the app draws for itself", () => {
    it("the splash PNG is the four blocks alone on a transparent 256 px canvas (the size build.rs reads)", () => {
        const img = decode(out("crates/launcher/resources/logo.png"));
        expect([img.w, img.h]).toEqual([256, 256]);
        expect(img.at(0, 0)[3]).toBe(0); // no tile
        expect(img.at(128, 48)).toEqual([107, 130, 222, 255]); // the bar
        expect(img.at(128, 160)[3]).toBe(0); // the gap between the two columns
        expect(img.at(60, 160)).toEqual([107, 130, 222, 255]); // the tall block
    });

    it("the SVG is the tiled icon's four blocks, and index.html's pre-splash inlines the same rectangles", () => {
        const svg = out("frontend/app/asset/logo-mark.svg").toString();
        expect(readRects(svg)).toEqual(readRects(read("assets/icon/agentmux-tile.svg")).slice(1));
        const html = read("index.html");
        const splash = html.slice(html.indexOf('<div id="startup-loading">'), html.indexOf('id="startup-loading-headline"'));
        expect(readRects(splash)).toEqual(readRects(svg));
    });
});

describe("encoding", () => {
    it("an ICO lists each image with its size, PNG inside", () => {
        const ico = out("crates/cef/resources/win/agentmux.ico");
        expect(ico.readUInt16LE(2)).toBe(1);
        const n = ico.readUInt16LE(4);
        expect(n).toBe(6);
        const sizes = [];
        for (let i = 0; i < n; i++) {
            sizes.push(ico[6 + 16 * i] || 256);
            const off = ico.readUInt32LE(6 + 16 * i + 12);
            expect(ico.subarray(off, off + 4)).toEqual(Buffer.from([0x89, 0x50, 0x4e, 0x47]));
        }
        expect(sizes).toEqual([16, 24, 32, 48, 64, 256]);
        expect(encodeIco([]).length).toBe(6);
    });

    it("a PNG has its signature, and its pixels read back", () => {
        const png = encodePng({ w: 2, h: 1, px: new Float64Array([1, 0, 0, 1, 0, 0, 0, 0]) });
        expect(png.subarray(0, 8)).toEqual(Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]));
        expect(decode(png).at(0, 0)).toEqual([255, 0, 0, 255]);
        expect(decode(png).at(1, 0)[3]).toBe(0);
    });
});

describe("committed files", () => {
    it("every icon in the repo is what the SVGs draw (run node scripts/gen-app-icons.mjs)", () => {
        const stale = outputs()
            .filter((o) => !readFileSync(join(ROOT, o.path)).equals(o.bytes))
            .map((o) => o.path);
        expect(stale).toEqual([]);
    });
});
