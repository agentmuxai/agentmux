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
} from "./layoutGeometry";
import { HeaderHeightPx, MinimizedRowSlotWidthPx } from "./layoutMinimize";
import { LayoutModel } from "./layoutModel";
import {
    FlexDirection,
    LayoutNode,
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
            expect(alloc.px[0] + alloc.px[1]).toBeCloseTo(1);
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
    });
});
