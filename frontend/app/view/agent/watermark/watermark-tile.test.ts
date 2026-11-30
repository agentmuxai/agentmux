// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
// @vitest-environment jsdom

/** The tile is one SVG, with the name as text only (docs/specs/SPEC_AGENT_PANE_WATERMARK_2026_11_30.md §4, §6). */

import { describe, expect, it } from "vitest";
import { escapeXml, fontSizeFor, NAME_MAX, TILE_H, TILE_W, watermarkName, watermarkSvg, watermarkUrl } from "./watermark-tile";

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
    it("draws the name twice per tile, each also one tile over in every direction so no seam shows", () => {
        const svg = watermarkSvg("Korp", "#00aa88", 0.05)!;
        const found = texts(svg);
        expect(found).toHaveLength(2 * 9);
        expect(found.every((t) => t.textContent === "Korp")).toBe(true);
        const root = parse(svg).documentElement;
        expect(root.getAttribute("width")).toBe(String(TILE_W));
        expect(root.getAttribute("height")).toBe(String(TILE_H));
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

    it("sizes the name by its length: the longest fills the tile, short ones are capped, none is tiny", () => {
        expect(fontSizeFor(16)).toBeLessThan(fontSizeFor(8));
        expect(fontSizeFor(1)).toBeLessThanOrEqual(64);
        expect(fontSizeFor(200)).toBeGreaterThanOrEqual(14);
        const run = (name: string) => Number(texts(watermarkSvg(name, "#000000", 0.05)!)[0].getAttribute("textLength"));
        // A rotated name's horizontal reach (run x cos 30) stays inside about 90% of the tile.
        expect(run("x".repeat(16)) * Math.cos((30 * Math.PI) / 180)).toBeLessThanOrEqual(TILE_W * 0.9 + 1);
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
