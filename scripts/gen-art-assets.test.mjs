// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Tests for the third-party art generator: every vendored original has the
// generated variant the generator produces today, the HwN colour mapping
// covers every colour the originals use, useAnimations variants carry no
// black, and the licence and provenance records name what is on disk.

import { readFileSync, readdirSync, existsSync } from "node:fs";
import { join } from "node:path";
import { describe, expect, it } from "vitest";
import { HWN_TONES, plannedOutputs, transformHwn, transformUseAnimations } from "./gen-art-assets.mjs";

const ROOT = join(import.meta.dirname, "..");
const read = (p) => readFileSync(join(ROOT, p), "utf8");
const svgNames = (dir) => readdirSync(join(ROOT, dir)).filter((n) => n.endsWith(".svg")).sort();
const hexesOf = (svg) => [...new Set([...svg.matchAll(/#[0-9a-f]{6}/gi)].map((m) => m[0].toLowerCase()))];

describe("art asset pipeline", () => {
    const planned = plannedOutputs(ROOT);

    it("generates exactly the committed variants, byte for byte", () => {
        for (const [rel, content] of planned) {
            expect(existsSync(join(ROOT, rel)), rel).toBe(true);
            expect(read(rel), rel).toBe(content);
        }
        expect(planned.size).toBe(16);
    });

    it("maps every HwN palette colour the originals use, and leaves none behind", () => {
        for (const name of svgNames("third_party/hwn-design/originals")) {
            const original = read(join("third_party/hwn-design/originals", name));
            for (const hex of hexesOf(original)) expect(HWN_TONES, `${name} ${hex}`).toHaveProperty(hex);
            const generated = planned.get(join("frontend/app/view/art/hwn", name));
            expect(hexesOf(generated), name).toEqual([]);
        }
    });

    it("normalises useAnimations blacks to currentColor", () => {
        expect(transformUseAnimations(`<path stroke="rgb(0,0,0)"/>`)).toContain(`stroke="currentColor"`);
        for (const name of svgNames("third_party/useanimations/originals")) {
            const generated = planned.get(join("frontend/app/view/art/use-animations", name));
            expect(generated, name).not.toContain("rgb(0,0,0)");
            expect(generated, name).not.toMatch(/#000000/i);
            // The root element carries no inline sizing style, or it would outrank the placing stylesheet.
            const root = generated.slice(generated.indexOf("<svg")).split(">")[0];
            expect(root, name).not.toContain("style=");
        }
        expect(transformUseAnimations(`<svg style="width: 100%"><g style="display:block"/></svg>`)).toBe(`<svg><g style="display:block"/></svg>`);
    });

    it("maps HwN fills and gradient stops to theme roles", () => {
        const out = transformHwn(`<path fill="#5D4AD8"/><stop stop-color="#ffffff"/>`);
        expect(out).toBe(`<path fill="var(--accent-color)"/><stop stop-color="var(--main-bg-color)"/>`);
    });

    it("ships both licence texts", () => {
        expect(read("third_party/hwn-design/LICENSE")).toContain("Attribution 4.0 International");
        const ua = read("third_party/useanimations/LICENSE");
        expect(ua).toContain("MIT License");
        expect(ua).toContain("Copyright (c) 2018-2026 useAnimations");
    });

    it("records provenance for every piece on disk", () => {
        const manifest = JSON.parse(read("third_party/art-provenance.json"));
        expect(manifest.creditLine).toContain("CC BY 4.0");
        for (const source of manifest.sources) {
            expect(existsSync(join(ROOT, source.licenceFile)), source.id).toBe(true);
            for (const name of svgNames(source.originalsDir)) {
                expect(source.pieces.join("\n"), `${source.id} ${name}`).toContain(name);
                expect(planned.has(join(source.outputDir, name)), `${source.id} ${name}`).toBe(true);
            }
            expect(source.pieces.length).toBe(svgNames(source.originalsDir).length);
        }
    });
});
