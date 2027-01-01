// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The lines from a lead to its reports in other computers' sections: in right angles, down the gaps between the sections
 * and between the cards, never over a card or a section's strip. One search from the lead finds them all, so lines that
 * go the same way run as one.
 */

import type { Pt } from "./atlas-edge-path";
import type { Gaps } from "./atlas-layout";

export interface Box {
    x: number;
    y: number;
    w: number;
    h: number;
}

export interface CrossRoom {
    cards: ReadonlyMap<string, Box>;
    frames: readonly (Box & { key: string })[];
    /** The height of a section's strip. */
    strip: number;
    gaps: Gaps;
}

/** What a corner costs, in map pixels, and what a stretch costs inside a section it ends in, in one it only passes, and right along an outline. */
const BEND = 16;
const INSIDE = 2.5;
const FOREIGN = 10;
const ALONG = 6;
/** What a stretch costs where another lead's line already runs, and what a turn or an end on that line does: the two would read as one. */
const SHARED = 8;
const TOUCH = 500;

/** How near a line may come to a card it does not end at, or to an outline: just under the middle of the room between the two. */
const clearOf = (gaps: Gaps) => gaps.side / 2 - 0.1;

const within = (b: Box, x: number, y: number) => x > b.x && x < b.x + b.w && y > b.y && y < b.y + b.h;
/** The lanes in order; of two in the gaps so near that their lines would look like one drawn double, only the first. */
const inOrder = (gaps: Set<number>, middles: Set<number>, near: number) => {
    const kept: number[] = [];
    for (const v of [...gaps].sort((a, b) => a - b)) if (kept.length === 0 || v - kept[kept.length - 1] > near) kept.push(v);
    return [...new Set([...kept, ...middles])].sort((a, b) => a - b);
};

/** Whether the stretch runs beside one of the box's sides, nearer than `by`: it would read as part of the outline. */
function runsAlong(b: Box, p: Pt, q: Pt, by: number): boolean {
    const near = (v: number, side: number) => Math.abs(v - side) < by;
    if (p.y === q.y) return Math.max(p.x, q.x) > b.x && Math.min(p.x, q.x) < b.x + b.w && (near(p.y, b.y) || near(p.y, b.y + b.h));
    return Math.max(p.y, q.y) > b.y && Math.min(p.y, q.y) < b.y + b.h && (near(p.x, b.x) || near(p.x, b.x + b.w));
}

/** A queue of [cost, state], the least first. */
class Queue {
    private a: [number, number][] = [];

    push(item: [number, number]) {
        const a = this.a;
        let i = a.push(item) - 1;
        while (i > 0) {
            const up = (i - 1) >> 1;
            if (a[up][0] <= a[i][0]) return;
            [a[up], a[i]] = [a[i], a[up]];
            i = up;
        }
    }

    pop(): [number, number] | undefined {
        const a = this.a;
        const top = a[0];
        const last = a.pop();
        if (!last || a.length === 0) return top;
        a[0] = last;
        for (let i = 0; ; ) {
            let least = i;
            for (const c of [2 * i + 1, 2 * i + 2]) if (c < a.length && a[c][0] < a[least][0]) least = c;
            if (least === i) return top;
            [a[least], a[i]] = [a[i], a[least]];
            i = least;
        }
    }
}

/** The places a line may turn at: the middle of the gaps, beside each card, and the cards' own middles. */
function lanes(room: CrossRoom): { xs: number[]; ys: number[] } {
    const xs = new Set<number>();
    const ys = new Set<number>();
    const midX = new Set<number>();
    const midY = new Set<number>();
    const { gaps } = room;
    for (const f of room.frames) {
        // Halfway to the next section, and halfway between its outline and its cards.
        const outX = (gaps.region - gaps.side * 2) / 2;
        const outY = (gaps.region - gaps.side) / 2;
        const inside = gaps.side / 2;
        xs.add(f.x - outX).add(f.x + f.w + outX).add(f.x + inside).add(f.x + f.w - inside);
        ys.add(f.y - outY).add(f.y + f.h + outY).add(f.y + room.strip + inside).add(f.y + f.h - inside);
        for (const c of room.cards.values()) {
            if (!within(f, c.x + 1, c.y + 1)) continue;
            midX.add(c.x + c.w / 2);
            if (c.x - gaps.x / 2 > f.x) xs.add(c.x - gaps.x / 2);
            if (c.x + c.w + gaps.x / 2 < f.x + f.w) xs.add(c.x + c.w + gaps.x / 2);
            midY.add(c.y + Math.round(c.h / 2));
            if (c.y - gaps.reportRow / 2 > f.y + room.strip) ys.add(c.y - gaps.reportRow / 2);
        }
    }
    const near = clearOf(gaps) * 0.75;
    return { xs: inOrder(xs, midX, near), ys: inOrder(ys, midY, near) };
}

