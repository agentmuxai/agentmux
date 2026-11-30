// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
// @vitest-environment jsdom

/** The tile is one SVG, with the name as text only (docs/specs/SPEC_AGENT_PANE_WATERMARK_2026_11_30.md §4, §6). */

import { describe, expect, it } from "vitest";
import { copiesTouch, escapeXml, fontSizeFor, glyphEm, NAME_MAX, nameWidthEm, tileGeometry, watermarkName, watermarkSvg, watermarkUrl } from "./watermark-tile";

const parse = (svg: string) => new DOMParser().parseFromString(svg, "image/svg+xml");
const texts = (svg: string) => Array.from(parse(svg).querySelectorAll("text"));

describe("the name on the tile", () => {
    it("is the display name only, with no host part", () => {
        expect(watermarkName("Naki-2")).toBe("Naki-2");
        expect(watermarkName("Naki-2@narko")).toBe("Naki-2");
        expect(watermarkName("  Agent1@Area54 ")).toBe("Agent1");
    });

    it("is cut with an ellipsis past 16 characters, by letters and not by code units", () => {
        const long = "A very long agent name";
        expect(Array.from(watermarkName(long))).toHaveLength(NAME_MAX);
        expect(watermarkName(long).endsWith("…")).toBe(true);
        expect(watermarkName("x".repeat(16))).toBe("x".repeat(16));
        const emoji = "🙂".repeat(20);
        expect(Array.from(watermarkName(emoji))).toHaveLength(NAME_MAX);
    });

    it("has no control characters and is empty when nothing is left", () => {
        expect(watermarkName("Ko\u0000rp\n")).toBe("Ko rp");
        expect(watermarkName("")).toBe("");
        expect(watermarkName(undefined)).toBe("");
        expect(watermarkName("@host")).toBe("");
    });
});

describe("the tile", () => {
    it("draws the name once for each copy that touches the tile, and gives the tile the size of its geometry", () => {
        const svg = watermarkSvg("Korp", "#00aa88", 0.05)!;
        const found = texts(svg);
        expect(found.length).toBeGreaterThanOrEqual(2);
        expect(found.every((t) => t.textContent === "Korp")).toBe(true);
        const geo = tileGeometry(Number(found[0].getAttribute("textLength")), fontSizeFor(nameWidthEm("Korp")));
        expect(found).toHaveLength(geo.copies.length);
        const root = parse(svg).documentElement;
        expect(root.getAttribute("width")).toBe(String(geo.width));
        expect(root.getAttribute("height")).toBe(String(geo.height));
    });

    it("carries the colour and the opacity, rounded, and a bold system sans stack", () => {
        const svg = watermarkSvg("Korp", "#00aa88", 0.0504)!;
        const g = parse(svg).querySelector("g")!;
        expect(g.getAttribute("fill")).toBe("#00aa88");
        expect(g.getAttribute("fill-opacity")).toBe("0.05");
        expect(g.getAttribute("font-weight")).toBe("700");
        expect(g.getAttribute("font-family")).toMatch(/system-ui|-apple-system/);
        expect(watermarkSvg("Korp", "#00aa88", 7)).toContain('fill-opacity="1"');
    });

    it("is undefined without a name, or with a colour that is not #rrggbb", () => {
        expect(watermarkSvg("", "#00aa88", 0.05)).toBeUndefined();
        expect(watermarkSvg("Korp", "red", 0.05)).toBeUndefined();
        expect(watermarkSvg("Korp", 'url(javascript:alert(1))"', 0.05)).toBeUndefined();
    });

    it("counts a wide character as a whole em, an emoji as a little more, a combining mark as nothing, and a letter as the average", () => {
        expect(glyphEm("a")).toBeLessThan(0.7);
        expect(glyphEm("日")).toBe(1);
        expect(glyphEm("あ")).toBe(1);
        expect(glyphEm("🙂")).toBeGreaterThan(1);
        expect(glyphEm("́")).toBe(0);
        expect(nameWidthEm("日本語エージェント")).toBeGreaterThan(nameWidthEm("abcdefghi"));
    });

    it("never squeezes or stretches the glyphs: only the letter spacing is adjusted to the name's length", () => {
        const svg = watermarkSvg("Émilie-Çağrı", "#00aa88", 0.05)!;
        expect(svg).toContain('lengthAdjust="spacing"');
        expect(svg).not.toContain("spacingAndGlyphs");
    });

    it("sizes the name by its length: the longest is the smallest, short ones are capped, none is tiny", () => {
        expect(fontSizeFor(16)).toBeLessThan(fontSizeFor(8));
        expect(fontSizeFor(1)).toBeLessThanOrEqual(64);
        expect(fontSizeFor(200)).toBeGreaterThanOrEqual(14);
    });
});

