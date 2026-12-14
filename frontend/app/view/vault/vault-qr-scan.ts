// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Finds every QR code in the pixels of one image. jsQR often reads none when one picture holds several codes, so each
// code is first located on its own (a blob of dark squares, or a light tile on a dark page), cut out and read alone.
// The whole image is read first, so a picture of one code costs what it did. Design and tests: the RCA named in the changeset.
//
// Pure functions over RGBA pixels: nothing here touches the page, a file or the network.

import jsQR from "jsqr";

import { inExportOrder } from "./vault-qr-export";

/**
 * The most codes one image is read for: the help text of the panel and the reader both use it. An image with more holds
 * more than an export's codes, and the reader says so by returning one more than this (see [`scanPixels`]).
 */
export const MOST_CODES = 12;
/** The blobs are found at a reduced size: dark squares closer than the radius (in pixels of the original) are one blob. */
const RADII = [2, 4, 7, 12];
/** A blob smaller or larger than this (in pixels of the original) is not a code. */
const SMALLEST = 60;
const LARGEST = 1400;
/** The most blobs read for one radius: the biggest first, so a page of text does not use up the time. */
const MOST_BLOBS = 40;
/** The time after which no further radius is tried. */
const BUDGET_MS = 6000;

type Point = { x: number; y: number };
type Pixels = { data: Uint8ClampedArray; width: number; height: number };
type Box = { x: number; y: number; w: number; h: number; weight: number };

/** Lets the page paint between two steps. */
const breathe = () => new Promise<void>((resolve) => setTimeout(resolve, 0));

/** Whether `text` is new; adds it to `found` when so. */
function keep(found: string[], text: string): boolean {
    if (!text || found.includes(text)) return false;
    found.push(text);
    return true;
}

/**
 * `box` of `pixels` as an image of its own, with a white margin so that the code's quiet zone is there. A `tile` is cut
 * exactly (what lies around it is the dark page) and set in the margin; any other box is cut with its surroundings.
 */
function cut(pixels: Pixels, box: Box, tile: boolean): Pixels {
    const margin = Math.round(Math.max(box.w, box.h) * 0.08);
    const around = tile ? 0 : margin;
    const x = Math.max(0, Math.floor(box.x) - around);
    const y = Math.max(0, Math.floor(box.y) - around);
    const [copyW, copyH] = [Math.min(pixels.width - x, Math.ceil(box.w) + 2 * around), Math.min(pixels.height - y, Math.ceil(box.h) + 2 * around)];
    const pad = tile ? margin : 0;
    const [width, height] = [Math.max(0, copyW + 2 * pad), Math.max(0, copyH + 2 * pad)];
    const data = new Uint8ClampedArray(width * height * 4).fill(255);
    for (let row = 0; row < copyH; row++) {
        const from = ((y + row) * pixels.width + x) * 4;
        data.set(pixels.data.subarray(from, from + copyW * 4), ((row + pad) * width + pad) * 4);
    }
    return { data, width, height };
}

/** The pixels that are dark (or, with `light`, light), at `1 / scale` of the size: a cell is one when any pixel in it is. */
function cellsOf(pixels: Pixels, scale: number, light: boolean): { cells: Uint8Array; w: number; h: number } {
    const w = Math.ceil(pixels.width / scale);
    const h = Math.ceil(pixels.height / scale);
    const cells = new Uint8Array(w * h);
    const { data, width, height } = pixels;
    for (let y = 0; y < height; y++) {
        const row = Math.floor(y / scale) * w;
        for (let x = 0; x < width; x++) {
            const i = (y * width + x) * 4;
            const level = data[i] * 0.3 + data[i + 1] * 0.59 + data[i + 2] * 0.11;
            if (light ? level >= 180 : level < 128) cells[row + Math.floor(x / scale)] = 1;
        }
    }
    return { cells, w, h };
}

/** `cells` with every dark cell grown by `r` cells in each direction (a box, done one direction at a time). */
function grow(cells: Uint8Array, w: number, h: number, r: number): Uint8Array {
    const across = new Uint8Array(w * h);
    const out = new Uint8Array(w * h);
    for (let y = 0; y < h; y++) {
        const sums = new Int32Array(w + 1);
        for (let x = 0; x < w; x++) sums[x + 1] = sums[x] + cells[y * w + x];
        for (let x = 0; x < w; x++) across[y * w + x] = sums[Math.min(w, x + r + 1)] - sums[Math.max(0, x - r)] > 0 ? 1 : 0;
    }
    for (let x = 0; x < w; x++) {
        const sums = new Int32Array(h + 1);
        for (let y = 0; y < h; y++) sums[y + 1] = sums[y] + across[y * w + x];
        for (let y = 0; y < h; y++) out[y * w + x] = sums[Math.min(h, y + r + 1)] - sums[Math.max(0, y - r)] > 0 ? 1 : 0;
    }
    return out;
}

