// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it, vi } from "vitest";
import { createSignal } from "solid-js";
import {
    collapsedExtentPx,
    minimizedCrossAxisPx,
    computeMainAxisAllocation,
    computeNodeRects,
    updateTree,
    isInResizeHandleZone,
    getBoundingRect,
    computeSpiralOrder,
    extendResizeHandlesThroughChips,
} from "./layoutGeometry";
import { HeaderHeightPx, MinimizedRowSlotWidthPx } from "./layoutMinimize";
import { LayoutModel } from "./layoutModel";
import {
    FlexDirection,
    LayoutNode,
    LayoutNodeAdditionalProps,
    LayoutTreeActionType,
    ResizeHandleProps,
} from "./types";
import type { SignalAtom } from "@/util/util";

const layoutSignals = new Map<string, SignalAtom<LayoutState>>();

vi.mock("@/app/store/rpc-util", () => ({
    TabRpcClient: { rpcCall: async () => ({ applied: true, version: Number.MAX_SAFE_INTEGER }) },
}));

vi.mock("@/app/store/global", () => ({
    MOS: {
        makeORef: (_otype: string, oid: string) => oid,
        getMuxObjectAtom: (oid: string) => {
            if (!layoutSignals.has(oid)) {
                const [get, set] = createSignal<LayoutState>({ otype: "layout", oid, version: 1, meta: {} } as LayoutState);
                const atom = () => get();
                (atom as any)._set = set;
                layoutSignals.set(oid, atom as unknown as SignalAtom<LayoutState>);
            }
            return layoutSignals.get(oid);
        },
        getObjectValue: () => undefined,
        setObjectValue: () => {},
    },
    getSettingsKeyAtom: () => createSignal(0.75)[0],
    globalStore: { get: () => undefined, set: () => {} },
}));

vi.mock("@/app/store/focusManager", () => ({
    focusManager: {
        requestNodeFocus: () => {},
        refocusNode: () => {},
        claimFocusOnMount: () => {},
        ensureSelectionFocused: () => {},
    },
}));

function makeLeaf(id: string, size = 10, minimized = false): LayoutNode {
    return {
        id,
        size,
        minimized,
        data: { blockId: id },
    } as LayoutNode;
}

function makeBranch(
    flexDirection: FlexDirection,
    id: string,
    size: number,
    children: LayoutNode[]
): LayoutNode {
    const across = flexDirection === FlexDirection.Row ? FlexDirection.Column : FlexDirection.Row;
    for (const c of children) {
        if (!c.children?.length && !c.flexDirection) {
            c.flexDirection = across;
        }
    }
    return { id, size, flexDirection, children } as LayoutNode;
}

const makeRow = (id: string, size: number, ...children: LayoutNode[]) =>
    makeBranch(FlexDirection.Row, id, size, children);

const makeCol = (id: string, size: number, ...children: LayoutNode[]) =>
    makeBranch(FlexDirection.Column, id, size, children);

function makeMockLayoutModel(rootNode: LayoutNode, width = 1000, height = 800) {
    const tabAtom = () => ({ id: "tab-1" }) as any;
    const model = new LayoutModel(tabAtom, (() => null) as any);
    model.displayContainerRef.current = {
        getBoundingClientRect: () => ({
            top: 0,
            left: 0,
            width,
            height,
            right: width,
            bottom: height,
            x: 0,
            y: 0,
            toJSON: () => {},
        }),
    } as any;
    model.treeState.rootNode = rootNode;
    return model;
}

