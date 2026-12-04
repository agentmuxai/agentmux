// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Tests for gen-app-icons.mjs: the SVG reader, the pixel grid of the icon, the PNG and ICO encoders, and that
// every committed icon is what the SVG draws.

import { existsSync, readFileSync } from "node:fs";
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

describe("the icon source", () => {
    it("is one tile and four flat blocks of one colour, and the bare, outlined and light sources are gone", () => {
        const rects = readRects(read("assets/icon/agentmux-tile.svg"));
        expect(rects).toHaveLength(5);
        expect(rects[0]).toMatchObject({ x: 0, y: 0, w: 512, h: 512, fill: [17, 16, 22] });
        for (const r of rects.slice(1)) expect(r.fill).toEqual([107, 130, 222]);
        for (const f of ["agentmux-dark.svg", "agentmux-light.svg", "agentmux-dark-taskbar.svg"]) expect(existsSync(join(ROOT, "assets/icon", f))).toBe(false);
        expect(() => readRects('<svg><rect width="4" height="4" fill="url(#g)"/></svg>')).toThrow(/fill/);
    });

    it("is drawn with the browser's default edges wherever it is shown at a CSS size: crispEdges would snap each edge on its own at a fractional zoom and make the gaps 2 or 3 px", () => {
        for (const path of ["assets/icon/agentmux-tile.svg", "frontend/app/asset/logo-mark.svg", "assets/icon/web/favicon.svg", "frontend/app/window/logo-menu.tsx", "index.html"]) {
            expect(read(path), path).not.toMatch(/crispEdges/);
        }
    });

    it("sits on the 16 px grid: every edge is a multiple of 32 units, so a whole pixel at 16, 32 and 48 px", () => {
        for (const r of readRects(read("assets/icon/agentmux-tile.svg"))) for (const v of [r.x, r.y, r.w, r.h]) expect(v % 32).toBe(0);
    });

    it("gives the bar and the two right-hand blocks one thickness, and every gap one width", () => {
        const [, bar, tall, rightTop, rightBottom] = readRects(read("assets/icon/agentmux-tile.svg"));
        expect([bar.h, rightTop.h, rightBottom.h]).toEqual([128, 128, 128]);
        const gap = 32;
        expect(tall.y - (bar.y + bar.h)).toBe(gap); // under the bar
        expect(rightTop.y - (bar.y + bar.h)).toBe(gap);
        expect(rightBottom.y - (rightTop.y + rightTop.h)).toBe(gap); // between the right blocks
        expect(rightTop.x - (tall.x + tall.w)).toBe(gap); // between the columns
        // The margin is one width all round: the blocks span 32 to 480 both ways.
        expect([bar.x, bar.y, bar.x + bar.w, tall.y + tall.h, rightBottom.y + rightBottom.h, rightBottom.x + rightBottom.w]).toEqual([32, 32, 480, 480, 480, 480]);
    });
});

