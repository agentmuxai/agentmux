// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The one place a pointer becomes a drop direction and a shown drop: the tile overlay and a tab pill over a
 * pane's body both call it, so for the same point they get the same direction. A drop is under the pointer
 * only on its spot of the hovered pane's guide (dropGuides.ts).
 */

import { describe, expect, it, vi } from "vitest";
import { createSignal } from "solid-js";
import { guideIn } from "@/layout/lib/dropGuides";
import { resetDropOptions } from "@/layout/lib/dropOptions";
import { LayoutModel } from "@/layout/lib/layoutModel";
import { pillStandIn } from "@/layout/lib/paneBodyDrop";
import { placementDirection, previewPlacement, resetDropIntent, sideOfDirection, wideDropOverOwnPane, type PlacementInput } from "@/layout/lib/placementPreview";
import { DropDirection, FlexDirection, LayoutTreeActionType, type LayoutNode } from "@/layout/lib/types";
import type { SignalAtom } from "@/util/util";

const rows = new Map<string, SignalAtom<LayoutState>>();
vi.mock("@/app/store/rpc-util", () => ({
    TabRpcClient: { rpcCall: async () => ({ applied: true, version: Number.MAX_SAFE_INTEGER }) },
}));
vi.mock("@/app/store/global", () => ({
    MOS: {
        makeORef: (_otype: string, oid: string) => oid,
        getMuxObjectAtom: (oid: string) => {
            if (!rows.has(oid)) {
                const [get, set] = createSignal<LayoutState>({ otype: "layout", oid, version: 1, meta: {} } as LayoutState);
                const atom = () => get();
                (atom as any)._set = set;
                rows.set(oid, atom as unknown as SignalAtom<LayoutState>);
            }
            return rows.get(oid);
        },
        getObjectValue: () => undefined,
        setObjectValue: () => {},
    },
    getSettingsKeyAtom: () => createSignal(0.75)[0],
    globalStore: { get: () => undefined, set: () => {} },
}));
vi.mock("@/app/store/focusManager", () => ({
    focusManager: { requestNodeFocus: () => {}, refocusNode: () => {}, claimFocusOnMount: () => {}, ensureSelectionFocused: () => {} },
}));

// A pane carries the axis it would split along, the other one than its row's (`addChildAt`, layoutNode.ts).
const leaf = (id: string): LayoutNode => ({ id, size: 10, flexDirection: FlexDirection.Column, data: { blockId: id } }) as LayoutNode;

/** Three panes in a row, in a 1200 by 800 layout. */
function threeInARow() {
    resetDropOptions();
    const [tab] = createSignal<Tab>({ otype: "tab", oid: "tab-1", version: 1, meta: {}, name: "t", layoutstate: "layout-1", blockids: [] });
    const m = new LayoutModel(tab);
    const box = { top: 0, left: 0, x: 0, y: 0, width: 1200, height: 800 };
    m.getBoundingRect = () => box;
    m.displayContainerRef.current = { getBoundingClientRect: () => box } as any;
    m.treeState.rootNode = { id: "r", size: 10, flexDirection: FlexDirection.Row, children: [leaf("a"), leaf("b"), leaf("c")] } as LayoutNode;
    m.updateTree();
    resetDropIntent(m);
    return m;
}

/** A drag of `subject` over the pane `targetId`, with the pointer at `offset`. */
const over = (m: LayoutModel, targetId: string, offset: { x: number; y: number }, subject: Partial<PlacementInput>): PlacementInput =>
    ({ targetId, rect: m.getNodeRectById(targetId), offset, draggedId: "a", ...subject }) as PlacementInput;

/** The middle of the spot for `direction` in the guide that is shown. */
function spot(m: LayoutModel, direction: DropDirection): { x: number; y: number } {
    const found = guideIn(m)?.spots.find((s) => s.direction === direction);
    if (!found) throw new Error(`no spot for ${DropDirection[direction]}`);
    return { x: found.x, y: found.y };
}

// A point of the pane off every spot of its guide, and off the wide guides at the layout's top and bottom centre.
const corner = (m: LayoutModel, id: string) => {
    const r = m.getNodeRectById(id);
    return { x: r.left + 6, y: r.top + 0.4 * r.height };
};

