// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { createRoot, createSignal } from "solid-js";
import { describe, expect, it } from "vitest";

import { setupAutoLayoutEffects } from "./drone-auto-layout-effects";
import { boxOutsideView, pointsBox, unionBox } from "./drone-fit";

// Twelve tiles in two columns (the column count a 380 px pane keeps), laid out as the engine would at 520 px.
const POSITIONS: Record<string, { x: number; y: number }> = {};
const NODES = Array.from({ length: 12 }, (_, i) => {
    const id = `n${i}`;
    POSITIONS[id] = { x: 12 + (i % 2) * 164, y: 12 + Math.floor(i / 2) * 96 };
    return { id, position: { x: 0, y: 0 }, data: { kind: "agent" } };
});
const BOX = { minX: 12, minY: 12, maxX: 12 + 164 + 144, maxY: 12 + 5 * 96 + 76 };

function mount(
    size0: { w: number; h: number },
    opts: { bends?: Record<string, Array<{ x: number; y: number }>> | null; edges?: Array<{ id: string; source: string; target: string }> } = {},
) {
    const [size, setSize] = createSignal(size0);
    const [view, setView] = createSignal({ x: 0, y: 0, zoom: 1 });
    const [derived, setDerived] = createSignal<Record<string, { x: number; y: number }> | null>(POSITIONS);
    const [bends] = createSignal<Record<string, Array<{ x: number; y: number }>> | null>(opts.bends ?? null);
    const [animated, setAnimated] = createSignal<Record<string, { x: number; y: number }> | null>(null);
    const [selected, setSelected] = createSignal<string | null>(null);
    const [gestures, setGestures] = createSignal(0);
    const requests: number[] = [];
    let rect = { width: size0.w, height: size0.h };
    const m = {
        canvasSizeAtom: size,
        viewportAtom: view,
        // The real model's setViewport patches; mirror it so partial updates keep the zoom.
        setViewport: (patch: { x?: number; y?: number; zoom?: number }) => setView((v) => ({ ...v, ...patch })),
        viewportGestureAtom: gestures,
        noteViewportGesture: () => setGestures((n) => n + 1),
        layoutModeAtom: () => "auto" as const,
        layoutOpeningAtom: () => 1,
        derivedPositionsAtom: derived,
        derivedBendsAtom: bends,
        animatedPositionsAtom: animated,
        selectedAtom: selected,
        draftAtom: () => ({ graph: { nodes: NODES, edges: opts.edges ?? [] } }),
        requestAutoLayout: (wrapWidth: number) => {
            requests.push(wrapWidth);
        },
    };
    const s = { m, el: { getBoundingClientRect: () => rect } } as never;
    const dispose = createRoot((d) => {
        setupAutoLayoutEffects(s);
        return d;
    });
    const resize = (w: number, h: number = size0.h) => {
        rect = { width: w, height: h };
        setSize({ w, h });
    };
    return { view, setView, resize, dispose, requests, setDerived, setAnimated, setSelected, bumpGesture: () => setGestures((n) => n + 1) };
}

