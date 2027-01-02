// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The rules that turn pictures of a window into times, the same for every product and system. A frame is
// `{ t, seen, win, w, h, px }`: `px` is one grey byte per 2x2 screen pixels, `t` the time just after the picture was taken.

import { deflateSync } from "node:zlib";

/** Whether a frame shows more than an empty window: over 0.5% of its pixels stand out from its commonest grey. A line of small text does not. */
export function drawn(f) {
    const n = new Uint32Array(256);
    for (let i = 0; i < f.px.length; i++) n[f.px[i]]++;
    const back = n.indexOf(Math.max(...n));
    let out = 0;
    for (let v = 0; v < 256; v++) if (Math.abs(v - back) >= 24) out += n[v];
    return out > f.px.length * 0.005;
}

/**
 * The first content: the first drawn frame of the window that stays (the one of the last frame), so a splash window is a first window
 * but not content (nor is anything while a splash lies over it, `over`), and a window that opens with its picture already in it has its content at once. Null when there is none.
 */
export function mainContent(frames) {
    const stays = frames.at(-1)?.win;
    return frames.find((f) => f.win === stays && !f.over && drawn(f)) ?? null;
}

/** The share of a frame's pixels that are nearly white: a terminal full of the end block of the test file is over a third white. */
export function brightShare(f) {
    let n = 0;
    for (let i = 0; i < f.px.length; i++) if (f.px[i] >= 215) n++;
    return n / Math.max(1, f.px.length);
}

/** The smallest box around the pixels that differ by `delta` between two frames of one size; null when there are none or the size changed. */
export function changeBox(a, b, delta = 24) {
    if (!a || !b || a.w !== b.w || a.h !== b.h || a.win !== b.win) return null;
    let x0 = Infinity, x1 = -1, y0 = Infinity, y1 = -1;
    for (let y = 0; y < b.h; y++) {
        const q = y * b.w;
        for (let x = 0; x < b.w; x++) {
            if (Math.abs(a.px[q + x] - b.px[q + x]) < delta) continue;
            if (x < x0) x0 = x;
            if (x > x1) x1 = x;
            if (y < y0) y0 = y;
            if (y > y1) y1 = y;
        }
    }
    return x1 < 0 ? null : { x0, x1, y0, y1 };
}

const patchDiff = (a, ax, b, bx, y0, y1, w) => {
    let sum = 0, n = 0;
    for (let y = y0; y <= y1; y++) for (let x = 0; x < w; x++) {
        if (ax + x < 0 || bx + x < 0 || ax + x >= a.w || bx + x >= b.w) return Infinity;
        sum += Math.abs(a.px[y * a.w + ax + x] - b.px[y * b.w + bx + x]);
        n++;
    }
    return n ? sum / n : Infinity;
};

const boxes = new WeakMap(); // a frame's change since the one before it: asked again at every look, worked out once
/** What changed in frame `i` since the frame before it. */
export function changeAt(frames, i) {
    const known = boxes.get(frames[i]);
    if (known?.before === frames[i - 1]) return known.box;
    const box = changeBox(frames[i - 1], frames[i]);
    boxes.set(frames[i], { before: frames[i - 1], box });
    return box;
}

/** How alike two patches at one place are in shape, whatever their brightness: 1 is the same, 0 unrelated or empty. */
function alike(a, b, x0, y0, y1, w) {
    let n = 0, sa = 0, sb = 0, aa = 0, bb = 0, ab = 0;
    for (let y = y0; y <= y1; y++) for (let x = x0; x < x0 + w; x++) {
        const p = a.px[y * a.w + x], q = b.px[y * b.w + x];
        n++; sa += p; sb += q; aa += p * p; bb += q * q; ab += p * q;
    }
    const va = aa - (sa * sa) / n, vb = bb - (sb * sb) / n;
    return va / n < 60 || vb / n < 60 ? 0 : (ab - (sa * sb) / n) / Math.sqrt(va * vb);
}

/** The runs of small changes in one text row whose right edge moves right step by step, as typing makes them. */
function tracks(frames) {
    const out = [];
    for (let i = 1; i < frames.length; i++) {
        const b = changeAt(frames, i);
        if (!b || b.y1 - b.y0 > 30) continue; // nothing, or more than a row
        const win = frames[i].win;
        const row = out.filter((t) => t.win === win && Math.min(b.y1, t.at(-1).y1) - Math.max(b.y0, t.at(-1).y0) >= 0);
        const t = row.find((x) => b.x1 - x.at(-1).x1 >= 3 && b.x1 - x.at(-1).x1 <= 60);
        if (t) t.push({ i, ...b });
        // a caret blinking in its place is no new run; anything else may be the first letter, whatever was drawn in this row before
        else if (!row.some((x) => Math.abs(b.x1 - x.at(-1).x1) < 3)) out.push(Object.assign([{ i, ...b }], { win }));
        if (out.length > 60) out.shift();
    }
    return out;
}

/**
 * The first typed character shown. The same letter is typed again and again, so a terminal that takes it shows a row of equal
 * letters growing to the right. When the row has grown `steps` times, its first letter is found by walking left from the last ones,
 * and the answer is the earliest frame that shows a letter there. A spinner or a caret leaves no letters behind it, so it is never
 * taken for one. Returns `{ frame, cell, row, letters }` or null (not seen yet).
 */