describe("the tile's geometry: no copy of a name overlaps another, and none is missing at an edge", () => {
    const COS = Math.cos((30 * Math.PI) / 180);
    const SIN = Math.sin((30 * Math.PI) / 180);
    const runOf = (name: string) => Number(texts(watermarkSvg(name, "#000000", 0.05)!)[0].getAttribute("textLength"));

    for (const length of [1, 2, 4, 6, 8, 11, 14, 16]) {
        it(`a name of ${length} characters: every copy in the repeat is clear of every other, and every one that touches the tile is drawn`, () => {
            const name = "W".repeat(length);
            const run = runOf(name);
            const size = fontSizeFor(nameWidthEm(name));
            const { width, height, copies } = tileGeometry(run, size);
            expect(width).toBeLessThanOrEqual(1600);
            expect(height).toBeLessThanOrEqual(900);
            // The whole repeat, wider than the search looked: the two names of the brick, over a block of tiles.
            const centres: Array<[number, number]> = [];
            for (let i = -10; i <= 10; i++) {
                for (let j = -10; j <= 10; j++) {
                    centres.push([i * width + width / 4, j * height + height / 4], [i * width + (3 * width) / 4, j * height + (3 * height) / 4]);
                }
            }
            const nearOrigin = centres.filter(([x, y]) => Math.hypot(x - width / 4, y - height / 4) < 1200);
            for (const [x, y] of nearOrigin) {
                if (x === width / 4 && y === height / 4) continue;
                expect(copiesTouch(x - width / 4, y - height / 4, run, size), `${length} chars, copy at ${x - width / 4},${y - height / 4}`).toBe(false);
            }
            // Every copy of the repeat that touches the tile is among those drawn.
            const hx = (run / 2) * COS + (size / 2) * SIN;
            const hy = (run / 2) * SIN + (size / 2) * COS;
            const drawn = new Set(copies.map((c) => `${Math.round(c.x * 10)},${Math.round(c.y * 10)}`));
            for (const [x, y] of centres) {
                if (x + hx > 0 && x - hx < width && y + hy > 0 && y - hy < height) expect(drawn.has(`${Math.round(x * 10)},${Math.round(y * 10)}`), `${x},${y}`).toBe(true);
            }
        });
    }

    it("is the same object for the same name length (one search per size)", () => {
        expect(tileGeometry(200, 24)).toBe(tileGeometry(200, 24));
    });

    it("tells touching copies from clear ones", () => {
        // Along the line, near and far; and off it.
        const run = 300;
        expect(copiesTouch(250 * COS, -250 * SIN, run, 20)).toBe(true);
        expect(copiesTouch(400 * COS, -400 * SIN, run, 20)).toBe(false);
        expect(copiesTouch(-SIN * 100, -COS * 100, run, 20)).toBe(false);
    });
});

describe("a name is text, never markup", () => {
    const awful = [`<script>alert(1)</script>`, `A&B`, `say "hi"`, `it's`, `]]><x/>`, `</text><image href="https://evil.example/x"/>`, "שלום עולם", "日本語の名前", "🙂 Bot"];
    for (const name of awful) {
        it(`${JSON.stringify(name)} renders as that text and adds no element`, () => {
            const svg = watermarkSvg(name, "#00aa88", 0.05)!;
            const doc = parse(svg);
            expect(doc.querySelector("parsererror"), svg).toBeNull();
            const shown = watermarkName(name);
            expect(texts(svg).every((t) => t.textContent === shown)).toBe(true);
            expect(Array.from(doc.querySelectorAll("*")).map((e) => e.tagName).filter((t) => !["svg", "g", "text"].includes(t))).toEqual([]);
        });
    }

    it("has no script, no event handler and no external reference", () => {
        const svg = watermarkSvg("Korp", "#00aa88", 0.05)!;
        expect(svg).not.toMatch(/<script|<foreignObject|<image|<use|<style|\son[a-z]+=|href=|xlink:|@import/i);
        expect(svg).not.toMatch(/url\(/i);
        expect(svg.replace('xmlns="http://www.w3.org/2000/svg"', "")).not.toMatch(/https?:/i);
    });

    it("escapes the five XML characters", () => {
        expect(escapeXml(`<>&"'`)).toBe("&lt;&gt;&amp;&quot;&apos;");
    });
});

describe("the CSS value", () => {
    it("is a data: url of the SVG, quoted and encoded so it can sit in one custom property", () => {
        const url = watermarkUrl("Korp", "#00aa88", 0.05)!;
        expect(url.startsWith('url("data:image/svg+xml,%3Csvg')).toBe(true);
        expect(url.endsWith('")')).toBe(true);
        const encoded = url.slice('url("data:image/svg+xml,'.length, -2);
        expect(encoded).not.toMatch(/["'#\s]/);
        expect(decodeURIComponent(encoded)).toBe(watermarkSvg("Korp", "#00aa88", 0.05));
    });

    it("is one string per name, colour and opacity: every pane of an agent shares the same image", () => {
        const a = watermarkUrl("Korp", "#00aa88", 0.05);
        const b = watermarkUrl("Korp@narko", "#00aa88", 0.05);
        expect(a).toBe(b);
        expect(a).not.toBe(watermarkUrl("Korp", "#00aa88", 0.1));
        expect(a).not.toBe(watermarkUrl("Korp", "#aa0088", 0.05));
        expect(watermarkUrl("", "#00aa88", 0.05)).toBeUndefined();
    });
});