/** The boxes of the connected dark blobs of `grown`, in pixels of the original, with how many cells each holds. */
function blobBoxes(grown: Uint8Array, w: number, h: number, scale: number, r: number): Box[] {
    const seen = new Uint8Array(w * h);
    const boxes: Box[] = [];
    const stack: number[] = [];
    const reach = r * scale;
    for (let start = 0; start < w * h; start++) {
        if (!grown[start] || seen[start]) continue;
        let [x0, y0, x1, y1, weight] = [w, h, 0, 0, 0];
        seen[start] = 1;
        stack.push(start);
        while (stack.length) {
            const p = stack.pop() as number;
            const px = p % w;
            const py = (p - px) / w;
            weight++;
            [x0, y0, x1, y1] = [Math.min(x0, px), Math.min(y0, py), Math.max(x1, px), Math.max(y1, py)];
            const next = [px > 0 ? p - 1 : -1, px < w - 1 ? p + 1 : -1, p - w, p + w];
            for (const q of next) {
                if (q < 0 || q >= w * h || !grown[q] || seen[q]) continue;
                seen[q] = 1;
                stack.push(q);
            }
        }
        boxes.push({ x: x0 * scale - reach, y: y0 * scale - reach, w: (x1 - x0 + 1) * scale + 2 * reach, h: (y1 - y0 + 1) * scale + 2 * reach, weight });
    }
    return boxes;
}

/**
 * The blobs that could be a code (about as wide as tall, not tiny and not the whole page), the biggest first. With a
 * `radius` they are blobs of dark squares; with none, light tiles (a light page is one blob that fills the picture).
 */
export function codeBoxes(pixels: Pixels, radius: number | "tiles"): Box[] {
    const scale = pixels.width * pixels.height > 4_000_000 ? 4 : 2;
    const tiles = radius === "tiles";
    const { cells, w, h } = cellsOf(pixels, scale, tiles);
    const r = tiles ? 0 : Math.max(1, Math.round(radius / scale));
    const page = pixels.width * pixels.height * 0.8;
    return blobBoxes(tiles ? cells : grow(cells, w, h, r), w, h, scale, r)
        .filter((b) => b.w >= SMALLEST && b.h >= SMALLEST && b.w <= LARGEST && b.h <= LARGEST && b.w / b.h > 0.6 && b.w / b.h < 1.7)
        .filter((b) => !tiles || b.w * b.h < page)
        .sort((a, b) => b.weight - a.weight)
        .slice(0, MOST_BLOBS);
}

/** Covers the code `hit` found with white, so that the next look finds another one. */
function cover(pixels: Pixels, hit: { location: { topLeftCorner: Point; topRightCorner: Point; bottomRightCorner: Point; bottomLeftCorner: Point } }) {
    const { topLeftCorner: a, topRightCorner: b, bottomRightCorner: c, bottomLeftCorner: d } = hit.location;
    const [xs, ys] = [[a, b, c, d].map((p) => p.x), [a, b, c, d].map((p) => p.y)];
    const [x0, x1] = [Math.max(0, Math.floor(Math.min(...xs)) - 2), Math.min(pixels.width - 1, Math.ceil(Math.max(...xs)) + 2)];
    const [y0, y1] = [Math.max(0, Math.floor(Math.min(...ys)) - 2), Math.min(pixels.height - 1, Math.ceil(Math.max(...ys)) + 2)];
    for (let y = y0; y <= y1; y++) pixels.data.fill(255, (y * pixels.width + x0) * 4, (y * pixels.width + x1 + 1) * 4);
}

/** Reads `pixels` as one picture, again and again, covering each code that was read (the picture is changed). */
function readWhole(pixels: Pixels, found: string[]) {
    for (let n = 0; n <= MOST_CODES; n++) {
        const hit = jsQR(pixels.data, pixels.width, pixels.height);
        if (!hit) return;
        keep(found, hit.data);
        cover(pixels, hit);
    }
}

/**
 * The text of every QR code in `source`, in the order they were found; none when it holds none. At most `MOST_CODES + 1`:
 * one more than the limit says that the picture holds more than can be taken, and then the codes are in export order,
 * so that the ones left out are the last of the export.
 */
export async function scanPixels(source: Pixels): Promise<string[]> {
    const started = Date.now();
    const found: string[] = [];
    // The whole picture first, on a copy: a picture of one code, which is the usual one, is read at once.
    readWhole({ ...source, data: new Uint8ClampedArray(source.data) }, found);
    // Whether the codes found so far make a complete export says nothing of the others in the picture: every pass is made.
    for (const radius of [...RADII, "tiles" as const]) {
        if (found.length > MOST_CODES || Date.now() - started > BUDGET_MS) break;
        await breathe();
        for (const box of codeBoxes(source, radius)) {
            const part = cut(source, box, radius === "tiles");
            const hit = jsQR(part.data, part.width, part.height);
            if (hit) keep(found, hit.data);
        }
    }
    return (found.length > MOST_CODES ? inExportOrder(found) : found).slice(0, MOST_CODES + 1);
}