export function firstTyped(frames, steps = 10) {
    for (const moves of tracks(frames).reverse()) {
        if (moves.length < steps + 1) continue;
        const end = moves.at(-1);
        const f = frames[end.i];
        const y0 = Math.min(...moves.map((m) => m.y0)), low = Math.max(...moves.map((m) => m.y1));
        const y1 = low - y0 >= 6 ? low - 2 : low; // without the lowest rows: Warp underlines and recolours a word some time after its letters are shown
        const back = f.px[y0 * f.w + Math.min(f.w - 1, end.x1 + 6)]; // the row's empty ground, right of the caret
        const inkAt = (x, w) => { let n = 0; for (let y = y0; y <= y1; y++) for (let k = 0; k < w; k++) n += Math.abs(f.px[y * f.w + x + k] - back); return n / (w * (y1 - y0 + 1)); };
        // The letters' own spacing, read from the row itself: the shortest shift that lays the last letters over the ones before.
        const jumps = moves.slice(1).map((m, k) => m.x1 - moves[k].x1).sort((a, b) => a - b);
        const from = Math.round(end.x1 - 12 - 2 * jumps[jumps.length >> 1]);
        const shifts = [];
        for (let c = Math.max(3, jumps[0] - 1); c <= jumps[jumps.length >> 1] + 1; c += 0.1) {
            let sum = 0;
            for (let k = 1; k <= 2; k++) sum += patchDiff(f, Math.round(from - k * c), f, from, y0, y1, 12);
            if (Number.isFinite(sum)) shifts.push([c, sum / 2]);
        }
        const best = Math.min(...shifts.map((x) => x[1]));
        const near = shifts.filter((x) => x[1] <= best + 0.25 * inkAt(from, 12)); // twice the spacing fits as well: the shortest is wanted
        if (!near.length) continue;
        const first = near.filter((x) => x[0] <= near[0][0] + 0.8);
        const cell = first[first.length >> 1][0];
        const width = Math.max(2, Math.floor(cell));
        // A letter's cell begins in the gap before it: the emptiest column.
        let at = from;
        for (let x = from; x > from - Math.ceil(cell); x--) if (inkAt(x, 1) < inkAt(at, 1)) at = x;
        const ink = inkAt(at, width);
        if (ink < 3) continue; // nothing stands where the last letters should be
        let left = at, letters = 1;
        for (let k = 1; k < 400; k++) {
            const guess = Math.round(left - cell); // from the letter just found, so a rounding error does not add up
            const here = [guess, guess - 1, guess + 1].map((x) => [patchDiff(f, x, f, at, y0, y1, width), x]).sort((p, q) => p[0] - q[0])[0];
            // The same letter falls differently on the pixel grid from cell to cell: ink enough is a letter too. The gap after the prompt ends the row.
            const there = inkAt(here[1], width);
            if (!(here[0] <= 0.45 * ink) && !(there >= 0.5 * ink && there <= 1.6 * ink)) break;
            left = here[1];
            letters++;
        }
        if (letters < steps / 2) continue;
        const shown = frames.find((g) => g.win === f.win && g.w === f.w && g.h === f.h && alike(g, f, left, y0, y1, width) >= 0.85);
        if (shown) return { frame: shown, cell: cell * 2, row: y0 * 2, letters };
    }
    return null;
}

/** A frame as a small grey PNG, for the evidence folder. */
export function png(f) {
    const raw = Buffer.alloc((f.w + 1) * f.h);
    for (let y = 0; y < f.h; y++) Buffer.from(f.px.buffer, f.px.byteOffset + y * f.w, f.w).copy(raw, y * (f.w + 1) + 1);
    const crcOf = (buf) => {
        let c = ~0;
        for (const b of buf) {
            c ^= b;
            for (let k = 0; k < 8; k++) c = c & 1 ? (c >>> 1) ^ 0xedb88320 : c >>> 1;
        }
        return ~c >>> 0;
    };
    const chunk = (kind, body) => {
        const head = Buffer.alloc(4);
        head.writeUInt32BE(body.length);
        const data = Buffer.concat([Buffer.from(kind), body]);
        const tail = Buffer.alloc(4);
        tail.writeUInt32BE(crcOf(data));
        return Buffer.concat([head, data, tail]);
    };
    const ihdr = Buffer.alloc(13);
    ihdr.writeUInt32BE(f.w, 0);
    ihdr.writeUInt32BE(f.h, 4);
    ihdr.set([8, 0, 0, 0, 0], 8);
    return Buffer.concat([Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]), chunk("IHDR", ihdr), chunk("IDAT", deflateSync(raw)), chunk("IEND", Buffer.alloc(0))]);
}

/**
 * The first moment a typed letter is on the screen. A Unix terminal shows letters before its prompt is there, so this is the
 * earlier of `ruled` (the time the row stood at the prompt) and the first step of any row of small changes that grows letter
 * by letter. `changes` are the picture-to-picture boxes `{ t, win, x0, x1, y0, y1 }`; `cell` is a letter's width in them.
 */
export function firstEcho(changes, cell, ruled) {
    const chains = [];
    for (const r of changes) {
        if (r.y1 - r.y0 > 11 || r.x1 - r.x0 > 6 * cell) continue; // more than a row, or more than a few letters
        const c = chains.findLast((k) => k.win === r.win && Math.abs(k.y - r.y1) <= 2 && r.x1 >= k.x);
        const step = c ? r.x1 - c.x : 0;
        if (c && step === 0) continue; // the caret blinking in its place
        if (c && step <= 4 * cell && r.x0 <= c.x + 2) {
            if (c.n === 1 && r.x0 <= c.x0) c.t = r.t; // what came before was the caret alone: this letter is the first
            c.n++;
            c.x = r.x1;
        } else chains.push({ win: r.win, y: r.y1, x: r.x1, x0: r.x0, t: r.t, n: 1 });
    }
    const chain = chains.find((c) => c.n >= 4);
    return chain ? Math.min(chain.t, ruled) : ruled;
}
