// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Where every node of a tab's layout tree sits, as fractions of the tab's area (docs/specs/SPEC_PIN_TRANSFORM_FACILITY_2026_12_02.md §4
// step 1). A node's share of its parent's axis is its stored flex size over the sum of its siblings'. The stored tree is the only
// input, so a maximized pane and a minimized chip, which are display modes drawn over a tile, leave every rectangle as it is. The gap
// between panes and a chip's header are the engine's to draw. srv's twin is `rects_of` (crates/srv-core/src/backend/layout/place.rs);
// both are checked against tests/fixtures/layout-rects-vectors.json.

import { FlexDirection, type LayoutNode } from "./types";

/** A rectangle as fractions (0 to 1) of the tab's area. */
export type FracRect = { left: number; top: number; width: number; height: number };

const WHOLE: FracRect = { left: 0, top: 0, width: 1, height: 1 };

/** The rectangle of every node of `root`, by node id (parents before children; the root is the whole area). */
export function rectsOf(root: LayoutNode): Map<string, FracRect> {
    const out = new Map<string, FracRect>();
    const walk = (node: LayoutNode, rect: FracRect): void => {
        out.set(node.id, rect);
        const children = node.children ?? [];
        const total = children.reduce((sum, c) => sum + Math.max(c.size, 0), 0);
        const row = node.flexDirection === FlexDirection.Row;
        let before = 0;
        for (const child of children) {
            const share = total > 0 ? Math.max(child.size, 0) / total : 1 / children.length;
            walk(
                child,
                row
                    ? { ...rect, left: rect.left + before * rect.width, width: share * rect.width }
                    : { ...rect, top: rect.top + before * rect.height, height: share * rect.height }
            );
            before += share;
        }
    };
    walk(root, WHOLE);
    return out;
}