describe("placementDirection", () => {
    it("is the direction of the spot under the pointer, and none anywhere else in the pane", () => {
        const m = threeInARow();
        // A pane of the tree over the far pane of its row: every side, the swap, and nothing else.
        expect(placementDirection(m, over(m, "c", corner(m, "c"), {}))).toBeUndefined();
        const directions = guideIn(m)!.spots.map((s) => s.direction);
        expect(directions).toEqual([DropDirection.Top, DropDirection.Right, DropDirection.Bottom, DropDirection.Left, DropDirection.Center]);
        for (const direction of directions) {
            expect(placementDirection(m, over(m, "c", spot(m, direction), {}))).toBe(direction);
            expect(guideIn(m)!.active).toBe(direction);
        }
        expect(placementDirection(m, over(m, "c", corner(m, "c"), {}))).toBeUndefined();
        expect(guideIn(m)!.active).toBeUndefined();
    });

    it("offers no spot for a drop that leaves the layout as it is", () => {
        const m = threeInARow();
        // `a` already stands to the left of `b`.
        placementDirection(m, over(m, "b", corner(m, "b"), {}));
        expect(guideIn(m)!.spots.map((s) => s.direction)).toEqual([DropDirection.Top, DropDirection.Right, DropDirection.Bottom]);
    });

    it("gives a tab pill the four sides and the join, which a release off the spots makes too", () => {
        const m = threeInARow();
        const stand = pillStandIn("x");
        const pill = { draggedId: stand.id, foreignNode: stand, pill: true };
        expect(placementDirection(m, over(m, "b", corner(m, "b"), pill))).toBeUndefined();
        const guide = guideIn(m)!;
        expect(guide.spots.map((s) => s.direction)).toEqual([
            DropDirection.Top,
            DropDirection.Right,
            DropDirection.Bottom,
            DropDirection.Left,
            DropDirection.Center,
        ]);
        // Off the spots the tab joins the pane's tabs: the join's spot is the lit one.
        expect(guide.active).toBe(DropDirection.Center);
        expect(placementDirection(m, over(m, "b", spot(m, DropDirection.Left), pill))).toBe(DropDirection.Left);
        expect(guideIn(m)!.active).toBe(DropDirection.Left);
    });

    it("keeps the same spots for as long as the pointer stays over one pane", () => {
        const m = threeInARow();
        placementDirection(m, over(m, "c", corner(m, "c"), {}));
        const spots = guideIn(m)!.spots;
        placementDirection(m, over(m, "c", spot(m, DropDirection.Top), {}));
        expect(guideIn(m)!.spots).toBe(spots);
        placementDirection(m, over(m, "b", corner(m, "b"), {}));
        expect(guideIn(m)!.spots).not.toBe(spots);
        expect(guideIn(m)!.targetId).toBe("b");
    });
});

describe("placementDirection at the top and the bottom centre of the layout", () => {
    const WIDE = [DropDirection.WideTop, DropDirection.WideCenter, DropDirection.WideBottom];

    it("shows the wide guides there beside the hovered pane's own, for a pane of the tree, and none for a tab pill", () => {
        const m = threeInARow();
        // `a` over `b`, at the top centre: a band across the top, the middle or the bottom, and the pane's own guide with it.
        expect(placementDirection(m, over(m, "b", { x: 600, y: 12 }, {}))).toBeUndefined();
        const directions = guideIn(m)!.spots.map((s) => s.direction);
        expect(directions.slice(0, 3)).toEqual(WIDE);
        expect(directions.slice(3)).toEqual(expect.arrayContaining([DropDirection.Top, DropDirection.Right, DropDirection.Bottom]));
        for (const direction of [...WIDE, DropDirection.Top, DropDirection.Right, DropDirection.Bottom]) {
            expect(placementDirection(m, over(m, "b", spot(m, direction), {}))).toBe(direction);
            expect(guideIn(m)!.active).toBe(direction);
        }
        // Down at the bottom centre the same set stands there.
        placementDirection(m, over(m, "b", { x: 600, y: 790 }, {}));
        expect(guideIn(m)!.spots[0].y).toBeGreaterThan(700);
        // Out of the zone, the hovered pane's own guide is all there is.
        placementDirection(m, over(m, "c", { x: 1000, y: 400 }, {}));
        expect(guideIn(m)!.spots.map((s) => s.direction)).not.toContain(DropDirection.WideTop);
        // A tab pill lands beside a pane: its guide is the pane's, at the top centre too.
        const stand = pillStandIn("x");
        placementDirection(m, over(m, "b", { x: 600, y: 12 }, { draggedId: stand.id, foreignNode: stand, pill: true }));
        expect(guideIn(m)!.spots.map((s) => s.direction)).not.toContain(DropDirection.WideTop);
    });

    it("keeps the same spots while the pointer moves inside the zone", () => {
        const m = threeInARow();
        placementDirection(m, over(m, "b", { x: 600, y: 12 }, {}));
        const spots = guideIn(m)!.spots;
        placementDirection(m, over(m, "b", { x: 620, y: 30 }, {}));
        expect(guideIn(m)!.spots).toBe(spots);
    });

    it("shows the band the pointer is on, as the move that makes it", () => {
        const m = threeInARow();
        placementDirection(m, over(m, "b", { x: 600, y: 12 }, {}));
        const treeReducer = vi.spyOn(m, "treeReducer");
        const { direction, compute } = previewPlacement(m, over(m, "b", spot(m, DropDirection.WideTop), {}));
        expect(direction).toBe(DropDirection.WideTop);
        expect(compute.direction).toBe(DropDirection.WideTop);
        expect(treeReducer).toHaveBeenCalledWith(expect.objectContaining({ type: LayoutTreeActionType.ComputeMove, direction: DropDirection.WideTop }));
    });
});