describe("layoutGeometry", () => {
    describe("collapsedExtentPx", () => {
        it("calculates leaf extent along vertical and horizontal axes", () => {
            const leaf = makeLeaf("a");
            const gap = 4;

            // Vertical: HeaderHeightPx + gap
            expect(collapsedExtentPx(leaf, true, gap, 1)).toBe(HeaderHeightPx + gap);

            // Horizontal: MinimizedRowSlotWidthPx + gap
            expect(collapsedExtentPx(leaf, false, gap, 1)).toBe(MinimizedRowSlotWidthPx + gap);
        });

        it("scales chip size by chromeZoom without scaling the gap", () => {
            const leaf = makeLeaf("a");
            const gap = 6;
            const zoom = 1.5;

            // Vertical with zoom
            expect(collapsedExtentPx(leaf, true, gap, zoom)).toBe(HeaderHeightPx * zoom + gap);

            // Horizontal with zoom
            expect(collapsedExtentPx(leaf, false, gap, zoom)).toBe(MinimizedRowSlotWidthPx * zoom + gap);
        });

        it("sums children when branch direction aligns with measured axis", () => {
            const gap = 2;
            const colBranch = makeCol("col", 10, makeLeaf("a"), makeLeaf("b"), makeLeaf("c"));

            // Column laid out vertically: children stack -> sum of heights
            const expectedHeight = 3 * (HeaderHeightPx + gap);
            expect(collapsedExtentPx(colBranch, true, gap, 1)).toBe(expectedHeight);

            // Row laid out horizontally: children side-by-side -> sum of widths
            const rowBranch = makeRow("row", 10, makeLeaf("a"), makeLeaf("b"));
            const expectedWidth = 2 * (MinimizedRowSlotWidthPx + gap);
            expect(collapsedExtentPx(rowBranch, false, gap, 1)).toBe(expectedWidth);
        });

        it("takes max of children when branch direction is perpendicular to measured axis", () => {
            const gap = 2;
            const rowBranch = makeRow("row", 10, makeLeaf("a"), makeLeaf("b"), makeLeaf("c"));

            // Row measured along vertical axis: chips are side-by-side, occupying only 1 header height deep (max)
            expect(collapsedExtentPx(rowBranch, true, gap, 1)).toBe(HeaderHeightPx + gap);

            // Column measured along horizontal axis: chips are stacked, occupying only 1 chip width wide (max)
            const colBranch = makeCol("col", 10, makeLeaf("a"), makeLeaf("b"));
            expect(collapsedExtentPx(colBranch, false, gap, 1)).toBe(MinimizedRowSlotWidthPx + gap);
        });

        it("recurses accurately through nested cross-split branches", () => {
            const gap = 0;
            // A Column containing two Rows:
            // Row 1 has 3 leaves side-by-side (depth = 1 header height)
            // Row 2 has 2 leaves side-by-side (depth = 1 header height)
            // Column stacks them vertically -> total height = 2 header heights
            const tree = makeCol(
                "col",
                10,
                makeRow("r1", 10, makeLeaf("a"), makeLeaf("b"), makeLeaf("c")),
                makeRow("r2", 10, makeLeaf("d"), makeLeaf("e"))
            );

            expect(collapsedExtentPx(tree, true, gap, 1)).toBe(2 * HeaderHeightPx);
        });
    });

    describe("minimizedCrossAxisPx", () => {
        it("delegates to collapsedExtentPx with axisIsVertical = true", () => {
            const gap = 5;
            const rowBranch = makeRow("r", 10, makeLeaf("a"), makeLeaf("b"));
            expect(minimizedCrossAxisPx(rowBranch, gap, 1)).toBe(collapsedExtentPx(rowBranch, true, gap, 1));
        });
    });

    describe("computeMainAxisAllocation", () => {
        it("allocates flex pixels proportionally to expanded children when none are minimized", () => {
            const children = [makeLeaf("a", 10), makeLeaf("b", 20), makeLeaf("c", 10)];
            const alloc = computeMainAxisAllocation(children, true, 800, (n) => n.size, 0);

            // Total flex size = 40. Child a gets 10/40 * 800 = 200, b gets 400, c gets 200
            expect(alloc.px).toEqual([200, 400, 200]);
            expect(alloc.pixelToSizeRatio).toBeCloseTo(40 / 800);
        });

        it("reserves fixed pixels for minimized children and divides remaining space among flex children", () => {
            const gap = 0;
            const minChild = makeLeaf("a", 10, true);
            const flex1 = makeLeaf("b", 10, false);
            const flex2 = makeLeaf("c", 10, false);

            // Container width 1000px, row parent: minChild takes MinimizedRowSlotWidthPx
            const alloc = computeMainAxisAllocation([minChild, flex1, flex2], true, 1000, (n) => n.size, gap);

            const expectedFixed = MinimizedRowSlotWidthPx;
            const expectedFlex = (1000 - expectedFixed) / 2;

            expect(alloc.px[0]).toBe(expectedFixed);
            expect(alloc.px[1]).toBe(expectedFlex);
            expect(alloc.px[2]).toBe(expectedFlex);
            expect(alloc.px[0] + alloc.px[1] + alloc.px[2]).toBeCloseTo(1000);
        });

        it("scales down fixed allocations proportionally when container is smaller than total fixed chips", () => {
            const gap = 0;
            // 3 minimized chips in a Row require 3 * MinimizedRowSlotWidthPx (e.g. 3 * 33 = 99px)
            // If container width is only 60px, they must scale down to fit exactly 60px
            const children = [makeLeaf("a", 10, true), makeLeaf("b", 10, true), makeLeaf("c", 10, true)];
            const alloc = computeMainAxisAllocation(children, true, 60, (n) => n.size, gap);

            const total = alloc.px.reduce((sum, p) => sum + p, 0);
            expect(total).toBeCloseTo(60);
            expect(alloc.px[0]).toBeCloseTo(20);
            expect(alloc.px[1]).toBeCloseTo(20);
            expect(alloc.px[2]).toBeCloseTo(20);
        });

        it("stretches chips to own the full width when all children of a Row are minimized (chipsOwnTheRow)", () => {
            const gap = 0;
            const children = [makeLeaf("a", 10, true), makeLeaf("b", 10, true)];
            // In a 600px row with 0 flex children, the 2 chips share the entire 600px (300px each)
            const alloc = computeMainAxisAllocation(children, true, 600, (n) => n.size, gap);

            expect(alloc.px).toEqual([300, 300]);
            expect(alloc.px[0] + alloc.px[1]).toBe(600);
        });

        it("does NOT stretch chips when all children of a Column are minimized", () => {
            const gap = 0;
            const children = [makeLeaf("a", 10, true), makeLeaf("b", 10, true)];
            // In a 800px column, chips keep their fixed HeaderHeightPx instead of stretching
            const alloc = computeMainAxisAllocation(children, false, 800, (n) => n.size, gap);

            expect(alloc.px).toEqual([HeaderHeightPx, HeaderHeightPx]);
        });

        it("gives zero allocation to slip children so their width reclaims to flex siblings", () => {
            const slipChild = makeLeaf("slip", 10, true);
            const flexChild = makeLeaf("flex", 10, false);
            const slipSet = new Set(["slip"]);

            const alloc = computeMainAxisAllocation(
                [slipChild, flexChild],
                true,
                500,
                (n) => n.size,
                0,
                slipSet
            );

            expect(alloc.px[0]).toBe(0);
            expect(alloc.px[1]).toBe(500);
        });

        it("handles zero or tiny container safely without NaN", () => {
            const children = [makeLeaf("a", 10), makeLeaf("b", 20)];
            const alloc = computeMainAxisAllocation(children, true, 0, (n) => n.size, 0);

            // In 0px container, Math.max(nodePixels, 1) prevents division by zero
            expect(Number.isNaN(alloc.pixelToSizeRatio)).toBe(false);
            expect(alloc.pixelToSizeRatio).toBeGreaterThan(0);
            expect(alloc.px[0] + alloc.px[1]).toBe(0);
        });

        it("handles container exactly full with fixed allocations (fixedTotal === nodePixels)", () => {
            // 2 minimized chips of 33px in a 66px container: fixedTotal = 66, nodePixels = 66
            const chips = [makeLeaf("c1", 10, true), makeLeaf("c2", 10, true)];
            const alloc = computeMainAxisAllocation(chips, true, 66, (n) => n.size, 0);

            expect(alloc.px).toEqual([33, 33]);
            expect(alloc.pixelToSizeRatio).toBeCloseTo(20 / 66);
        });

        it("allocates 0px to flex children and prevents overflow when fixed allocations consume all pixels", () => {
            // 2 minimized chips (66px) and 1 flex child in 66px container.
            // fixedTotal = 66, nodePixels = 66 => scale = 1, remainingPx = 0.
            // When remainingPx === 0, flex children must get 0px so the sum does not exceed nodePixels (66px).
            const children = [makeLeaf("c1", 10, true), makeLeaf("c2", 10, true), makeLeaf("flex", 10, false)];
            const alloc = computeMainAxisAllocation(children, true, 66, (n) => n.size, 0);

            expect(alloc.px).toEqual([33, 33, 0]);
            expect(alloc.px.reduce((a, b) => a + b, 0)).toBe(66);
            expect(alloc.pixelToSizeRatio).toBeGreaterThan(0);
        });

        it("allocates correctly for a slip child placed beside minimized chips", () => {
            const slipChild = makeLeaf("slip", 10, true);
            const minChild = makeLeaf("min", 10, true);
            const flexChild = makeLeaf("flex", 10, false);
            const slipSet = new Set(["slip"]);

            const alloc = computeMainAxisAllocation(
                [slipChild, minChild, flexChild],
                true,
                200,
                (n) => n.size,
                0,
                slipSet
            );

            expect(alloc.px[0]).toBe(0); // slip gets 0
            expect(alloc.px[1]).toBe(MinimizedRowSlotWidthPx); // fixed chip
            expect(alloc.px[2]).toBe(200 - MinimizedRowSlotWidthPx); // flex child gets rest
        });

        it("falls back safely when slipChildIds is undefined", () => {
            const child = makeLeaf("c", 10, false);
            const alloc = computeMainAxisAllocation([child], true, 100, (n) => n.size, 0, undefined);
            expect(alloc.px[0]).toBe(100);
        });
    });

    describe("computeNodeRects & updateTree geometry", () => {
        it("single leaf as root node takes the entire container with no gaps", () => {
            const root = makeLeaf("solo", 10);
            const model = makeMockLayoutModel(root, 1200, 800);

            const rects = computeNodeRects(model, root);
            expect(rects["solo"]).toEqual({
                top: 0,
                left: 0,
                width: 1200,
                height: 800,
            });
        });

        it("two panes side by side add up to container width with no gaps or overlap", () => {
            const root = makeRow("r", 10, makeLeaf("a", 10), makeLeaf("b", 10));
            const model = makeMockLayoutModel(root, 1000, 600);

            const rects = computeNodeRects(model, root);

            expect(rects["a"]).toEqual({ top: 0, left: 0, width: 500, height: 600 });
            expect(rects["b"]).toEqual({ top: 0, left: 500, width: 500, height: 600 });

            // Abutment check
            expect(rects["a"].left + rects["a"].width).toBe(rects["b"].left);
            expect(rects["a"].width + rects["b"].width).toBe(1000);
        });

        it("two panes stacked add up to container height with no gaps or overlap", () => {
            const root = makeCol("c", 10, makeLeaf("a", 10), makeLeaf("b", 30));
            const model = makeMockLayoutModel(root, 800, 1000);

            const rects = computeNodeRects(model, root);

            // a gets 10/40 * 1000 = 250, b gets 30/40 * 1000 = 750
            expect(rects["a"]).toEqual({ top: 0, left: 0, width: 800, height: 250 });
            expect(rects["b"]).toEqual({ top: 250, left: 0, width: 800, height: 750 });

            expect(rects["a"].top + rects["a"].height).toBe(rects["b"].top);
            expect(rects["a"].height + rects["b"].height).toBe(1000);
        });

        it("nested rows and columns tile the full container seamlessly", () => {
            // Row of [left col (2 panes), right leaf]
            const root = makeRow(
                "rootRow",
                10,
                makeCol("leftCol", 10, makeLeaf("topLeft", 10), makeLeaf("bottomLeft", 10)),
                makeLeaf("rightPane", 10)
            );
            const model = makeMockLayoutModel(root, 1000, 800);

            const rects = computeNodeRects(model, root);

            // Left column takes 500w x 800h; split vertically into 2x 400h
            expect(rects["topLeft"]).toEqual({ top: 0, left: 0, width: 500, height: 400 });
            expect(rects["bottomLeft"]).toEqual({ top: 400, left: 0, width: 500, height: 400 });
            expect(rects["rightPane"]).toEqual({ top: 0, left: 500, width: 500, height: 800 });

            // Ensure full area coverage with no gaps
            const totalArea =
                rects["topLeft"].width * rects["topLeft"].height +
                rects["bottomLeft"].width * rects["bottomLeft"].height +
                rects["rightPane"].width * rects["rightPane"].height;
            expect(totalArea).toBe(1000 * 800);
        });

        it("complex multi-pane asymmetric layout tiles container with exact abutment and zero overlap", () => {
            // Row of 3 columns with flex weights 10, 25, 65 in a 1000x800 container
            const root = makeRow(
                "root",
                10,
                makeLeaf("col1", 10),
                makeLeaf("col2", 25),
                makeLeaf("col3", 65)
            );
            const model = makeMockLayoutModel(root, 1000, 800);

            const rects = computeNodeRects(model, root);

            // Weights: 10/100 -> 100px, 25/100 -> 250px, 65/100 -> 650px
            expect(rects["col1"].width).toBe(100);
            expect(rects["col2"].width).toBe(250);
            expect(rects["col3"].width).toBe(650);

            // Exact abutment: each column begins exactly where previous column ends
            expect(rects["col1"].left).toBe(0);
            expect(rects["col2"].left).toBe(rects["col1"].left + rects["col1"].width);
            expect(rects["col3"].left).toBe(rects["col2"].left + rects["col2"].width);
            expect(rects["col3"].left + rects["col3"].width).toBe(1000);
        });

        it("handles zero or tiny container dimensions gracefully without throwing", () => {
            const root = makeRow("r", 10, makeLeaf("a", 10), makeLeaf("b", 10));
            const zeroModel = makeMockLayoutModel(root, 0, 0);

            expect(() => computeNodeRects(zeroModel, root)).not.toThrow();
            const zeroRects = computeNodeRects(zeroModel, root);
            expect(zeroRects["a"]).toBeDefined();
            // With 0px fallback, width is distributed safely without NaN or infinite values
            expect(Number.isNaN(zeroRects["a"].width)).toBe(false);
            expect(Number.isFinite(zeroRects["a"].width)).toBe(true);

            const tinyModel = makeMockLayoutModel(root, 1, 1);
            const tinyRects = computeNodeRects(tinyModel, root);
            expect(tinyRects["a"].width + tinyRects["b"].width).toBeCloseTo(1);
        });

        it("updateTree applies z-index for magnified and ephemeral nodes", () => {
            const root = makeRow("r", 10, makeLeaf("a"), makeLeaf("b"));
            const model = makeMockLayoutModel(root, 1000, 600);

            model.lastMagnifiedNodeId = "a";
            updateTree(model, true);

            const props = model.additionalProps();
            expect(props["a"]?.transform?.zIndex).toBe("var(--z-layout-last-magnified)");

            model.lastMagnifiedNodeId = undefined;
            model.lastEphemeralNodeId = "b";
            updateTree(model, true);

            const props2 = model.additionalProps();
            expect(props2["b"]?.transform?.zIndex).toBe("var(--z-layout-last-ephemeral)");
        });
    });

    describe("isInResizeHandleZone", () => {
        const handleRow: ResizeHandleProps = {
            id: "handle-1",
            parentNodeId: "row-1",
            parentIndex: 0,
            afterIndex: 1,
            flexDirection: FlexDirection.Row,
            centerPx: 300,
            perpMinPx: 0,
            perpMaxPx: 500,
            transform: {},
        };

        const handleCol: ResizeHandleProps = {
            id: "handle-2",
            parentNodeId: "col-1",
            parentIndex: 0,
            afterIndex: 1,
            flexDirection: FlexDirection.Column,
            centerPx: 250,
            perpMinPx: 100,
            perpMaxPx: 400,
            transform: {},
        };

        it("returns true when point is within default half size of a vertical separator (Row layout)", () => {
            const defaultHalf = 4;
            // Center is at X=300, Y between 0 and 500
            expect(isInResizeHandleZone([handleRow], defaultHalf, 300, 250)).toBe(true);
            expect(isInResizeHandleZone([handleRow], defaultHalf, 304, 0)).toBe(true);
            expect(isInResizeHandleZone([handleRow], defaultHalf, 296, 500)).toBe(true);

            // Outside along X
            expect(isInResizeHandleZone([handleRow], defaultHalf, 305, 250)).toBe(false);
            expect(isInResizeHandleZone([handleRow], defaultHalf, 295, 250)).toBe(false);

            // Outside along perpendicular Y
            expect(isInResizeHandleZone([handleRow], defaultHalf, 300, -1)).toBe(false);
            expect(isInResizeHandleZone([handleRow], defaultHalf, 300, 501)).toBe(false);
        });

        it("returns true when point is within default half size of a horizontal separator (Column layout)", () => {
            const defaultHalf = 5;
            // Center is at Y=250, X between 100 and 400
            expect(isInResizeHandleZone([handleCol], defaultHalf, 200, 250)).toBe(true);
            expect(isInResizeHandleZone([handleCol], defaultHalf, 100, 255)).toBe(true);
            expect(isInResizeHandleZone([handleCol], defaultHalf, 400, 245)).toBe(true);

            // Outside along Y
            expect(isInResizeHandleZone([handleCol], defaultHalf, 200, 256)).toBe(false);
            // Outside along perpendicular X
            expect(isInResizeHandleZone([handleCol], defaultHalf, 99, 250)).toBe(false);
            expect(isInResizeHandleZone([handleCol], defaultHalf, 401, 250)).toBe(false);
        });

        it("honors handle's own halfSizePx when explicitly provided", () => {
            const handleWithCustomHalf: ResizeHandleProps = {
                ...handleRow,
                halfSizePx: 10,
            };
            // With halfSizePx = 10, X=309 should be inside even if defaultHalf is 4
            expect(isInResizeHandleZone([handleWithCustomHalf], 4, 309, 250)).toBe(true);
            expect(isInResizeHandleZone([handleWithCustomHalf], 4, 311, 250)).toBe(false);
        });
    });

    describe("getBoundingRect", () => {
        it("normalizes getBoundingClientRect from display container to top:0, left:0", () => {
            const tabAtom = () => ({ id: "tab-1" }) as any;
            const model = new LayoutModel(tabAtom, (() => null) as any);
            model.displayContainerRef.current = {
                getBoundingClientRect: () => ({
                    top: 150,
                    left: 200,
                    width: 1024,
                    height: 768,
                }),
            } as any;

            expect(getBoundingRect(model)).toEqual({
                top: 0,
                left: 0,
                width: 1024,
                height: 768,
            });
        });
    });

    describe("computeSpiralOrder", () => {
        it("returns unchanged array when leafOrder has 1 or fewer entries", () => {
            const single = [{ nodeid: "a", blockid: "a" }];
            expect(computeSpiralOrder(single, {})).toEqual(single);
            expect(computeSpiralOrder([], {})).toEqual([]);
        });

        it("computes clockwise spiral ordering for a 3x3 grid (outer ring then center)", () => {
            // 3x3 grid of panes:
            // [p1, p2, p3]
            // [p4, p5, p6]
            // [p7, p8, p9]
            const order: LeafOrderEntry[] = [
                { nodeid: "p1", blockid: "p1" },
                { nodeid: "p2", blockid: "p2" },
                { nodeid: "p3", blockid: "p3" },
                { nodeid: "p4", blockid: "p4" },
                { nodeid: "p5", blockid: "p5" },
                { nodeid: "p6", blockid: "p6" },
                { nodeid: "p7", blockid: "p7" },
                { nodeid: "p8", blockid: "p8" },
                { nodeid: "p9", blockid: "p9" },
            ];

            const additionalProps: Record<string, any> = {
                p1: { rect: { top: 0, left: 0, width: 100, height: 100 } },
                p2: { rect: { top: 0, left: 100, width: 100, height: 100 } },
                p3: { rect: { top: 0, left: 200, width: 100, height: 100 } },
                p4: { rect: { top: 100, left: 0, width: 100, height: 100 } },
                p5: { rect: { top: 100, left: 100, width: 100, height: 100 } },
                p6: { rect: { top: 100, left: 200, width: 100, height: 100 } },
                p7: { rect: { top: 200, left: 0, width: 100, height: 100 } },
                p8: { rect: { top: 200, left: 100, width: 100, height: 100 } },
                p9: { rect: { top: 200, left: 200, width: 100, height: 100 } },
            };

            const spiral = computeSpiralOrder(order, additionalProps);
            const ids = spiral.map((e) => e.nodeid);

            // Clockwise outer ring:
            // Top row L->R: p1, p2, p3
            // Right col T->B: p6, p9
            // Bottom row R->L: p8, p7
            // Left col B->T: p4
            // Inner: p5
            expect(ids).toEqual(["p1", "p2", "p3", "p6", "p9", "p8", "p7", "p4", "p5"]);
        });

        it("computes correct clockwise spiral order for uneven layout (1 tall on left, 3 stacked on right)", () => {
            const order: LeafOrderEntry[] = [
                { nodeid: "leftTall", blockid: "leftTall" },
                { nodeid: "r1", blockid: "r1" },
                { nodeid: "r2", blockid: "r2" },
                { nodeid: "r3", blockid: "r3" },
            ];

            const additionalProps: Record<string, any> = {
                leftTall: { rect: { top: 0, left: 0, width: 400, height: 600 } },
                r1: { rect: { top: 0, left: 400, width: 600, height: 200 } },
                r2: { rect: { top: 200, left: 400, width: 600, height: 200 } },
                r3: { rect: { top: 400, left: 400, width: 600, height: 200 } },
            };

            const spiral = computeSpiralOrder(order, additionalProps);
            expect(spiral.map((e) => e.nodeid)).toEqual(["leftTall", "r1", "r2", "r3"]);
        });

        it("detects edges within epsilon (2px) of bounding box boundaries", () => {
            // Test verifies <= minTop + epsilon vs < (and >= maxRight - epsilon vs >)
            // One pane at edge (0), second at exactly 2 on same side, third at 3 that does not count;
            // same for top, right, bottom, left.
            const order: LeafOrderEntry[] = [
                { nodeid: "t0", blockid: "t0" },
                { nodeid: "t2", blockid: "t2" },
                { nodeid: "t3", blockid: "t3" },
                { nodeid: "r0", blockid: "r0" },
                { nodeid: "r2", blockid: "r2" },
                { nodeid: "r3", blockid: "r3" },
                { nodeid: "b0", blockid: "b0" },
                { nodeid: "b2", blockid: "b2" },
                { nodeid: "b3", blockid: "b3" },
                { nodeid: "l0", blockid: "l0" },
                { nodeid: "l2", blockid: "l2" },
                { nodeid: "l3", blockid: "l3" },
                { nodeid: "center", blockid: "center" },
            ];

            const additionalProps: Record<string, any> = {
                // Top: minTop = 0. t0 at 0, t2 at 2 (0+2, included in outer ring), t3 at 3 (excluded from top ring)
                t0: { rect: { top: 0, left: 100, width: 200, height: 100 } },
                t2: { rect: { top: 2, left: 350, width: 200, height: 100 } },
                t3: { rect: { top: 3, left: 400, width: 100, height: 100 } },

                // Right: maxRight = 1000. r0 right = 1000, r2 right = 998 (1000-2, included), r3 right = 997 (excluded)
                r0: { rect: { top: 150, left: 800, width: 200, height: 100 } },
                r2: { rect: { top: 300, left: 798, width: 200, height: 100 } },
                r3: { rect: { top: 400, left: 797, width: 200, height: 100 } },

                // Bottom: maxBottom = 800. b0 bottom = 800, b2 bottom = 798 (800-2, included), b3 bottom = 797 (excluded)
                b0: { rect: { top: 700, left: 600, width: 200, height: 100 } },
                b2: { rect: { top: 698, left: 350, width: 200, height: 100 } },
                b3: { rect: { top: 697, left: 300, width: 200, height: 100 } },

                // Left: minLeft = 0. l0 at 0, l2 at 2 (0+2, included), l3 at 3 (excluded)
                l0: { rect: { top: 500, left: 0, width: 100, height: 100 } },
                l2: { rect: { top: 350, left: 2, width: 100, height: 100 } },
                l3: { rect: { top: 300, left: 3, width: 100, height: 100 } },

                // Center
                center: { rect: { top: 300, left: 300, width: 400, height: 200 } },
            };

            const spiral = computeSpiralOrder(order, additionalProps);
            // Outer ring in clockwise order:
            // Top (L->R): t0, t2
            // Right (T->B): r0, r2
            // Bottom (R->L): b0, b2
            // Left (B->T): l0, l2
            expect(spiral.slice(0, 8).map((e) => e.nodeid)).toEqual([
                "t0", "t2", "r0", "r2", "b0", "b2", "l0", "l2"
            ]);
            // Excluded panes (at 3px from edge) are not in the outer ring
            expect(spiral.slice(0, 8).map((e) => e.nodeid)).not.toContain("t3");
            expect(spiral.slice(0, 8).map((e) => e.nodeid)).not.toContain("r3");
            expect(spiral.slice(0, 8).map((e) => e.nodeid)).not.toContain("b3");
            expect(spiral.slice(0, 8).map((e) => e.nodeid)).not.toContain("l3");
        });

        it("sorts multiple panes along each edge in proper clockwise direction", () => {
            // 2 panes on top (L->R), 2 on right (T->B), 2 on bottom (R->L), 2 on left (B->T)
            const order: LeafOrderEntry[] = [
                { nodeid: "t2", blockid: "t2" },
                { nodeid: "t1", blockid: "t1" },
                { nodeid: "r2", blockid: "r2" },
                { nodeid: "r1", blockid: "r1" },
                { nodeid: "b2", blockid: "b2" },
                { nodeid: "b1", blockid: "b1" },
                { nodeid: "l2", blockid: "l2" },
                { nodeid: "l1", blockid: "l1" },
            ];

            const additionalProps: Record<string, any> = {
                t1: { rect: { top: 0, left: 100, width: 200, height: 100 } },
                t2: { rect: { top: 0, left: 400, width: 200, height: 100 } },
                r1: { rect: { top: 100, left: 800, width: 100, height: 200 } },
                r2: { rect: { top: 400, left: 800, width: 100, height: 200 } },
                b1: { rect: { top: 800, left: 400, width: 200, height: 100 } }, // rightmost bottom
                b2: { rect: { top: 800, left: 100, width: 200, height: 100 } }, // leftmost bottom
                l1: { rect: { top: 400, left: 0, width: 100, height: 200 } },   // lowermost left
                l2: { rect: { top: 100, left: 0, width: 100, height: 200 } },   // uppermost left
            };

            const spiral = computeSpiralOrder(order, additionalProps);
            expect(spiral.map((e) => e.nodeid)).toEqual(["t1", "t2", "r1", "r2", "b1", "b2", "l1", "l2"]);
        });
    });

    describe("resize handles between panes", () => {
        it("creates correct resize handle between two panes in a Row", () => {
            const root = makeRow("row", 10, makeLeaf("p1", 10), makeLeaf("p2", 10));
            const model = makeMockLayoutModel(root, 1000, 800);

            updateTree(model);

            const props = model.additionalProps();
            const handles = props["row"]?.resizeHandles;
            expect(handles?.length).toBe(1);

            const h = handles![0];
            expect(h.id).toBe("row-0");
            expect(h.parentNodeId).toBe("row");
            expect(h.parentIndex).toBe(0);
            expect(h.afterIndex).toBe(1);
            expect(h.flexDirection).toBe(FlexDirection.Row);
            // In 1000x800, p1 is 500w, p2 is 500w. Handle size is 6px (half 3px).
            // top = 0, left = 500 - 3 = 497, width = 6, height = 800
            expect(h.centerPx).toBe(500);
            expect(h.perpMinPx).toBe(0);
            expect(h.perpMaxPx).toBe(800);
            expect(h.transform.left).toBe(0);
            expect(h.transform.top).toBe(0);
            expect(h.transform.width).toBe("6px");
            expect(h.transform.height).toBe("800px");
            expect(h.transform.transform).toBe("translate3d(497px,0px, 0)");
        });

        it("creates correct resize handle between two panes in a Column", () => {
            const root = makeCol("col", 10, makeLeaf("p1", 10), makeLeaf("p2", 10));
            const model = makeMockLayoutModel(root, 1000, 800);

            updateTree(model);

            const props = model.additionalProps();
            const handles = props["col"]?.resizeHandles;
            expect(handles?.length).toBe(1);

            const h = handles![0];
            expect(h.id).toBe("col-0");
            expect(h.parentNodeId).toBe("col");
            expect(h.parentIndex).toBe(0);
            expect(h.afterIndex).toBe(1);
            expect(h.flexDirection).toBe(FlexDirection.Column);
            // In 1000x800, p1 is 400h, p2 is 400h. Handle size is 6px (half 3px).
            // top = 400 - 3 = 397, left = 0, width = 1000, height = 6
            expect(h.centerPx).toBe(400);
            expect(h.perpMinPx).toBe(0);
            expect(h.perpMaxPx).toBe(1000);
            expect(h.transform.top).toBe(0);
            expect(h.transform.left).toBe(0);
            expect(h.transform.width).toBe("1000px");
            expect(h.transform.height).toBe("6px");
            expect(h.transform.transform).toBe("translate3d(0px,397px, 0)");
        });

        it("spans only the intersecting perpendicular overlap for neighbours of different height", () => {
            // A | B(slip onto C) | C
            // Phase B pushes C down by HeaderHeightPx + gap = 33 + 3 = 36px (top 36, height 764).
            // A retains full height (top 0, height 800).
            // Handle between A and C must only span y = [36, 800] (perpStart = 36, perpEnd = 800).
            const root = makeRow("row", 10, makeLeaf("a", 10), makeLeaf("b", 10, true), makeLeaf("c", 10));
            const model = makeMockLayoutModel(root, 1000, 800);

            updateTree(model);

            const props = model.additionalProps();
            const handles = props["row"]?.resizeHandles;
            expect(handles?.length).toBe(1);

            const h = handles![0];
            expect(h.parentIndex).toBe(0); // A
            expect(h.afterIndex).toBe(2);  // C (skips B)
            expect(h.perpMinPx).toBe(36);
            expect(h.perpMaxPx).toBe(800);
            expect(h.transform.top).toBe(0);
            expect(h.transform.width).toBe("6px");
            expect(h.transform.height).toBe("764px");
            expect(h.transform.transform).toBe("translate3d(497px,36px, 0)");
            expect(h.centerPx).toBe(500);
        });

        it("creates no handle when perpendicular extent does not overlap (perpExtent <= 0)", () => {
            // Saturated slip consuming the whole height
            const root = makeRow("row", 10, makeLeaf("a", 10), makeLeaf("b", 10, true), makeLeaf("c", 10));
            const tinyModel = makeMockLayoutModel(root, 1000, 33); // container height is only 33px!

            updateTree(tinyModel);

            // C's height is reduced to 0 (top 33, height 0).
            // perpStart = max(0, 33) = 33, perpEnd = min(33, 33 + 0) = 33.
            // perpExtent = 33 - 33 = 0 <= 0 -> no handle
            const props = tinyModel.additionalProps();
            const handles = props["row"]?.resizeHandles;
            expect(handles?.length ?? 0).toBe(0);
        });

        it("creates no handle beside a minimized pane in a Row", () => {
            const root = makeRow("row", 10, makeLeaf("a", 10, true), makeLeaf("b", 10, true));
            const model = makeMockLayoutModel(root, 1000, 800);

            updateTree(model);

            const props = model.additionalProps();
            expect(props["row"]?.resizeHandles?.length ?? 0).toBe(0);
        });
    });

    describe("extendResizeHandlesThroughChips", () => {
        it("extends Column handle down through a minimized chip with exact half size", () => {
            // Column: topPane | chip | botPane
            const root = makeCol("col", 10, makeLeaf("topPane", 10), makeLeaf("chip", 10, true), makeLeaf("botPane", 10));
            const model = makeMockLayoutModel(root, 1000, 800);

            updateTree(model);

            const props = model.additionalProps();
            const handles = props["col"]?.resizeHandles;
            expect(handles?.length).toBe(2);

            // Handle 0: between topPane and chip
            // Chip height = 33 + 3 (gap) = 36px. topPane height = (800 - 36) / 2 = 382px.
            const h0 = handles![0];
            expect(h0.centerPx).toBe(382);
            expect(h0.id).toBe("col-0");

            // Handle 1 (extended through chip):
            // Edge at chip bottom: 382 + 36 = 418
            const h1 = handles![1];
            expect(h1.id).toBe("col-0-1");
            expect(h1.centerPx).toBe(418);
            expect(h1.perpMinPx).toBe(0);
            expect(h1.perpMaxPx).toBe(1000);
            expect(h1.parentIndex).toBe(0);
            expect(h1.afterIndex).toBe(2);
            expect(h1.halfSizePx).toBe(3); // min(6/2 = 3, 36/3 = 12) = 3
            expect(h1.transform.transform).toBe("translate3d(0px,415px, 0)");
            expect(h1.transform.height).toBe("6px");
        });

        it("extends handles through two stacked chips in a Column", () => {
            const root = makeCol(
                "col",
                10,
                makeLeaf("topPane", 10),
                makeLeaf("chip1", 10, true),
                makeLeaf("chip2", 10, true),
                makeLeaf("botPane", 10)
            );
            const model = makeMockLayoutModel(root, 1000, 800);

            updateTree(model);

            const props = model.additionalProps();
            const handles = props["col"]?.resizeHandles;
            expect(handles?.length).toBe(3);
            expect(handles![0].id).toBe("col-0");
            expect(handles![1].id).toBe("col-0-1");
            expect(handles![2].id).toBe("col-0-2");

            // topPane height = (800 - 2*36) / 2 = 364
            expect(handles![0].centerPx).toBe(364);
            expect(handles![1].centerPx).toBe(364 + 36);
            expect(handles![2].centerPx).toBe(364 + 72);
        });

        it("clamps handle extent when a chip is under 9px high (thinnest/3 < halfSizePx)", () => {
            // Container height 60px:
            // Column: topPane (15px) | row (30px) | botPane (15px)
            // In row: target pane + 5 slip children (raw height 5 * 33 = 165px)
            // Slips scaled to fit 30px: 33 * (30 / 165) = 6px each!
            const root = makeCol(
                "col",
                10,
                makeLeaf("topPane", 10),
                makeRow(
                    "row",
                    20,
                    makeLeaf("target", 10),
                    makeLeaf("s1", 10, true),
                    makeLeaf("s2", 10, true),
                    makeLeaf("s3", 10, true),
                    makeLeaf("s4", 10, true),
                    makeLeaf("s5", 10, true)
                ),
                makeLeaf("botPane", 10)
            );
            const model = makeMockLayoutModel(root, 1000, 60);

            updateTree(model);

            const props = model.additionalProps();
            expect(props["s1"]?.rect?.height).toBe(6);
            const handles = props["col"]?.resizeHandles;
            expect(handles?.length).toBe(7);

            // Handle col-0-1 through s1: thinnest = 6px, half = min(6/2=3, 6/3=2) = 2px, height = 4px
            const h = handles!.find((h) => h.id === "col-0-1")!;
            expect(h.halfSizePx).toBe(2);
            expect(h.centerPx).toBe(21); // 15 + 6
            expect(h.transform.height).toBe("4px");
            expect(h.transform.transform).toBe("translate3d(0px,19px, 0)"); // 21 - 2 = 19
        });

        it("creates two separate handles with exact spans for two chips on same edge with a gap between them", () => {
            // Column: topPane | row | botPane
            // In row: [s1, t1, gapPane, s2, t2] in 1000px container
            // s1 docks onto t1 at top of row; s2 docks onto t2 at top of row.
            // gapPane sits between t1 and t2 with no chips docked onto it.
            const root = makeCol(
                "col",
                10,
                makeLeaf("topPane", 10),
                makeRow(
                    "row",
                    10,
                    makeLeaf("s1", 10, true),
                    makeLeaf("t1", 10),
                    makeLeaf("gapPane", 10),
                    makeLeaf("s2", 10, true),
                    makeLeaf("t2", 10)
                ),
                makeLeaf("botPane", 10)
            );
            const model = makeMockLayoutModel(root, 1000, 800);

            updateTree(model);

            const props = model.additionalProps();
            const handles = props["col"]?.resizeHandles;
            // Extended handles at row top (through s1 and s2):
            const h1 = handles!.find((h) => h.id === "col-0-1")!;
            const h2 = handles!.find((h) => h.id === "col-0-2")!;
            expect(h1).toBeDefined();
            expect(h2).toBeDefined();
            expect(h1.perpMinPx).toBe(0);
            expect(h1.perpMaxPx).toBeCloseTo(333.33, 1);
            expect(h2.perpMinPx).toBeCloseTo(666.67, 1);
            expect(h2.perpMaxPx).toBe(1000);
        });

        it("clamps chip segments that start left of or end right of the pane above", () => {
            const chip = makeLeaf("chip", 10, true);
            const root = makeCol("col", 10, makeLeaf("topPane", 10), chip, makeLeaf("botPane", 10));

            // Pane above handle has span [200, 800] (seg.min = 200, seg.max = 800)
            // Chip starts left of the pane above at 100 (< 200) and ends right at 900 (> 800)
            const handle: ResizeHandleProps = {
                id: "col-0",
                parentNodeId: "col",
                parentIndex: 0,
                afterIndex: 2,
                transform: { transform: "translate3d(200px, 100px, 0)", width: "600px", height: "6px", left: 0, top: 0 },
                flexDirection: FlexDirection.Column,
                centerPx: 100,
                perpMinPx: 200,
                perpMaxPx: 800,
            };

            const additionalProps: Record<string, LayoutNodeAdditionalProps> = {
                col: { resizeHandles: [handle] } as any,
                chip: { rect: { top: 100, left: 100, width: 800, height: 36 } } as any,
            };

            extendResizeHandlesThroughChips(additionalProps, root, 6);

            const handles = additionalProps["col"]?.resizeHandles;
            expect(handles?.length).toBe(2);

            const extended = handles![1];
            // Segment start clamped to seg.min (200) rather than chip.left (100)
            expect(extended.perpMinPx).toBe(200);
            // Segment end clamped to seg.max (800) rather than chip.left + chip.width (900)
            expect(extended.perpMaxPx).toBe(800);
            expect(extended.transform.width).toBe("600px");
            expect(extended.transform.transform).toBe("translate3d(200px,133px, 0)");
        });

        it("merges touching and overlapping segments and preserves apart segments", () => {
            // Column with topPane, a Row of 2 chips side by side [0..500] and [500..1000], then botPane
            const root = makeCol(
                "col",
                10,
                makeLeaf("topPane", 10),
                makeRow("chips", 10, makeLeaf("c1", 10, true), makeLeaf("c2", 10, true)),
                makeLeaf("botPane", 10)
            );
            const model = makeMockLayoutModel(root, 1000, 800);

            updateTree(model);

            const props = model.additionalProps();
            const handles = props["col"]?.resizeHandles;
            expect(handles?.length).toBe(2);

            // The two touching chips [0, 500] and [500, 1000] merge into a single segment [0, 1000]
            const extended = handles![1];
            expect(extended.perpMinPx).toBe(0);
            expect(extended.perpMaxPx).toBe(1000);
            expect(extended.transform.width).toBe("1000px");
        });
    });

    describe("slip docking (Phase B dockSlipChildren)", () => {
        it("docks single slip child onto target pane, shifting target down and reducing its height", () => {
            const root = makeRow("row", 10, makeLeaf("target", 10), makeLeaf("slip", 10, true));
            const model = makeMockLayoutModel(root, 1000, 800);

            updateTree(model);

            const props = model.additionalProps();
            const targetRect = props["target"]?.rect;
            const slipRect = props["slip"]?.rect;

            // HeaderHeightPx + gap = 33 + 3 = 36
            expect(targetRect).toEqual({ top: 36, left: 0, width: 1000, height: 764 });
            expect(slipRect).toEqual({ top: 0, left: 0, width: 1000, height: 36 });
        });

        it("stacks multiple slip children on one target pane in row order", () => {
            const root = makeRow("row", 10, makeLeaf("target", 10), makeLeaf("s1", 10, true), makeLeaf("s2", 10, true));
            const model = makeMockLayoutModel(root, 1000, 800);

            updateTree(model);

            const props = model.additionalProps();
            const targetRect = props["target"]?.rect;
            const s1Rect = props["s1"]?.rect;
            const s2Rect = props["s2"]?.rect;

            // Two chips of 36px = 72px total
            expect(targetRect).toEqual({ top: 72, left: 0, width: 1000, height: 728 });
            expect(s1Rect).toEqual({ top: 0, left: 0, width: 1000, height: 36 });
            expect(s2Rect).toEqual({ top: 36, left: 0, width: 1000, height: 36 });
        });

        it("scales down slip chip heights proportionally when slips are taller than target pane", () => {
            const root = makeRow("row", 10, makeLeaf("target", 10), makeLeaf("s1", 10, true), makeLeaf("s2", 10, true));
            // Container height 50px: slips want 33 + 33 = 66px > 50px
            // clampedSlipHeight = 50px, scale = 50 / 66
            // each slip chip height = 33 * (50 / 66) = 25px
            const model = makeMockLayoutModel(root, 1000, 50);

            updateTree(model);

            const props = model.additionalProps();
            const targetRect = props["target"]?.rect;
            const s1Rect = props["s1"]?.rect;
            const s2Rect = props["s2"]?.rect;

            expect(targetRect?.top).toBe(50);
            expect(targetRect?.height).toBe(0);
            expect(s1Rect?.top).toBe(0);
            expect(s1Rect?.height).toBe(25);
            expect(s2Rect?.top).toBe(25);
            expect(s2Rect?.height).toBe(25);
        });

        it("does not slip dock when there is no target pane (all children minimized)", () => {
            const root = makeRow("row", 10, makeLeaf("s1", 10, true), makeLeaf("s2", 10, true));
            const model = makeMockLayoutModel(root, 1000, 800);

            updateTree(model);

            const props = model.additionalProps();
            // With no flex target, chips own the row: share 1000px horizontally (500px each)
            expect(props["s1"]?.rect?.left).toBe(0);
            expect(props["s1"]?.rect?.width).toBe(500);
            expect(props["s2"]?.rect?.left).toBe(500);
            expect(props["s2"]?.rect?.width).toBe(500);
        });
    });

    describe("updateTree and placeLeaf (resize action, magnified, floating, balanceTree)", () => {
        it("uses pending resize operation sizes during ResizeNode action", () => {
            const root = makeRow("r", 10, makeLeaf("a", 10), makeLeaf("b", 10));
            const model = makeMockLayoutModel(root, 1000, 800);

            // Set pending ResizeNode action via throttledValueAtom._set
            model.pendingTreeAction.throttledValueAtom._set({
                type: LayoutTreeActionType.ResizeNode,
                resizeOperations: [
                    { nodeId: "a", size: 30 },
                    { nodeId: "b", size: 10 },
                ],
            } as any);

            updateTree(model);

            const props = model.additionalProps();
            // Weights 30 vs 10 in 1000px container: a gets 750px, b gets 250px
            expect(props["a"]?.rect?.width).toBe(750);
            expect(props["b"]?.rect?.width).toBe(250);
        });

        it("calculates exact floating and magnified pane transform dimensions from magnifiedNodeSize", () => {
            const root = makeRow("r", 10, makeLeaf("a", 10), makeLeaf("b", 10));
            const model = makeMockLayoutModel(root, 1000, 800);

            // Ephemeral node with default magnified size 0.8:
            // width = 1000 * 0.8 = 800, height = 800 * 0.8 = 640
            // margin = (1 - 0.8) / 2 = 0.1 => left = 100, top = 80
            const ephem = makeLeaf("ephem", 10);
            model.ephemeralNode._set(ephem);

            updateTree(model);

            const props = model.additionalProps();
            expect(props["ephem"]?.transform?.width).toBe("800px");
            expect(props["ephem"]?.transform?.height).toBe("640px");
            expect(props["ephem"]?.transform?.transform).toBe("translate3d(99px,79px, 0)");
            expect(props["ephem"]?.transform?.zIndex).toBe("var(--z-layout-ephemeral)");

            // Custom magnified size 0.6:
            // width = 1000 * 0.6 = 600, height = 800 * 0.6 = 480
            // margin = (1 - 0.6) / 2 = 0.2 => left = 200, top = 160
            (model as any).magnifiedNodeSizeAtom = () => 0.6;
            updateTree(model);

            const props2 = model.additionalProps();
            expect(props2["ephem"]?.transform?.width).toBe("600px");
            expect(props2["ephem"]?.transform?.height).toBe("480px");
            expect(props2["ephem"]?.transform?.transform).toBe("translate3d(200px,160px, 0)");
        });

        it("preserves single-child branch when balanceTree is false, and normalizes it when balanceTree is true", () => {
            // A Row with a single child leaf
            const singleChildBranch = makeRow("redundantRow", 10, makeLeaf("loneLeaf", 10));
            const model = makeMockLayoutModel(singleChildBranch, 1000, 800);

            // balanceTree = false: rootNode remains redundantRow
            updateTree(model, false);
            expect(model.treeState.rootNode.id).toBe("redundantRow");

            // balanceTree = true (default): balanceNode normalizes single-child row to loneLeaf
            updateTree(model, true);
            expect(model.treeState.rootNode.id).toBe("loneLeaf");
        });
    });

    describe("getLeafOrder", () => {
        it("sorts leaves according to treeKey hierarchical numeric order", () => {
            const root = makeRow(
                "row",
                10,
                makeCol("c1", 10, makeLeaf("a", 10), makeLeaf("b", 10)),
                makeLeaf("c", 10)
            );
            const model = makeMockLayoutModel(root, 1000, 800);

            updateTree(model);

            const order = model.leafOrder();
            expect(order.map((e) => e.nodeid)).toEqual(["a", "b", "c"]);
        });

        it("sorts more than ten panes in a row in numeric order (p0..p11)", () => {
            const leaves = Array.from({ length: 12 }, (_, i) => makeLeaf(`p${i}`, 10));
            const root = makeRow("row", 10, ...leaves);
            const model = makeMockLayoutModel(root, 1200, 800);

            updateTree(model);

            const order = model.leafOrder();
            expect(order.map((e) => e.nodeid)).toEqual(
                Array.from({ length: 12 }, (_, i) => `p${i}`)
            );
        });

        it("sorts more than ten panes in a column in numeric order (c0..c11)", () => {
            const leaves = Array.from({ length: 12 }, (_, i) => makeLeaf(`c${i}`, 10));
            const root = makeCol("col", 10, ...leaves);
            const model = makeMockLayoutModel(root, 800, 1200);

            updateTree(model);

            const order = model.leafOrder();
            expect(order.map((e) => e.nodeid)).toEqual(
                Array.from({ length: 12 }, (_, i) => `c${i}`)
            );
        });

        it("preserves numeric order for nested panes so leaf at 2, 10, 1 comes after one at 2, 9, 3", () => {
            const branch2_9 = makeRow(
                "branch_2_9",
                10,
                makeLeaf("dummy_2_9_0", 10),
                makeLeaf("dummy_2_9_1", 10),
                makeLeaf("dummy_2_9_2", 10),
                makeLeaf("leaf_2_9_3", 10)
            );
            const branch2_10 = makeRow(
                "branch_2_10",
                10,
                makeLeaf("dummy_2_10_0", 10),
                makeLeaf("leaf_2_10_1", 10)
            );
            const col2Children: LayoutNode[] = [];
            for (let i = 0; i < 9; i++) {
                col2Children.push(makeLeaf(`dummy_2_${i}`, 10));
            }
            col2Children.push(branch2_9);
            col2Children.push(branch2_10);

            const child2 = makeCol("branch_2", 10, ...col2Children);
            const root = makeRow("root", 10, makeLeaf("leaf_0", 10), makeLeaf("leaf_1", 10), child2);
            const model = makeMockLayoutModel(root, 1000, 1000);

            updateTree(model);

            const order = model.leafOrder().map((e) => e.nodeid);
            const idx2_9_3 = order.indexOf("leaf_2_9_3");
            const idx2_10_1 = order.indexOf("leaf_2_10_1");

            expect(idx2_9_3).toBeGreaterThanOrEqual(0);
            expect(idx2_10_1).toBeGreaterThanOrEqual(0);
            expect(idx2_10_1).toBeGreaterThan(idx2_9_3);
        });

        it("handles leaf with missing or undefined treeKey without throwing", () => {
            const root = makeRow("row", 10, makeLeaf("a", 10), makeLeaf("b", 10));
            const model = makeMockLayoutModel(root, 1000, 800);

            // Add an ephemeral leaf that has NO treeKey in additionalProps
            (model as any).ephemeralNode = () => makeLeaf("ephemeral", 10);
            (model as any).updateEphemeralNodeProps = (node: LayoutNode, propsMap: any, leafs: LayoutNode[]) => {
                leafs.push(node);
                // Intentionally do NOT set propsMap[node.id].treeKey
                propsMap[node.id] = { rect: { top: 0, left: 0, width: 100, height: 100 } };
            };

            expect(() => updateTree(model)).not.toThrow();
            const order = model.leafOrder();
            expect(order.map((e) => e.nodeid)).toContain("ephemeral");
        });
    });
});
