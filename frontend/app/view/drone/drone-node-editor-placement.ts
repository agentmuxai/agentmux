// Copyright 2026, AgentMux Corp.
//
// Where the selected node's editor overlay sits, in canvas flow pixels. Pure: the
// canvas passes the tile's place, the tile and editor widths, the measured canvas
// size and the viewport, and gets back a tile-relative style. Beside the tile when
// there is room (right first, then left, then clamped in); docked full-width at the
// bottom of the visible canvas when the pane is too narrow for tile + editor side
// by side — a 363px canvas cannot fit a 144 + 12 + 248 pair, and flipping to the
// tile's left there would put the editor offscreen (#50813).

/** The editor overlay's width beside the tile: the node's fields at a readable measure. */
export const EDITOR_W = 248;

/**
 * Whether the editor docks full-width at the canvas bottom: the visible flow width
 * (canvas width at the viewport zoom) cannot hold tile + editor side by side. Shared
 * with the canvas's edge fades, which stand down where the docked editor sits.
 */
export function editorDocksAtBottom(canvasWidth: number, zoom: number, tileW: number, editorW: number = EDITOR_W): boolean {
    return zoom > 0 && canvasWidth / zoom < tileW + 12 + editorW;
}

// How tall the overlay may grow beside the tile, and as a bottom dock (taller field
// lists scroll inside it).
const EDITOR_MAX_H = 480;
const EDITOR_DOCK_H = 360;

export interface EditorOverlayInput {
    node: { x: number; y: number };
    tileW: number;
    editorW: number;
    canvas: { w: number; h: number };
    viewport: { x: number; y: number; zoom: number };
}

/** The overlay's tile-relative style: place, used width and height cap, in flow pixels. */
export function editorOverlayStyle(input: EditorOverlayInput) {
    const { node, tileW, editorW, canvas, viewport } = input;
    const place = (x: number, y: number, width: number, maxH: number, anchorBottom = false) => ({
        left: `${x - node.x}px`,
        top: `${y - node.y}px`,
        width: `${width}px`,
        "max-height": `${maxH}px`,
        // Docked: y is the canvas bottom and the box translates up by its own height,
        // so short content sits at the bottom instead of floating at the cap box's top.
        ...(anchorBottom ? { transform: "translateY(-100%)" } : {}),
    });
    const right = node.x + tileW + 12;
    if (canvas.w <= 0 || canvas.h <= 0) return place(right, node.y, editorW, EDITOR_MAX_H);
    const zoom = viewport.zoom > 0 ? viewport.zoom : 1;
    const vx0 = -viewport.x / zoom;
    const vx1 = (canvas.w - viewport.x) / zoom;
    const vy0 = -viewport.y / zoom;
    const vy1 = (canvas.h - viewport.y) / zoom;
    if (editorDocksAtBottom(canvas.w, zoom, tileW, editorW)) {
        const dockH = Math.min(vy1 - vy0, EDITOR_DOCK_H);
        // Inset past the zoom controls (26px wide, 8px in, at the canvas's bottom-left):
        // they are a sibling stacking context above the viewport layer, so no z-index
        // on the overlay can lift it over them — the dock simply starts clear of them.
        const inset = Math.min(40 / zoom, (vx1 - vx0) / 4);
        return place(vx0 + inset, vy1, vx1 - vx0 - inset, dockH, true);
    }
    const left = node.x - 12 - editorW;
    let x = right;
    if (right + editorW > vx1) x = left >= vx0 ? left : Math.min(Math.max(right, vx0), vx1 - editorW);
    const maxH = Math.min(EDITOR_MAX_H, vy1 - vy0);
    const y = Math.min(Math.max(node.y, vy0), Math.max(vy0, vy1 - maxH));
    return place(x, y, editorW, maxH);
}