describe("placementDirection at the left and the right middle of the layout", () => {
    const TALL = [DropDirection.WideLeft, DropDirection.WideRight];

    it("shows the tall guides there beside the hovered pane's own, and none for a tab pill", () => {
        const m = threeInARow();
        // `b` over `a`'s left middle: a column down the left or down the right, and the pane's own guide with it.
        expect(placementDirection(m, over(m, "a", { x: 12, y: 400 }, { draggedId: "b" }))).toBeUndefined();
        const directions = guideIn(m)!.spots.map((s) => s.direction);
        expect(directions.slice(0, 2)).toEqual(TALL);
        for (const direction of TALL) {
            expect(placementDirection(m, over(m, "a", spot(m, direction), { draggedId: "b" }))).toBe(direction);
            expect(guideIn(m)!.active).toBe(direction);
        }
        // Over the right middle the same set stands there.
        placementDirection(m, over(m, "c", { x: 1188, y: 400 }, { draggedId: "b" }));
        expect(guideIn(m)!.spots[0].x).toBeGreaterThan(1000);
        // Out of the zone, the hovered pane's own guide is all there is.
        placementDirection(m, over(m, "b", { x: 600, y: 400 }, { draggedId: "c" }));
        expect(guideIn(m)!.spots.map((s) => s.direction)).not.toContain(DropDirection.WideLeft);
        // A tab pill lands beside a pane: its guide is the pane's, at the left middle too.
        const stand = pillStandIn("x");
        placementDirection(m, over(m, "a", { x: 12, y: 400 }, { draggedId: stand.id, foreignNode: stand, pill: true }));
        expect(guideIn(m)!.spots.map((s) => s.direction)).not.toContain(DropDirection.WideLeft);
    });

    it("shows the column the pointer is on, as the move that makes it", () => {
        const m = threeInARow();
        placementDirection(m, over(m, "a", { x: 12, y: 400 }, { draggedId: "b" }));
        const treeReducer = vi.spyOn(m, "treeReducer");
        const { direction, compute } = previewPlacement(m, over(m, "a", spot(m, DropDirection.WideRight), { draggedId: "b" }));
        expect(direction).toBe(DropDirection.WideRight);
        expect(compute.direction).toBe(DropDirection.WideRight);
        expect(treeReducer).toHaveBeenCalledWith(expect.objectContaining({ type: LayoutTreeActionType.ComputeMove, direction: DropDirection.WideRight }));
    });
});

describe("wideDropOverOwnPane: a layout-wide spot inside the dragged pane", () => {
    /** Two panes stacked in a 1200 by 800 layout: `a` over `b`. */
    function stackedPair() {
        const m = threeInARow();
        m.treeState.rootNode = { id: "r", size: 10, flexDirection: FlexDirection.Column, children: [leaf("a"), leaf("b")] } as LayoutNode;
        m.updateTree();
        resetDropIntent(m);
        return m;
    }

    /** Where the tall set's spot for `direction` stands, read from the guide `dragged` shows over the other pane at the layout's edge. */
    function tallSpot(m: LayoutModel, over_: string, dragged: string, edgeX: number, direction: DropDirection) {
        placementDirection(m, over(m, over_, { x: edgeX, y: 400 }, { draggedId: dragged }));
        return spot(m, direction);
    }

    it("finds the second tile of the stack, which lies inside the pane dragged from the bottom", () => {
        const m = stackedPair();
        const at = tallSpot(m, "a", "b", 1188, DropDirection.WideRight);
        // The second of the stack is below the layout's middle: inside `b`, the pane being dragged.
        const own = m.getNodeRectById("b");
        expect(at.y).toBeGreaterThan(own.top);
        expect(wideDropOverOwnPane(m, "b", at)).toMatchObject({ targetId: "a", direction: DropDirection.WideRight });
    });

    it("finds the first tile of the stack, which lies inside the pane dragged from the top", () => {
        const m = stackedPair();
        const at = tallSpot(m, "b", "a", 12, DropDirection.WideLeft);
        const own = m.getNodeRectById("a");
        expect(at.y).toBeLessThan(own.top + own.height);
        expect(wideDropOverOwnPane(m, "a", at)).toMatchObject({ targetId: "b", direction: DropDirection.WideLeft });
    });

    it("finds nothing off every tile of the layout-wide sets, nor in a layout with no other pane", () => {
        const m = stackedPair();
        expect(wideDropOverOwnPane(m, "b", { x: 600, y: 600 })).toBeUndefined();
        expect(wideDropOverOwnPane(m, "b", { x: 1188, y: 790 })).toBeUndefined();
        m.treeState.rootNode = leaf("only");
        m.updateTree();
        expect(wideDropOverOwnPane(m, "only", { x: 1188, y: 400 })).toBeUndefined();
    });
});