/** The places of a layout that lines can take, and what a stretch between two costs, which is the same for every search on it. */
interface Grid {
    xs: number[];
    ys: number[];
    /** The stretch from the place `n` to the next one, right (`way` 0) or down (1): Infinity where a card or a strip is in the way. */
    cost: (n: number, way: 0 | 1, foreign: readonly boolean[]) => number;
}

function makeGrid(room: CrossRoom): Grid {
    const { xs, ys } = lanes(room);
    const nx = xs.length;
    const clear = clearOf(room.gaps);
    const reach = (b: Box, by: number) => ({ x1: b.x - by, x2: b.x + b.w + by, y1: b.y - by, y2: b.y + b.h + by });
    const walls = [...[...room.cards.values()].map((c) => reach(c, clear)), ...room.frames.map((f) => reach({ x: f.x, y: f.y, w: f.w, h: room.strip }, 0))];
    const inRow = ys.map((y) => walls.filter((b) => y > b.y1 && y < b.y2));
    const inCol = xs.map((x) => walls.filter((b) => x > b.x1 && x < b.x2));
    // Worked out on first use, by 2n + way: the cost outside every section, and the section the stretch is in.
    const plain = new Float64Array(nx * ys.length * 2).fill(Number.NaN);
    const section = new Int16Array(plain.length);
    const look = (n: number, way: 0 | 1) => {
        const [c, r] = [n % nx, Math.floor(n / nx)];
        const p = { x: xs[c], y: ys[r] };
        const q = way === 0 ? { x: xs[c + 1], y: p.y } : { x: p.x, y: ys[r + 1] };
        const blocked = way === 0 ? inRow[r].some((b) => q.x > b.x1 && p.x < b.x2) : inCol[c].some((b) => q.y > b.y1 && p.y < b.y2);
        if (blocked) return Number.POSITIVE_INFINITY;
        section[n * 2 + way] = room.frames.findIndex((f) => within(f, (p.x + q.x) / 2, (p.y + q.y) / 2));
        return (way === 0 ? q.x - p.x : q.y - p.y) * (room.frames.some((f) => runsAlong(f, p, q, clear)) ? ALONG : 1);
    };
    const cost: Grid["cost"] = (n, way, foreign) => {
        const k = n * 2 + way;
        if (Number.isNaN(plain[k])) plain[k] = look(n, way);
        const at = section[k];
        return plain[k] * (at < 0 ? 1 : foreign[at] ? FOREIGN : INSIDE);
    };
    return { xs, ys, cost };
}

const grids = new WeakMap<CrossRoom, Grid>();

function gridOf(room: CrossRoom): Grid {
    const grid = grids.get(room) ?? makeGrid(room);
    grids.set(room, grid);
    return grid;
}

/** Where the lines `taken` run on the grid: the places on them, their corners, and the stretches from a place to the next one right and down. */
function marksOf(taken: readonly (readonly Pt[])[], xs: readonly number[], ys: readonly number[]) {
    const nx = xs.length;
    const [on, corner, right, down] = Array.from({ length: 4 }, () => new Uint8Array(nx * ys.length));
    for (const pts of taken) {
        pts.slice(1).forEach((q, i) => {
            const p = pts[i];
            const [x1, x2, y1, y2] = [Math.min(p.x, q.x), Math.max(p.x, q.x), Math.min(p.y, q.y), Math.max(p.y, q.y)];
            const cols = xs.flatMap((x, c) => (x >= x1 && x <= x2 ? [c] : []));
            const rows = ys.flatMap((y, r) => (y >= y1 && y <= y2 ? [r] : []));
            for (const r of rows) {
                for (const c of cols) {
                    const n = r * nx + c;
                    on[n] = 1;
                    if (c !== cols[cols.length - 1]) right[n] = 1;
                    if (r !== rows[rows.length - 1]) down[n] = 1;
                    if ((xs[c] === p.x && ys[r] === p.y) || (xs[c] === q.x && ys[r] === q.y)) corner[n] = 1;
                }
            }
        });
    }
    return { on, corner, right, down };
}

interface Port {
    /** The place on the grid beside the card. */
    n: number;
    /** The line reaches the card from its side, not from over it. */
    across: boolean;
    edge: Pt;
}

