// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { createRoot, createSignal } from "solid-js";
import { describe, expect, it } from "vitest";

import { setupAutoLayoutEffects } from "./drone-auto-layout-effects";
import { boxOutsideView } from "./drone-fit";

// Twelve tiles in two columns (the column count a 380 px pane keeps), laid out as the engine would at 520 px.
const POSITIONS: Record<string, { x: number; y: number }> = {};
const NODES = Array.from({ length: 12 }, (_, i) => {
    const id = `n${i}`;
    POSITIONS[id] = { x: 12 + (i % 2) * 164, y: 12 + Math.floor(i / 2) * 96 };
    return { id, position: { x: 0, y: 0 } };
});
const BOX = { minX: 12, minY: 12, maxX: 12 + 164 + 144, maxY: 12 + 5 * 96 + 76 };

function mount(size0: { w: number; h: number }) {
    const [size, setSize] = createSignal(size0);
    const [view, setView] = createSignal({ x: 0, y: 0, zoom: 1 });
    let rect = { width: size0.w, height: size0.h };
    const m = {
        canvasSizeAtom: size,
        viewportAtom: view,
        setViewport: setView,
        layoutModeAtom: () => "auto" as const,
        layoutOpeningAtom: () => 1,
        derivedPositionsAtom: () => POSITIONS,
        draftAtom: () => ({ graph: { nodes: NODES, edges: [] } }),
        requestAutoLayout: () => {},
    };
    const s = { m, el: { getBoundingClientRect: () => rect } } as never;
    const dispose = createRoot((d) => {
        setupAutoLayoutEffects(s);
        return d;
    });
    const resize = (w: number, h: number) => {
        rect = { width: w, height: h };
        setSize({ w, h });
    };
    return { view, resize, dispose };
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

    it("leaves the person's pan and zoom while the tiles are still inside", async () => {
        const { view, resize, dispose } = mount({ w: 700, h: 900 });
        await Promise.resolve();
        const before = view();
        resize(690, 890);
        await Promise.resolve();
        expect(view()).toEqual(before);
        dispose();
    });
});