describe("previewPlacement", () => {
    it("shows a node that is not in the tree as the split of the hovered pane, and says the move it stands for", () => {
        const m = threeInARow();
        const foreign = { ...leaf("other-tab-pane") };
        const subject = { draggedId: foreign.id, foreignNode: foreign };
        placementDirection(m, over(m, "b", corner(m, "b"), subject));
        const treeReducer = vi.spyOn(m, "treeReducer");
        const { direction, compute, targetId } = previewPlacement(m, over(m, "b", spot(m, DropDirection.Bottom), subject));
        expect(direction).toBe(DropDirection.Bottom);
        expect(targetId).toBe("b");
        // A pane from another window tab lands by srv's split of the hovered pane: that is what is shown.
        expect(treeReducer).toHaveBeenCalledWith({
            type: LayoutTreeActionType.SetPendingAction,
            action: expect.objectContaining({
                type: LayoutTreeActionType.SplitVertical,
                targetNodeId: "b",
                newNode: foreign,
                position: "after",
                sizeFraction: 0.5,
            }),
        });
        expect(compute).toMatchObject({
            type: LayoutTreeActionType.ComputeMove,
            nodeId: "b",
            nodeToMoveId: foreign.id,
            direction: DropDirection.Bottom,
            nodeToMove: foreign,
        });
    });

    it("carries no node for one that is in the tree", () => {
        const m = threeInARow();
        placementDirection(m, over(m, "c", corner(m, "c"), {}));
        const { compute, direction } = previewPlacement(m, over(m, "c", spot(m, DropDirection.Center), {}));
        expect(direction).toBe(DropDirection.Center);
        expect((compute as { nodeToMove?: unknown }).nodeToMove).toBeUndefined();
    });

    it("shows a tab that leaves others behind as the split of the hovered pane", () => {
        const m = threeInARow();
        const stand = pillStandIn("x");
        const pill = { draggedId: stand.id, foreignNode: stand, pill: true };
        placementDirection(m, over(m, "b", corner(m, "b"), pill));
        const treeReducer = vi.spyOn(m, "treeReducer");
        previewPlacement(m, over(m, "b", spot(m, DropDirection.Right), pill));
        expect(treeReducer).toHaveBeenCalledWith({
            type: LayoutTreeActionType.SetPendingAction,
            action: expect.objectContaining({
                type: LayoutTreeActionType.SplitHorizontal,
                targetNodeId: "b",
                newNode: stand,
                position: "after",
                sizeFraction: 0.5,
            }),
        });
    });

    it("lights the spot of the drop that is shown", () => {
        const m = threeInARow();
        placementDirection(m, over(m, "c", corner(m, "c"), {}));
        previewPlacement(m, over(m, "c", spot(m, DropDirection.Top), {}));
        expect(guideIn(m)!.active).toBe(DropDirection.Top);
    });
});

describe("sideOfDirection", () => {
    it("maps every inner and outer direction to a side, and the centre to none", () => {
        expect(sideOfDirection(DropDirection.Left)).toBe("left");
        expect(sideOfDirection(DropDirection.OuterLeft)).toBe("left");
        expect(sideOfDirection(DropDirection.Right)).toBe("right");
        expect(sideOfDirection(DropDirection.OuterRight)).toBe("right");
        expect(sideOfDirection(DropDirection.Top)).toBe("up");
        expect(sideOfDirection(DropDirection.OuterTop)).toBe("up");
        expect(sideOfDirection(DropDirection.Bottom)).toBe("down");
        expect(sideOfDirection(DropDirection.OuterBottom)).toBe("down");
        expect(sideOfDirection(DropDirection.Center)).toBeUndefined();
        expect(sideOfDirection(undefined)).toBeUndefined();
    });
});