describe("drawing", () => {
    const TILE = [17, 16, 22, 255];
    const MARK = [107, 130, 222, 255];

    it("at 16 px the icon is the dark tile with four blocks, and every edge is a whole pixel", () => {
        const img = decode(out("assets/linux/icons/hicolor/16x16/apps/agentmux.png"));
        expect(img.at(0, 0)).toEqual(TILE); // the margin
        expect(img.at(8, 2)).toEqual(MARK); // the bar (rows 1 to 4)
        expect(img.at(1, 1)).toEqual(MARK);
        expect(img.at(14, 4)).toEqual(MARK);
        expect(img.at(3, 5)).toEqual(TILE); // the gap under the bar (1 px)
        expect(img.at(3, 10)).toEqual(MARK); // the tall block (columns 1 to 7)
        expect(img.at(8, 10)).toEqual(TILE); // the gap between the columns (1 px)
        expect(img.at(12, 7)).toEqual(MARK); // the right top block (rows 6 to 9)
        expect(img.at(12, 10)).toEqual(TILE); // the gap between the two right blocks (1 px)
        expect(img.at(12, 13)).toEqual(MARK); // the right bottom block (rows 11 to 14)
        expect(img.at(15, 15)).toEqual(TILE);
    });

    it("keeps the same layout at 48 px (3 px per 32 units), for the dark taskbar and the light one alike", () => {
        for (const alt of ["unplated", "lightunplated"]) {
            const img = decode(out(`packaging/msix/assets/Square44x44Logo.targetsize-48_altform-${alt}.png`));
            expect(img.at(24, 10)).toEqual(MARK); // the bar (rows 3 to 14)
            expect(img.at(24, 16)).toEqual(TILE); // the gap under the bar (rows 15 to 17)
            expect(img.at(24, 30)).toEqual(TILE); // the gap between the columns (columns 24 to 26)
            expect(img.at(30, 24)).toEqual(MARK); // the right column
        }
    });

    it("the Windows icons, the light one included, are one picture, and the hicolor, tray and web icons draw the same tile", () => {
        expect(out("crates/cef/resources/win/agentmux-light.ico").equals(out("crates/cef/resources/win/agentmux.ico"))).toBe(true);
        for (const p of ["assets/favicon-150x150.png", "assets/icon/web/favicon-32.png", "frontend/app/asset/agentmux-icon.png"]) {
            const img = decode(out(p));
            expect(img.at(0, 0)).toEqual(TILE);
        }
    });

    it("the macOS icon is Apple's rounded template tile with the blocks inside it, clear of the curve", () => {
        const img = decode(out("assets/macos/agentmux-1024.png"));
        expect(img.at(0, 0)[3]).toBe(0); // the template leaves the canvas corner clear
        expect(img.at(512, 600)).toEqual(TILE); // the dark tile (the gap between the columns)
        expect(img.at(512, 250)).toEqual(MARK); // the bar, inside the tile
        // The bar's top-left corner is inside the template's rounded corner: the tile there is the dark colour, not transparent.
        const bar = decode(out("assets/macos/agentmux-1024.png"));
        expect(bar.at(190, 190)[3]).toBe(255);
    });

    it("the tile and the Store logos, and the apple-touch icon, are the opaque tile (iOS puts transparent pixels on black)", () => {
        for (const p of ["packaging/msix/assets/Square150x150Logo.png", "assets/icon/web/apple-touch-icon-180.png"]) {
            const img = decode(out(p));
            expect(img.at(0, 0)).toEqual(TILE);
        }
    });

    it("the web favicon is the tile, one icon with no colour-scheme switch", () => {
        const svg = out("assets/icon/web/favicon.svg").toString();
        expect(svg).not.toMatch(/<style|prefers-color-scheme/);
        expect(readRects(svg)).toEqual(readRects(read("assets/icon/agentmux-tile.svg")));
    });

    it("the Linux scalable icon is the tile as a vector, with no crisp-edge hint, so a launcher that draws it large stays clean", () => {
        const svg = out("assets/linux/icons/hicolor/scalable/apps/agentmux.svg").toString();
        expect(svg).not.toMatch(/shape-rendering|<style/);
        expect(readRects(svg)).toEqual(readRects(read("assets/icon/agentmux-tile.svg")));
    });

    it("the menu-bar glyph is black ink on transparent, 36 x 36, with one thickness and one gap", () => {
        const img = decode(out("crates/launcher/resources/menubar-template.png"));
        expect([img.w, img.h]).toEqual([36, 36]);
        expect(img.at(0, 0)[3]).toBe(0);
        expect(img.at(4, 4)).toEqual([0, 0, 0, 255]);
        expect(img.at(20, 12)[3]).toBe(0); // the gap under the bar (rows 12 and 13)
        expect(img.at(20, 14)[3]).toBe(255); // the right top block (rows 14 to 21)
        expect(img.at(20, 22)[3]).toBe(0); // the gap between the right blocks (rows 22 and 23)
        expect(img.at(20, 24)[3]).toBe(255);
        expect(img.at(17, 20)[3]).toBe(0); // the gap between the columns (columns 17 and 18)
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
    it("every icon in the repo is what the SVG draws (run node scripts/gen-app-icons.mjs)", () => {
        const stale = outputs()
            .filter((o) => !readFileSync(join(ROOT, o.path)).equals(o.bytes))
            .map((o) => o.path);
        expect(stale).toEqual([]);
    });
});