describe("canvas framing on a resize", () => {
    it("frames the layout again when a narrower pane, with the same column count, pushes tiles past an edge", async () => {
        const { view, resize, dispose } = mount({ w: 380, h: 216 });
        await Promise.resolve();
        // The first layout landed in a view that holds it; make a resize that does not.
        resize(380, 120);
        await Promise.resolve();
        expect(boxOutsideView(BOX, view(), { w: 380, h: 120 })).toBe(false);
        dispose();
    });

    it("frames a landed layout's edge bends too, not just its tiles", async () => {
        // A bent edge whose gutter point falls far below the tiles: framing the tiles
        // alone would leave that wire below the canvas.
        const bends = { e0: [{ x: 156, y: 50 }, { x: 100, y: 900 }, { x: 12, y: 167 }] };
        const { view, dispose } = mount({ w: 380, h: 216 }, { bends, edges: [{ id: "e0", source: "n0", target: "n2" }] });
        await Promise.resolve();
        await Promise.resolve();
        const drawn = unionBox(BOX, pointsBox([{ x: 100, y: 900 }]))!;
        expect(boxOutsideView(drawn, view(), { w: 380, h: 216 })).toBe(false);
        dispose();
    });

    it("frames a loop channel below a drawing whose tiles all sit above y = 0", async () => {
        // Manual positions can drag every tile above y = -76; the loop channel then
        // runs below a negative bottom, and Fit must frame that same channel the
        // render draws (one shared lowestTileBottom), not one clamped at y = 0.
        const { view, setDerived, dispose } = mount({ w: 380, h: 216 }, { edges: [{ id: "loop", source: "n11", target: "n0" }] });
        await Promise.resolve();
        const shifted = Object.fromEntries(Object.entries(POSITIONS).map(([id, p]) => [id, { x: p.x, y: p.y - 600 }]));
        setDerived(shifted);
        await Promise.resolve();
        await Promise.resolve();
        // Tiles span y -588..-32; the lane-0 channel runs at -32 + 28 = -4.
        const drawn = { minX: 12, minY: -588, maxX: 320, maxY: -4 };
        expect(boxOutsideView(drawn, view(), { w: 380, h: 216 })).toBe(false);
        dispose();
    });

    it("leaves a zoomed-in view alone when the pane only widens (tiles past the edge by choice)", async () => {
        const { view, setView, resize, dispose } = mount({ w: 520, h: 900 });
        await Promise.resolve();
        // Zoomed in: the laid-out box (320px wide in flow) reaches past the 520px pane's
        // visible flow width (520 / 2 = 260), so a refit check would fire if it ran.
        setView({ x: 0, y: 0, zoom: 2 });
        await Promise.resolve();
        const before = view();
        resize(528);
        await Promise.resolve();
        expect(view()).toEqual(before);
        dispose();
    });

    it("leaves a zoomed-in view alone when a widen costs a few px of height (area still grew)", async () => {
        const { view, setView, resize, dispose } = mount({ w: 300, h: 809 });
        await Promise.resolve();
        setView({ x: 85, y: -129, zoom: 2 });
        await Promise.resolve();
        const before = view();
        // Wider by 40px, shorter by 9px (a reflowing header): the pane's area grew, so no refit.
        resize(340, 800);
        await Promise.resolve();
        expect(view()).toEqual(before);
        dispose();
    });

    it("leaves the person's pan and zoom while the tiles are still inside", async () => {
        const { view, resize, dispose } = mount({ w: 700, h: 900 });
        await Promise.resolve();
        const before = view();
        resize(690, 890);
        await Promise.resolve();
        expect(view()).toEqual(before);
        dispose();
    });

    it("holds the column count inside the hysteresis margin, then re-flows past it", async () => {
        const { requests, resize, dispose } = mount({ w: 520, h: 900 });
        await Promise.resolve();
        // 520px wraps to 2 columns. 3 columns plainly start at 552px, but the count holds
        // until the width is a margin (20px) past the threshold.
        expect(requests).toEqual([520]);
        resize(560);
        await Promise.resolve();
        expect(requests).toEqual([520]);
        resize(580);
        await Promise.resolve();
        expect(requests).toEqual([520, 580]);
        dispose();
    });

    it("asks for more columns in a short canvas, where one column would be cut at the minimum zoom", async () => {
        // 168x128 (the floor canvas a narrow pane's wrapped trigger strip leaves): the
        // 12-tile chain fits whole only at three columns, so the ask goes to that band's
        // low edge (552) instead of the pane width. In a tall canvas it stays one column.
        const short = mount({ w: 168, h: 128 });
        await Promise.resolve();
        expect(short.requests).toEqual([552]);
        short.dispose();
        const tall = mount({ w: 168, h: 900 });
        await Promise.resolve();
        expect(tall.requests).toEqual([168]);
        tall.dispose();
    });

    it("anchors the selected node at its screen position across a resize re-flow", async () => {
        const { view, resize, setDerived, setSelected, dispose } = mount({ w: 520, h: 900 });
        await Promise.resolve();
        const before = view();
        setSelected("n5");
        resize(580);
        await Promise.resolve();
        // The re-flowed layout moves n5 from (176, 204) to (168, 196): the viewport shifts
        // by that move, so n5 stays where it was on screen.
        setDerived({ ...POSITIONS, n5: { x: 168, y: 196 } });
        await Promise.resolve();
        expect(view()).toEqual({ x: before.x + 8 * before.zoom, y: before.y + 8 * before.zoom, zoom: before.zoom });
        dispose();
    });

    it("reframes when a glide settles with tiles past an edge (no node anchored)", async () => {
        const { view, resize, setDerived, setAnimated, dispose } = mount({ w: 520, h: 900 });
        await Promise.resolve();
        const before = view();
        resize(580);
        await Promise.resolve();
        // A re-flow lands lower than the view holds, and glides: while gliding the drawn tiles
        // are still the old layout (inside), so nothing reframes yet.
        const lowered = Object.fromEntries(Object.entries(POSITIONS).map(([id, p]) => [id, { x: p.x, y: p.y + 400 }]));
        setAnimated(POSITIONS);
        setDerived(lowered);
        await Promise.resolve();
        expect(view()).toEqual(before);
        // Settled: the derived layout is drawn and reaches past the bottom edge — frame it.
        setAnimated(null);
        await Promise.resolve();
        const box = { minX: 12, minY: 412, maxX: 320, maxY: 968 };
        expect(boxOutsideView(box, view(), { w: 580, h: 900 })).toBe(false);
        dispose();
    });

    it("keeps the anchor on its screen spot when the settle reframes (tiles past an edge)", async () => {
        const { view, resize, setDerived, setAnimated, setSelected, dispose } = mount({ w: 520, h: 900 });
        await Promise.resolve();
        const before = view();
        setSelected("n5");
        resize(580);
        await Promise.resolve();
        // The re-flow glides n5 from (176, 204) to (168, 196) and drops every other tile 400px:
        // at settle the layout is past the bottom edge, so it reframes — with a zoom change.
        const lowered = Object.fromEntries(
            Object.entries(POSITIONS).map(([id, p]) => [id, id === "n5" ? { x: 168, y: 196 } : { x: p.x, y: p.y + 400 }]),
        );
        setAnimated(POSITIONS);
        setDerived(lowered);
        await Promise.resolve();
        setAnimated({ ...POSITIONS, n5: { x: 172, y: 200 } });
        await Promise.resolve();
        setAnimated(null);
        await Promise.resolve();
        const after = view();
        // n5's screen spot is unchanged from before the re-flow, zoom change notwithstanding.
        expect(after.x + 168 * after.zoom).toBeCloseTo(before.x + 176 * before.zoom, 6);
        expect(after.y + 196 * after.zoom).toBeCloseTo(before.y + 204 * before.zoom, 6);
        dispose();
    });

    it("tracks the anchor node on screen frame by frame while the re-flow glides", async () => {
        const { view, resize, setDerived, setAnimated, setSelected, dispose } = mount({ w: 520, h: 900 });
        await Promise.resolve();
        const before = view();
        setSelected("n5");
        resize(580);
        await Promise.resolve();
        // The re-flow lands and glides: derived targets are the new layout, drawn positions
        // still the old. The viewport must not jump — the node has not moved on screen yet.
        setAnimated(POSITIONS);
        setDerived({ ...POSITIONS, n5: { x: 168, y: 196 } });
        await Promise.resolve();
        expect(view()).toEqual(before);
        // Mid-glide the node is drawn halfway (172, 200): the viewport follows by that much.
        setAnimated({ ...POSITIONS, n5: { x: 172, y: 200 } });
        await Promise.resolve();
        expect(view()).toEqual({ x: before.x + 4 * before.zoom, y: before.y + 4 * before.zoom, zoom: before.zoom });
        // Settled: the animated positions clear and the viewport lands on the full shift.
        setAnimated(null);
        await Promise.resolve();
        expect(view()).toEqual({ x: before.x + 8 * before.zoom, y: before.y + 8 * before.zoom, zoom: before.zoom });
        dispose();
    });

    it("does not jump when a second re-flow supersedes the anchored glide mid-flight", async () => {
        const { view, resize, setDerived, setAnimated, setSelected, dispose } = mount({ w: 520, h: 900 });
        await Promise.resolve();
        const before = view();
        setSelected("n5");
        resize(580);
        await Promise.resolve();
        // First re-flow glides n5 (176,204) -> (168,196); tracking follows it.
        setAnimated(POSITIONS);
        setDerived({ ...POSITIONS, n5: { x: 168, y: 196 } });
        await Promise.resolve();
        setAnimated({ ...POSITIONS, n5: { x: 170, y: 198 } });
        await Promise.resolve();
        expect(view()).toEqual({ x: before.x + 6 * before.zoom, y: before.y + 6 * before.zoom, zoom: before.zoom });
        // A wider resize asks again (anchor captured at (170,198)); the first glide meanwhile
        // finishes drawing at (168,196) and tracking shifts the viewport the rest of the way.
        resize(780);
        await Promise.resolve();
        setAnimated({ ...POSITIONS, n5: { x: 168, y: 196 } });
        await Promise.resolve();
        expect(view()).toEqual({ x: before.x + 8 * before.zoom, y: before.y + 8 * before.zoom, zoom: before.zoom });
        // The second layout lands and glides from where the node is drawn now (168,196): the
        // viewport must not jump — the ask-time position (170,198) would double-count by (2,2).
        setAnimated({ ...POSITIONS, n5: { x: 168, y: 196 } });
        setDerived({ ...POSITIONS, n5: { x: 160, y: 190 } });
        await Promise.resolve();
        expect(view()).toEqual({ x: before.x + 8 * before.zoom, y: before.y + 8 * before.zoom, zoom: before.zoom });
        // Mid-second-glide and settle: tracking lands on the final shift, anchor spot preserved.
        setAnimated({ ...POSITIONS, n5: { x: 164, y: 193 } });
        await Promise.resolve();
        setAnimated(null);
        await Promise.resolve();
        expect(view()).toEqual({ x: before.x + 16 * before.zoom, y: before.y + 14 * before.zoom, zoom: before.zoom });
        dispose();
    });

    it("stops anchor tracking when the person pans/zooms mid-glide, and keeps their view at settle", async () => {
        const { view, setView, bumpGesture, resize, setDerived, setAnimated, setSelected, dispose } = mount({ w: 520, h: 900 });
        await Promise.resolve();
        setSelected("n5");
        resize(580);
        await Promise.resolve();
        setAnimated(POSITIONS);
        setDerived({ ...POSITIONS, n5: { x: 168, y: 196 } });
        await Promise.resolve();
        // The person wheel-zooms mid-glide (the view's handler bumps the gesture counter,
        // then sets the viewport): tracking yields to their camera.
        bumpGesture();
        setView({ x: 40, y: 30, zoom: 2 });
        await Promise.resolve();
        setAnimated({ ...POSITIONS, n5: { x: 172, y: 200 } });
        await Promise.resolve();
        expect(view()).toEqual({ x: 40, y: 30, zoom: 2 });
        // Settle does not refit over the person's zoomed view either (tiles are past the edge at
        // zoom 2, so an unanchored settle would fit).
        setAnimated(null);
        await Promise.resolve();
        expect(view()).toEqual({ x: 40, y: 30, zoom: 2 });
        dispose();
    });

    it("keeps tracking when a programmatic refit moves the viewport mid-glide (a supersede timed with a refit)", async () => {
        const { view, setView, resize, setDerived, setAnimated, setSelected, dispose } = mount({ w: 520, h: 900 });
        await Promise.resolve();
        const before = view();
        setSelected("n5");
        resize(580);
        await Promise.resolve();
        // First re-flow glides and is tracked, as in the supersede test above.
        setAnimated(POSITIONS);
        setDerived({ ...POSITIONS, n5: { x: 168, y: 196 } });
        await Promise.resolve();
        setAnimated({ ...POSITIONS, n5: { x: 170, y: 198 } });
        await Promise.resolve();
        resize(780);
        await Promise.resolve();
        setAnimated({ ...POSITIONS, n5: { x: 168, y: 196 } });
        await Promise.resolve();
        // The second layout lands and rebases the tracking on the current draw and viewport.
        setAnimated({ ...POSITIONS, n5: { x: 168, y: 196 } });
        setDerived({ ...POSITIONS, n5: { x: 160, y: 190 } });
        await Promise.resolve();
        expect(view()).toEqual({ x: before.x + 8 * before.zoom, y: before.y + 8 * before.zoom, zoom: before.zoom });
        // A programmatic refit (the size/settle effects) moves the viewport between glide
        // frames, with no person gesture: tracking must not read that as an interruption —
        // doing so dropped the settle shift and left the tile off its anchored spot.
        setView({ x: -50, y: 20, zoom: 0.9 });
        await Promise.resolve();
        setAnimated({ ...POSITIONS, n5: { x: 164, y: 193 } });
        await Promise.resolve();
        expect(view().x).toBeCloseTo(before.x + 12 * before.zoom, 6);
        expect(view().y).toBeCloseTo(before.y + 11 * before.zoom, 6);
        expect(view().zoom).toBeCloseTo(before.zoom, 6);
        setAnimated(null);
        await Promise.resolve();
        expect(view().x).toBeCloseTo(before.x + 16 * before.zoom, 6);
        expect(view().y).toBeCloseTo(before.y + 14 * before.zoom, 6);
        expect(view().zoom).toBeCloseTo(before.zoom, 6);
        dispose();
    });

    it("drops the anchor when the selection changed since the layout was asked for", async () => {
        const { view, resize, setDerived, setAnimated, setSelected, dispose } = mount({ w: 520, h: 900 });
        await Promise.resolve();
        const before = view();
        setSelected("n5");
        resize(580);
        await Promise.resolve();
        setSelected("n3");
        setAnimated(POSITIONS);
        setDerived({ ...POSITIONS, n5: { x: 168, y: 196 } });
        await Promise.resolve();
        expect(view()).toEqual(before);
        setAnimated(null);
        await Promise.resolve();
        expect(view()).toEqual(before);
        dispose();
    });
});
