// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The line from a lead's node to a report's. A report on the row under its lead is reached by a curve from the lead's
 * bottom to the report's top. A report the layout wrapped onto a later row (`reportCols` in atlas-layout.ts) would
 * have that curve run behind the cards of the rows above it and come out of the bottom of one of them, as if it were
 * that card's report; its line instead runs along the top of the first row, down the gap left of the report's column,
 * and into the card's left side, so it crosses no card. Which reports were wrapped is the layout's to say
 * (`AtlasLayout.wrapped`): a line between agents of two machines, or to a report of another lead, can also run far
 * down the map, and is still the curve. An upward line in one column (a further lead that reports to the agent it also
 * leads) would run through both cards under the reports-to line, so it leaves the lower card's right side, runs up the
 * gap right of the column, and enters the upper card's right side. Upward lines across columns keep the curve.
 */

import { GAP_X, GAP_Y, NODE_H, NODE_W } from "./atlas-layout";

export interface Pt {
    x: number;
    y: number;
}

/** A node's top left and, when it is taller than `NODE_H` (it lists tasks), its height. */
type Anchor = Pt & { h?: number };

/** The two gaps a wrapped report's line runs along the middle of. */
interface EdgeGaps {
    x: number;
    level: number;
}

const FULL: EdgeGaps = { x: GAP_X, level: GAP_Y };

/** How round the corners of a wrapped report's line are. */
const CORNER_R = 8;

/**
 * The corners of the line to a report the layout wrapped onto a later row. The line leaves the lead's bottom, runs
 * along the middle of the gap above the first row, goes down the gap left of the report's column to the middle of its
 * card, and ends at the card's left edge. `gaps` are the layout's (`AtlasLayout.gaps`): the gap under the lead's row
 * and the one between two columns, which close up as the map is zoomed in.
 */
export function wrappedRoute(from: Anchor, to: Anchor, gaps: EdgeGaps = FULL): Pt[] {
    const x1 = from.x + NODE_W / 2;
    const y1 = from.y + (from.h ?? NODE_H);
    const bus = y1 + gaps.level / 2;
    const railX = to.x - gaps.x / 2;
    const yMid = to.y + (to.h ?? NODE_H) / 2;
    const pts: Pt[] = [{ x: x1, y: y1 }];
    if (Math.abs(railX - x1) >= 1) pts.push({ x: x1, y: bus }, { x: railX, y: bus });
    pts.push({ x: railX, y: yMid }, { x: to.x, y: yMid });
    return pts;
}

/**
 * The route of an upward line in one column (an also-lead that reports to the agent it also leads): out the lower card's
 * right side, up the gap right of the column, into the upper card's right side, clear of both cards and of the
 * reports-to line on the centre line between them. `gaps` are the layout's: the gap between two columns, which closes as
 * the map is zoomed in.
 */
export function reverseRoute(from: Anchor, to: Anchor, gaps: EdgeGaps = FULL): Pt[] {
    const x1 = from.x + NODE_W;
    const y1 = from.y + (from.h ?? NODE_H) / 2;
    const x2 = to.x + NODE_W;
    const y2 = to.y + (to.h ?? NODE_H) / 2;
    const railX = Math.max(x1, x2) + gaps.x / 2;
    return [
        { x: x1, y: y1 },
        { x: railX, y: y1 },
        { x: railX, y: y2 },
        { x: x2, y: y2 },
    ];
}

/** A polyline as a path with rounded corners. */
function roundedPath(pts: readonly Pt[]): string {
    let d = `M${pts[0].x},${pts[0].y}`;
    for (let i = 1; i < pts.length; i++) {
        const prev = pts[i - 1];
        const at = pts[i];
        const next = pts[i + 1];
        if (!next) {
            d += ` L${at.x},${at.y}`;
            continue;
        }
        const inLen = Math.hypot(at.x - prev.x, at.y - prev.y);
        const outLen = Math.hypot(next.x - at.x, next.y - at.y);
        const r = Math.min(CORNER_R, inLen / 2, outLen / 2);
        const before = { x: at.x - ((at.x - prev.x) / inLen) * r, y: at.y - ((at.y - prev.y) / inLen) * r };
        const after = { x: at.x + ((next.x - at.x) / outLen) * r, y: at.y + ((next.y - at.y) / outLen) * r };
        d += ` L${before.x},${before.y} Q${at.x},${at.y} ${after.x},${after.y}`;
    }
    return d;
}

/** The path of a line from a lead's node to a report's; `wrapped`: the layout wrapped that report onto a later row. */
export function edgePath(from: Anchor, to: Anchor, wrapped = false, gaps: EdgeGaps = FULL): string {
    if (wrapped) return roundedPath(wrappedRoute(from, to, gaps));
    if (from.x === to.x && to.y < from.y) return roundedPath(reverseRoute(from, to, gaps));
    const x1 = from.x + NODE_W / 2;
    const y1 = from.y + (from.h ?? NODE_H);
    const x2 = to.x + NODE_W / 2;
    const y2 = to.y;
    const mid = (y1 + y2) / 2;
    return `M${x1},${y1} C${x1},${mid} ${x2},${mid} ${x2},${y2}`;
}

/** Points along the line from a lead's node to a report's, as a polyline, for what must keep clear of it (a task's number). */
export function edgePoints(from: Anchor, to: Anchor, wrapped = false, gaps: EdgeGaps = FULL): Pt[] {
    if (wrapped) return wrappedRoute(from, to, gaps);
    if (from.x === to.x && to.y < from.y) return reverseRoute(from, to, gaps);
    const x1 = from.x + NODE_W / 2;
    const y1 = from.y + (from.h ?? NODE_H);
    const x2 = to.x + NODE_W / 2;
    const y2 = to.y;
    const mid = (y1 + y2) / 2;
    const STEPS = 12;
    return Array.from({ length: STEPS + 1 }, (_, i) => {
        const t = i / STEPS;
        const u = 1 - t;
        return {
            x: u ** 3 * x1 + 3 * u * u * t * x1 + 3 * u * t * t * x2 + t ** 3 * x2,
            y: u ** 3 * y1 + 3 * u * u * t * mid + 3 * u * t * t * mid + t ** 3 * y2,
        };
    });
}
