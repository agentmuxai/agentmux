// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * How the Shortcuts pane's tiles fit the room they have: the biggest square tile that puts all of them
 * in the area, with no scrolling. The tiles shrink with the pane, and when they get really small the gaps
 * between them shrink too (a gap is a share of the tile, with a floor and a ceiling). A big pane does not
 * make them huge: a tile never passes `MAX_TILE`.
 */

export interface GridFit {
    /** Tiles in a row. */
    cols: number;
    /** A tile's side, px. */
    tile: number;
    /** The gap between tiles, px. */
    gap: number;
}

/** The biggest tile: a large pane leaves room around the grid rather than stretching it. */
export const MAX_TILE = 112;
/** The smallest tile a pane too small for any bigger one gets (the grid clips; it never scrolls). */
export const MIN_TILE = 10;
const GAP_SHARE = 0.12;
const GAP_MIN = 1;
const GAP_MAX = 12;

/** What an area that has not been measured yet gets (a few tiles in a row); the next measure replaces it. */
const UNMEASURED: GridFit = { cols: 4, tile: 56, gap: 6 };

const gapOf = (tile: number): number => Math.min(GAP_MAX, Math.max(GAP_MIN, Math.round(tile * GAP_SHARE)));

/** The tile side that `cols` columns and `rows` rows fit in `width` by `height`, with the gap that tile brings. */
function sideFor(cols: number, rows: number, width: number, height: number): { tile: number; gap: number } {
    // The gap depends on the tile and the tile on the gap: a few rounds settle it.
    let gap = GAP_MAX;
    let tile = 0;
    for (let i = 0; i < 4; i++) {
        tile = Math.min((width - (cols - 1) * gap) / cols, (height - (rows - 1) * gap) / rows);
        gap = gapOf(Math.max(tile, 0));
    }
    tile = Math.min((width - (cols - 1) * gap) / cols, (height - (rows - 1) * gap) / rows);
    return { tile, gap };
}

/**
 * The columns, tile and gap that put `count` tiles in an area `width` by `height` px: the arrangement with the biggest
 * tile. For the same size the one whose shape is nearest the area's wins (a wide pane gets a wide grid). An area not measured yet (0 by 0)
 * gets a default.
 */
export function fitGrid(count: number, width: number, height: number): GridFit {
    if (count <= 0) return { cols: 1, tile: MIN_TILE, gap: GAP_MIN };
    if (!(width > 0) || !(height > 0)) return { ...UNMEASURED, cols: Math.min(count, UNMEASURED.cols) };
    let best: (GridFit & { off: number }) | undefined;
    for (let cols = 1; cols <= count; cols++) {
        const rows = Math.ceil(count / cols);
        const { tile, gap } = sideFor(cols, rows, width, height);
        const side = Math.floor(Math.min(MAX_TILE, tile));
        // How far the grid's shape is from the area's: of two arrangements with the same tile, the nearer one wins.
        const off = Math.abs(Math.log((cols / rows) / (width / height)));
        if (!best || side > best.tile || (side === best.tile && off < best.off)) best = { cols, tile: side, gap, off };
    }
    const fit = best as GridFit & { off: number };
    return { cols: fit.cols, tile: Math.max(MIN_TILE, fit.tile), gap: fit.gap };
}
