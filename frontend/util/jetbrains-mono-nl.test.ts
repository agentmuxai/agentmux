// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The bundled JetBrains Mono NL files (the Omarchy skin's type) must be the no-ligatures build. On CEF 152 a ligature
// font's blank-glyph substitutions eat repeated punctuation (holding "." shows blank cells), so this reads each file's GSUB
// table itself and fails if any substitution feature that could rewrite . : = - > is present.
// See scripts/check-ligature-fonts.sh and docs/retro/retro-terminal-consecutive-period-input-loss-2026-09-15.md.

import { readFileSync } from "node:fs";
import { brotliDecompressSync } from "node:zlib";
import { describe, expect, it } from "vitest";

// The WOFF2 table directory's known-tag list (W3C WOFF2, section 5.1); only the entries up to GSUB are needed to name it.
const KNOWN_TAGS = [
    "cmap", "head", "hhea", "hmtx", "maxp", "name", "OS/2", "post", "cvt ", "fpgm", "glyf", "loca", "prep", "CFF ", "VORG",
    "EBDT", "EBLC", "gasp", "hdmx", "kern", "LTSH", "PCLT", "VDMX", "vhea", "vmtx", "BASE", "GDEF", "GPOS", "GSUB",
];

function readBase128(buf: Buffer, at: number): [number, number] {
    let value = 0;
    for (let i = 0; i < 5; i++) {
        const byte = buf[at + i];
        value = value * 128 + (byte & 0x7f);
        if ((byte & 0x80) === 0) {
            return [value, at + i + 1];
        }
    }
    throw new Error("bad UIntBase128");
}

/** The tag of every GSUB feature in a WOFF2 file; empty when the font has no GSUB table. */
function gsubFeatureTags(file: string): string[] {
    const buf = readFileSync(file);
    expect(buf.toString("latin1", 0, 4)).toBe("wOF2");
    const numTables = buf.readUInt16BE(12);
    const totalCompressed = buf.readUInt32BE(20);
    let at = 48;
    const tables: { tag: string; length: number }[] = [];
    for (let i = 0; i < numTables; i++) {
        const flags = buf[at++];
        const tagIndex = flags & 0x3f;
        let tag: string;
        if (tagIndex === 0x3f) {
            tag = buf.toString("latin1", at, at + 4);
            at += 4;
        } else {
            tag = KNOWN_TAGS[tagIndex] ?? `#${tagIndex}`;
        }
        const transformVersion = flags >> 6;
        const [origLength, afterOrig] = readBase128(buf, at);
        at = afterOrig;
        // glyf and loca are transformed when the version is 0; hmtx when it is 1. A transformed table lists its own length.
        const transformed = tag === "glyf" || tag === "loca" ? transformVersion === 0 : tag === "hmtx" ? transformVersion === 1 : transformVersion !== 0;
        let length = origLength;
        if (transformed) {
            const [transformLength, afterTransform] = readBase128(buf, at);
            at = afterTransform;
            length = transformLength;
        }
        tables.push({ tag, length });
    }
    const data = brotliDecompressSync(buf.subarray(at, at + totalCompressed));
    let offset = 0;
    for (const t of tables) {
        if (t.tag === "GSUB") {
            const gsub = data.subarray(offset, offset + t.length);
            const featureListAt = gsub.readUInt16BE(6);
            const count = gsub.readUInt16BE(featureListAt);
            const tags: string[] = [];
            for (let i = 0; i < count; i++) {
                tags.push(gsub.toString("latin1", featureListAt + 2 + i * 6, featureListAt + 6 + i * 6));
            }
            return tags;
        }
        offset += t.length;
    }
    return [];
}

describe("bundled JetBrains Mono NL", () => {
    for (const face of ["regular", "bold", "italic", "bolditalic"]) {
        it(`${face} has no ligature or contextual substitutions`, () => {
            const features = gsubFeatureTags(`public/fonts/jetbrainsmononl-${face}.woff2`);
            for (const banned of ["liga", "calt", "clig", "dlig", "rlig"]) {
                expect(features).not.toContain(banned);
            }
        });
    }
});

describe("the Omarchy skin's prose", () => {
    it("sets the markdown font (agent prose, thinking, previews) to the same stack as --font-mono", () => {
        const skin = readFileSync("frontend/app/themes/omarchy/_skin.scss", "utf8");
        expect(skin).toMatch(/--markdown-font-family:\s*var\(--font-mono\);/);
        expect(skin).toMatch(/--markdown-font-size:\s*13px;/);
        expect(skin).toMatch(/--font-mono:\s*"JetBrains Mono NL"/);
    });

    it("declares the italic files as italic faces, so thinking is not a slanted regular", () => {
        const src = readFileSync("frontend/util/fontutil.ts", "utf8");
        expect(src).toMatch(/file: "jetbrainsmononl-italic", style: "italic", weight: "400"/);
        expect(src).toMatch(/file: "jetbrainsmononl-bolditalic", style: "italic", weight: "700"/);
    });
});
