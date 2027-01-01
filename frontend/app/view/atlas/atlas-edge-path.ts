// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The line from a lead's node to a report's in the same section, in right angles: down from the lead, along the gap
 * under it, and down to the report. A report the layout wrapped onto a later row (`AtlasLayout.wrapped`) would have its
 * line run behind the cards over it, so that line goes down beside the report's column and into the card's side: the
 * left, or the right where a lower lead's line is at the left (`AtlasLayout.atRight`).
 * A line up in one column (a further lead that reports to the agent it also leads) goes up at the right of the column.
 * The lines between two sections are atlas-cross-route.ts's.
 */

import { gapsAt, NODE_H, NODE_W, type Gaps } from "./atlas-layout";

export interface Pt {
    x: number;
    y: number;
}

/** A node's top left and, when it is taller than `NODE_H` (it lists tasks), its height. */
type Anchor = Pt & { h?: number };

/** The gaps a line runs in: under the lead, and between a card and its section's outline. */
type LineGaps = Pick<Gaps, "level" | "side">;

/** How far from its card a line runs down a column: inside the section's outline, clear of both. */
const beside = (gaps: LineGaps) => gaps.side / 2;

/** The corners of the line to a report on a later row: along the gap under the lead, down beside the column, into the card's side. */
function wrappedRoute(from: Anchor, to: Anchor, gaps: LineGaps, atRight: boolean): Pt[] {
    const x1 = from.x + NODE_W / 2;
    const y1 = from.y + (from.h ?? NODE_H);
    const bus = y1 + gaps.level / 2;
    const side = atRight ? to.x + NODE_W : to.x;
    const railX = atRight ? side + beside(gaps) : side - beside(gaps);
    const yMid = to.y + (to.h ?? NODE_H) / 2;
    return [{ x: x1, y: y1 }, { x: x1, y: bus }, { x: railX, y: bus }, { x: railX, y: yMid }, { x: side, y: yMid }];
}

/** The corners of a line up in one column: out of the lower card's right side, and into the upper one's. */
function reverseRoute(from: Anchor, to: Anchor, gaps: LineGaps): Pt[] {
    const right = from.x + NODE_W;
    const y1 = from.y + (from.h ?? NODE_H) / 2;
    const y2 = to.y + (to.h ?? NODE_H) / 2;
    const railX = right + beside(gaps);
    return [{ x: right, y: y1 }, { x: railX, y: y1 }, { x: railX, y: y2 }, { x: right, y: y2 }];
}

/** The corners of a line from a lead's node to a report's; `wrapped`: the layout wrapped that report onto a later row. */
export function edgePoints(from: Anchor, to: Anchor, wrapped = false, gaps: LineGaps = gapsAt(1), atRight = false): Pt[] {
    const x1 = from.x + NODE_W / 2;
    const y1 = from.y + (from.h ?? NODE_H);
    const x2 = to.x + NODE_W / 2;
    const under = to.y - y1;
    if (from.x === to.x && under < 0) return reverseRoute(from, to, gaps);
    // Further down than the row under the lead: as a wrapped one, past the cards between.
    if (wrapped || under <= 0 || under > gaps.level + 1) return wrappedRoute(from, to, gaps, atRight);
    if (Math.abs(x1 - x2) < 1) return [{ x: x1, y: y1 }, { x: x2, y: to.y }];
    const bus = y1 + gaps.level / 2;
    return [{ x: x1, y: y1 }, { x: x1, y: bus }, { x: x2, y: bus }, { x: x2, y: to.y }];
}

/** Corners as the path of a line. */
export const linePath = (pts: readonly Pt[]): string => pts.map((p, i) => `${i === 0 ? "M" : "L"}${p.x},${p.y}`).join(" ");
