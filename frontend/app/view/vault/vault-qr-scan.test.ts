// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";

import { exportProgress, exportsComplete } from "./vault-qr-export";
import { type Canvas, blank, drawCode, drawTurned, exportLink, gallery } from "./vault-qr-fixtures";
import { MOST_CODES, scanPixels } from "./vault-qr-scan";

const links = (id: number, size: number) => Array.from({ length: size }, (_, i) => exportLink(id, size, i));
const sorted = (a: string[]) => [...a].sort();

/** The code of `link` on a light tile with a quiet zone of one square only, as a dark page shows it, set on `page` at (x, y). */
function tileOn(page: Canvas, link: string, x: number, y: number, square: number): number {
    const whole = blank(900, 900);
    const side = drawCode(whole, link, 0, 0, square);
    const [from, size] = [3 * square, side - 6 * square];
    for (let row = 0; row < size; row++) {
        const source = ((from + row) * whole.width + from) * 4;
        page.data.set(whole.data.subarray(source, source + size * 4), ((y + row) * page.width + x) * 4);
    }
    return size;
}

describe("reading several QR codes in one picture", () => {
    it("reads all five codes of an export in one screenshot", async () => {
        const all = links(11, 5);
        const found = await scanPixels(gallery(all, 1920, 1080, 2));
        expect(sorted(found)).toEqual(sorted(all));
    });

    it("reads twelve codes in one picture", async () => {
        const all = links(12, 12);
        const found = await scanPixels(gallery(all, 2560, 1440, 2));
        expect(sorted(found)).toEqual(sorted(all));
    });

    it("reads codes of different sizes in one picture", async () => {
        const all = links(13, 5);
        const canvas = blank(1920, 1080);
        let x = 10;
        for (const [i, link] of all.entries()) x += drawCode(canvas, link, x, 40, [2, 4, 3, 2, 3][i]) + 8;
        expect(sorted(await scanPixels(canvas))).toEqual(sorted(all));
    });

    it("reads codes that are turned", async () => {
        const all = links(14, 5);
        const canvas = blank(1920, 1080);
        for (const [i, link] of all.entries()) drawTurned(canvas, link, 200 + i * 330, 300 + (i % 2) * 250, 2.4, [0, 15, -20, 30, 8][i]);
        expect(sorted(await scanPixels(canvas))).toEqual(sorted(all));
    });

    it("reads codes on a dark page and codes close together", async () => {
        const all = links(15, 5);
        const dark = blank(1920, 1080, 30);
        let x = 20;
        for (const link of all) x += drawCode(dark, link, x, 60, 3) + 10;
        expect(sorted(await scanPixels(dark))).toEqual(sorted(all));
        const tight = blank(1920, 1080);
        x = 0;
        for (const link of all) x += drawCode(tight, link, x, 10, 2);
        expect(sorted(await scanPixels(tight))).toEqual(sorted(all));
    });

    it("reads codes on light tiles with a thin quiet zone on a large dark page", async () => {
        const all = links(18, 5);
        for (const [width, height] of [[1920, 1080], [3200, 2000]]) {
            const page = blank(width, height, 34);
            for (const [i, link] of all.entries()) tileOn(page, link, 60 + i * Math.floor((width - 120) / 5), 120 + (i % 3) * 300, 3);
            expect(sorted(await scanPixels(page))).toEqual(sorted(all));
        }
    });

    it("keeps looking after one export is complete", async () => {
        const single = exportLink(19, 1, 0);
        const others = ["a", "b", "c", "d"].map((n) => `otpauth://totp/Made%20Up:${n}?secret=JBSWY3DPEHPK3PXP&issuer=Made%20Up%20${n}`);
        expect(exportsComplete([single])).toBe(true);
        const found = await scanPixels(gallery([single, ...others], 1920, 1080, 2));
        expect(sorted(found)).toEqual(sorted([single, ...others]));
    });

    it("stops at one more than the limit, which says the picture holds more", async () => {
        const all = links(17, 14);
        const found = await scanPixels(gallery(all, 2560, 1440, 2));
        expect(found).toHaveLength(MOST_CODES + 1);
        expect(found.every((f) => all.includes(f))).toBe(true);
        // The ones left out are the last of the export, whatever order they were found in.
        expect(found.slice(0, MOST_CODES)).toEqual(all.slice(0, MOST_CODES));
    });

    it("reads one code as before, and none from a picture without one", async () => {
        const one = exportLink(16, 1, 0);
        expect(await scanPixels(gallery([one], 800, 600, 3))).toEqual([one]);
        expect(await scanPixels(blank(800, 600))).toEqual([]);
    });
});

describe("saying which codes of an export were read", () => {
    it("names the codes of the export that are missing", () => {
        const all = links(21, 5);
        expect(exportProgress([all[0]])).toEqual([{ size: 5, have: [1], missing: [2, 3, 4, 5] }]);
        expect(exportProgress([all[3], all[0], all[0]])).toEqual([{ size: 5, have: [1, 4], missing: [2, 3, 5] }]);
        expect(exportsComplete(all.slice(0, 4))).toBe(false);
        expect(exportsComplete(all)).toBe(true);
    });

    it("reads an export whose id is negative, as an authenticator's often is", async () => {
        const all = Array.from({ length: 5 }, (_, i) => exportLink(-1234567, 5, i));
        expect(exportProgress([all[1]])).toEqual([{ size: 5, have: [2], missing: [1, 3, 4, 5] }]);
        expect(exportsComplete(all)).toBe(true);
        expect(sorted(await scanPixels(gallery(all, 1920, 1080, 2)))).toEqual(sorted(all));
    });

    it("ignores a code that claims an implausible size or an index outside its export", () => {
        expect(exportProgress([exportLink(41, 4_000_000_000, 0), exportLink(42, 101, 0)])).toEqual([]);
        expect(exportProgress([exportLink(43, 3, 9)])).toEqual([]);
        expect(exportProgress([exportLink(44, 3, 0), exportLink(44, 3, 9)])).toEqual([{ size: 3, have: [1], missing: [2, 3] }]);
    });

    it("keeps two exports apart and ignores a code that is not an export", () => {
        const a = links(31, 2);
        const b = links(32, 3);
        const progress = exportProgress([a[0], b[2], "otpauth://totp/Made%20Up:me?secret=AAAA", a[1]]);
        expect(progress).toEqual([
            { size: 2, have: [1, 2], missing: [] },
            { size: 3, have: [3], missing: [1, 2] },
        ]);
        expect(exportProgress(["not a link", "otpauth-migration://offline?data=%%%"])).toEqual([]);
        expect(exportsComplete([])).toBe(false);
    });
});
