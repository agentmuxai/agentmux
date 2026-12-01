// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The window's pin band: the panes pinned to the window sit in one band along one edge of the content area, above
// whichever window tab is showing (docs/specs/SPEC_PIN_PANE_TO_WINDOW_2026_11_23.md). The server keeps the list on the
// workspace (`pins`) and the pinned panes in a hidden shelf tab (`pinshelftabid`); the band draws that tab.

/** One pin band: where it is, how thick, and the panes in it. */
export type PinBand = {
    shelfTabId: string;
    edge: PinEdge;
    /** The band's thickness as a fraction (0..1) of the content area across its axis. */
    size: number;
    blockIds: string[];
};

/** The workspace's pin band; null when nothing is pinned. */
export function pinBandOf(ws: Pick<Workspace, "pinshelftabid" | "pins"> | null | undefined): PinBand | null {
    const pins = ws?.pins ?? [];
    if (!ws?.pinshelftabid || pins.length === 0) return null;
    const ordered = [...pins].sort((a, b) => a.order - b.order);
    return {
        shelfTabId: ws.pinshelftabid,
        edge: ordered[0].edge,
        size: Math.max(...ordered.map((p) => p.size)),
        blockIds: ordered.map((p) => p.blockid),
    };
}

/** Whether `blockId` is pinned to the window: it has a pin, or it is another tab of a pinned pane's stack
 *  (`shelfBlockIds`: the blocks the pin shelf holds; only one tab of a pinned pane has a pin). */
export function isPinned(ws: Pick<Workspace, "pins"> | null | undefined, blockId: string, shelfBlockIds: readonly string[] = []): boolean {
    return (ws?.pins ?? []).some((p) => p.blockid === blockId) || shelfBlockIds.includes(blockId);
}

/** A rectangle: left and top edges and the size. */
export type Rect = { left: number; top: number; width: number; height: number };

/** How far, in pixels, a pane may fall short of the area and still count as running its whole length: the box a pane is
 *  measured by is a few pixels inside the area (its own border and padding). */
const EDGE_SLACK = 4;

/** The edge of `area` that `pane` is nearest to. A pane that runs the whole length of an edge (a full-height column, a
 *  full-width row) is pinned to one of those edges, the nearer; any other pane to the nearest edge. A pane that fills the
 *  area is nearest the left. */
export function nearestEdge(pane: Rect, area: Rect): PinEdge {
    const fullHeight = pane.height >= area.height - EDGE_SLACK;
    const fullWidth = pane.width >= area.width - EDGE_SLACK;
    const gaps: [PinEdge, number, boolean][] = [
        ["left", pane.left - area.left, fullHeight],
        ["top", pane.top - area.top, fullWidth],
        ["right", area.left + area.width - (pane.left + pane.width), fullHeight],
        ["bottom", area.top + area.height - (pane.top + pane.height), fullWidth],
    ];
    const spanned = gaps.filter((g) => g[2]);
    const among = spanned.length > 0 ? spanned : gaps;
    // The nearest; the first of the order above on a tie.
    return among.reduce((best, g) => (g[1] < best[1] - 0.5 ? g : best))[0];
}

/** How thick the band is when `pane` is pinned: the pane's own width or height across the band's axis (a fraction of the
 *  area), kept within the server's limits. */
export function sizeFor(edge: PinEdge, pane: Rect, area: Rect): number {
    const across = edge === "left" || edge === "right" ? pane.width / area.width : pane.height / area.height;
    return Number.isFinite(across) ? Math.min(0.5, Math.max(0.1, across)) : 0.3;
}

/** The flex direction of the box that holds the band and the tab area, and the band's own style. */
export function bandLayout(edge: PinEdge, size: number): { direction: "row" | "column"; band: Record<string, string> } {
    const across = edge === "left" || edge === "right";
    const pct = `${(size * 100).toFixed(3)}%`;
    return {
        direction: across ? "row" : "column",
        band: {
            [across ? "width" : "height"]: pct,
            "flex-shrink": "0",
            order: edge === "left" || edge === "top" ? "-1" : "1",
        },
    };
}