/** The corners only. */
function straightened(pts: readonly Pt[]): Pt[] {
    const apart = pts.filter((p, i) => i === 0 || p.x !== pts[i - 1].x || p.y !== pts[i - 1].y);
    return apart.filter((p, i) => {
        const [a, b] = [apart[i - 1], apart[i + 1]];
        return !a || !b || !((a.x === p.x && p.x === b.x) || (a.y === p.y && p.y === b.y));
    });
}

/**
 * The line from the card `from` to each of `to`, by key, apart from the lines `taken` where there is a way; one that no gap
 * leads to is left out. What the searches of a layout share is kept by `room`: give the same one for the same layout.
 */
export function crossRoutes(from: string, to: readonly string[], room: CrossRoom, taken: readonly (readonly Pt[])[] = []): Map<string, Pt[]> {
    const out = new Map<string, Pt[]>();
    const start = room.cards.get(from);
    if (!start) return out;
    const { xs, ys, cost } = gridOf(room);
    const ends = [start, ...to.flatMap((k) => room.cards.get(k) ?? [])];
    const foreign = room.frames.map((f) => !ends.some((c) => within(f, c.x + 1, c.y + 1)));
    const [nx, ny] = [xs.length, ys.length];
    const clear = clearOf(room.gaps);
    const pt = (n: number): Pt => ({ x: xs[n % nx], y: ys[Math.floor(n / nx)] });
    const marks = marksOf(taken, xs, ys);

    /** The places beside a card that its line can end at: left, right or over it, never its foot, where its own reports' lines start. */
    const ports = (c: Box): Port[] => {
        const midX = c.x + c.w / 2;
        const midY = c.y + Math.round(c.h / 2);
        const row = ys.indexOf(midY);
        const top = ys.findLastIndex((y) => y <= c.y - clear);
        const left = xs.findLastIndex((x) => x <= c.x - clear);
        const right = xs.findIndex((x) => x >= c.x + c.w + clear);
        const found: Port[] = [];
        if (left >= 0) found.push({ n: row * nx + left, across: true, edge: { x: c.x, y: midY } });
        if (right >= 0) found.push({ n: row * nx + right, across: true, edge: { x: c.x + c.w, y: midY } });
        if (top >= 0) found.push({ n: top * nx + xs.indexOf(midX), across: false, edge: { x: midX, y: c.y } });
        return found.filter((p) => Math.abs(pt(p.n).x - p.edge.x) + Math.abs(pt(p.n).y - p.edge.y) <= room.gaps.x);
    };

    // A state is a place and the way it was reached: 2n from a side, 2n + 1 from over or under it.
    const best = new Float64Array(nx * ny * 2).fill(Number.POSITIVE_INFINITY);
    const before = new Int32Array(nx * ny * 2).fill(-1);
    const queue = new Queue();
    const first = new Map<number, Pt>();
    for (const p of ports(start)) {
        const s = p.n * 2 + (p.across ? 0 : 1);
        best[s] = 0;
        first.set(s, p.edge);
        queue.push([0, s]);
    }
    for (let item = queue.pop(); item; item = queue.pop()) {
        const [c, s] = item;
        if (c > best[s]) continue;
        const n = s >> 1;
        const x = n % nx;
        const y = Math.floor(n / nx);
        const next = [x > 0 ? n - 1 : -1, x < nx - 1 ? n + 1 : -1, y > 0 ? n - nx : -1, y < ny - 1 ? n + nx : -1];
        next.forEach((m, i) => {
            if (m < 0) return;
            const way = i < 2 ? 0 : 1;
            const shared = (way === 0 ? marks.right : marks.down)[Math.min(n, m)] ? SHARED : 1;
            const turn = way === (s & 1) ? 0 : BEND + marks.on[n] * TOUCH;
            const total = c + cost(Math.min(n, m), way, foreign) * shared + turn + marks.corner[m] * TOUCH;
            const t = m * 2 + way;
            if (total >= best[t]) return;
            best[t] = total;
            before[t] = s;
            queue.push([total, t]);
        });
    }

    for (const key of to) {
        const card = room.cards.get(key);
        if (!card) continue;
        let least = { total: Number.POSITIVE_INFINITY, s: -1, edge: start as Pt };
        for (const p of ports(card)) {
            for (const way of [0, 1]) {
                const s = p.n * 2 + way;
                const total = best[s] + (way === (p.across ? 0 : 1) ? 0 : BEND) + marks.on[p.n] * TOUCH;
                if (total < least.total) least = { total, s, edge: p.edge };
            }
        }
        if (least.s < 0) continue;
        const back: Pt[] = [least.edge];
        let s = least.s;
        for (; before[s] >= 0; s = before[s]) back.push(pt(s >> 1));
        back.push(pt(s >> 1), first.get(s)!);
        out.set(key, straightened(back.reverse()));
    }
    return out;
}
