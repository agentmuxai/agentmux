// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Test data for the QR reader: authenticator export links built from made-up keys (never a real key), and images with
// several QR codes in them, drawn from the codes' own squares.

import QRCode from "qrcode";

const QUIET = 4;

function varint(n: number): number[] {
    // A negative number is written as 64 bits, so 10 bytes, as protobuf writes a negative int32.
    let rest = n < 0 ? BigInt.asUintN(64, BigInt(n)) : BigInt(n);
    const [base, top] = [BigInt(128), BigInt(127)];
    const out: number[] = [];
    while (rest > top) {
        out.push(Number(rest % base) | 128);
        rest /= base;
    }
    out.push(Number(rest));
    return out;
}

const field = (num: number, wire: number, payload: number[]) => [...varint(num * 8 + wire), ...payload];
const bytes = (num: number, data: number[]) => field(num, 2, [...varint(data.length), ...data]);
const text = (num: number, s: string) => bytes(num, [...new TextEncoder().encode(s)]);

/** One account of an export, with a made-up key (every byte is `seed`). */
function account(label: string, seed: number): number[] {
    const params = [...bytes(1, new Array(20).fill(seed)), ...text(2, label), ...text(3, "Made Up"), ...field(4, 0, [1]), ...field(5, 0, [1]), ...field(6, 0, [2])];
    return bytes(1, params);
}

/** The link of code `index` (from 0) of an export of `size` codes with the id `id` (negative, as an export's often is), holding `accounts` made-up accounts. */
export function exportLink(id: number, size: number, index: number, accounts = 5): string {
    const body = [
        ...Array.from({ length: accounts }, (_, i) => account(`person${index}-${i}@example.test`, 1 + ((index * 7 + i) % 250))).flat(),
        ...field(2, 0, [1]),
        ...field(3, 0, varint(size)),
        ...field(4, 0, varint(index)),
        ...field(5, 0, varint(id)),
    ];
    return `otpauth-migration://offline?data=${encodeURIComponent(btoa(String.fromCharCode(...body)))}`;
}

export type Canvas = { data: Uint8ClampedArray; width: number; height: number };

/** A white picture of `width` by `height`. */
export function blank(width: number, height: number, level = 255): Canvas {
    const data = new Uint8ClampedArray(width * height * 4).fill(level);
    for (let i = 3; i < data.length; i += 4) data[i] = 255;
    return { data, width, height };
}

function put(canvas: Canvas, x: number, y: number, level: number) {
    if (x < 0 || y < 0 || x >= canvas.width || y >= canvas.height) return;
    const i = (y * canvas.width + x) * 4;
    canvas.data[i] = canvas.data[i + 1] = canvas.data[i + 2] = level;
}

/** The side of `link`'s code, in squares, with its quiet zone. */
function sideOf(link: string): { modules: boolean[]; n: number } {
    const made = QRCode.create(link, { errorCorrectionLevel: "L" });
    const n = made.modules.size;
    return { modules: Array.from(made.modules.data, (v) => !!v), n };
}

/** Draws the code of `link` with its top left at (x, y), each square `square` pixels wide; returns the width it took. */
export function drawCode(canvas: Canvas, link: string, x: number, y: number, square: number): number {
    const { modules, n } = sideOf(link);
    for (let my = -QUIET; my < n + QUIET; my++) {
        for (let mx = -QUIET; mx < n + QUIET; mx++) {
            const dark = mx >= 0 && my >= 0 && mx < n && my < n && modules[my * n + mx];
            for (let dy = 0; dy < square; dy++) for (let dx = 0; dx < square; dx++) put(canvas, x + (mx + QUIET) * square + dx, y + (my + QUIET) * square + dy, dark ? 0 : 255);
        }
    }
    return (n + 2 * QUIET) * square;
}

/** Draws the code of `link` turned by `degrees` around (cx, cy); each square is `square` pixels wide. */
export function drawTurned(canvas: Canvas, link: string, cx: number, cy: number, square: number, degrees: number) {
    const { modules, n } = sideOf(link);
    const side = n + 2 * QUIET;
    const reach = (side * square) / 1.2;
    const [cos, sin] = [Math.cos((degrees * Math.PI) / 180), Math.sin((degrees * Math.PI) / 180)];
    for (let y = Math.floor(cy - reach); y <= cy + reach; y++) {
        for (let x = Math.floor(cx - reach); x <= cx + reach; x++) {
            const [dx, dy] = [x - cx, y - cy];
            const [u, v] = [(dx * cos + dy * sin) / square + side / 2, (-dx * sin + dy * cos) / square + side / 2];
            if (u < 0 || v < 0 || u >= side || v >= side) continue;
            const [mx, my] = [Math.floor(u) - QUIET, Math.floor(v) - QUIET];
            put(canvas, x, y, mx >= 0 && my >= 0 && mx < n && my < n && modules[my * n + mx] ? 0 : 255);
        }
    }
}

/** A picture with `links` side by side in rows, `square` pixels per square, `gap` pixels apart. */
export function gallery(links: string[], width: number, height: number, square: number, gap = 12): Canvas {
    const canvas = blank(width, height);
    let [x, y, rowHeight] = [10, 20, 0];
    for (const link of links) {
        const side = (sideOf(link).n + 2 * QUIET) * square;
        if (x + side > width - 10) [x, y, rowHeight] = [10, y + rowHeight + 15, 0];
        drawCode(canvas, link, x, y, square);
        x += side + gap;
        rowHeight = Math.max(rowHeight, side);
    }
    return canvas;
}
