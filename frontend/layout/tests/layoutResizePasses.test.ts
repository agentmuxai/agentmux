// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// One layout pass per pointer move of a pane border, and per tick of a Shift window-edge resize.
//
// A move stages a pending resize and lays the tree out for it. It used to lay it out twice: the reducer's own
// pass, then a second one that read the same tree, the same pending action and the same container, and so
// published the same rects again. These tests count the passes per move, and pin what a drag shows: the rects
// after a move are the ones a further pass would publish, and the release keeps them.

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { createSignal } from "solid-js";
import { LayoutModel } from "@/layout/lib/layoutModel";
import { newLayoutNode } from "@/layout/lib/layoutNode";
import { FlexDirection, type LayoutNode } from "@/layout/lib/types";
import { installWindowEdgeResizeListener } from "@/layout/lib/windowEdgeResize";
import type { SignalAtom } from "@/util/util";

const layoutStateSignals = new Map<string, SignalAtom<LayoutState>>();

// Layout intents are answered with a version no row reaches, so the model keeps its own tree.
vi.mock("@/app/store/rpc-util", () => ({
    TabRpcClient: { rpcCall: async () => ({ applied: true, version: Number.MAX_SAFE_INTEGER }) },
}));

vi.mock("@/app/store/global", () => ({
    MOS: {
        makeORef: (_otype: string, oid: string) => oid,
        getMuxObjectAtom: (oid: string) => {
            if (!layoutStateSignals.has(oid)) {
                const [get, set] = createSignal<LayoutState>({ otype: "layout", oid, version: 1, meta: {} } as LayoutState);
                const atom = () => get();
                (atom as any)._set = set;
                layoutStateSignals.set(oid, atom as unknown as SignalAtom<LayoutState>);
            }
            return layoutStateSignals.get(oid);
        },
        getObjectValue: (oref: string) => layoutStateSignals.get(oref)?.(),
        setObjectValue: (value: any) => layoutStateSignals.get(value.oid)?._set(value),
    },
    getSettingsKeyAtom: () => createSignal(0.75)[0],
    globalStore: {
        get: (accessor: any) => (typeof accessor === "function" ? accessor() : undefined),
        set: (setter: any, value: any) => setter?._set?.(value),
    },
}));

vi.mock("@/app/store/focusManager", () => ({
    focusManager: { requestNodeFocus: () => {}, refocusNode: () => {}, ensureSelectionFocused: () => {}, claimFocusOnMount: () => {} },
}));

// The window-edge session takes its events from the host and its model from the showing tab.
const host = vi.hoisted(() => ({
    listeners: new Map<string, (payload?: any) => void>(),
    model: undefined as unknown,
}));
vi.mock("@/util/app-api", () => ({
    getApi: () => ({
        listen: async (event: string, callback: (payload?: any) => void) => {
            host.listeners.set(event, callback);
            return () => {};
        },
    }),
}));
vi.mock("@/layout/lib/layoutModelHooks", async (importOriginal) => ({
    ...(await importOriginal<object>()),
    getLayoutModelForStaticTab: () => host.model,
}));

const box = { top: 0, left: 0, width: 1200, height: 800 };

function createLayoutModel(): LayoutModel {
    const [getTab] = createSignal<Tab>({ otype: "tab", oid: "tab-1", version: 1, meta: {}, name: "t", layoutstate: "layout-1", blockids: [] });
    const model = new LayoutModel(getTab);
    model.displayContainerRef.current = { getBoundingClientRect: () => ({ ...box }) } as any;
    return model;
}

const leaf = (id: string, minimized = false): LayoutNode => {
    const n = newLayoutNode(FlexDirection.Column, 10, undefined, { blockId: id });
    if (minimized) n.minimized = true;
    return n;
};

const handlesOf = (model: LayoutModel, nodeId: string) =>
    [...(model.additionalProps()[nodeId]?.resizeHandles ?? [])].sort((a, b) => a.centerPx - b.centerPx);

/** Everything a layout pass publishes, as plain data. */
function published(model: LayoutModel) {
    return JSON.parse(
        JSON.stringify({
            props: model.additionalProps(),
            leafs: model.leafs().map((l) => l.id),
            leafOrder: model.leafOrder(),
            minimized: [...model.minimizedNodeIds()].sort(),
            tree: model.treeState.rootNode,
        })
    );
}

/** The rect a pane is shown at, in whole pixels. */
function rectOf(model: LayoutModel, node: LayoutNode) {
    const r = model.additionalProps()[node.id]?.rect;
    return r && { left: Math.round(r.left), top: Math.round(r.top), width: Math.round(r.width), height: Math.round(r.height) };
}

/** Run `move`, and return how many layout passes it ran. Then check that one more pass would publish nothing new. */
function passesOf(model: LayoutModel, move: () => void): number {
    const passes = vi.spyOn(model, "updateTree");
    move();
    const count = passes.mock.calls.length;
    passes.mockRestore();
    const shown = published(model);
    model.updateTree(false);
    expect(published(model)).toEqual(shown);
    return count;
}

describe("layout passes per resize move", () => {
    beforeEach(() => {
        layoutStateSignals.clear();
        host.listeners.clear();
        host.model = undefined;
        Object.assign(box, { top: 0, left: 0, width: 1200, height: 800 });
        vi.useFakeTimers();
    });

    afterEach(() => {
        vi.useRealTimers();
    });

    it("a border drag between two panes lays the tree out once per move, and shows the border where the pointer is", () => {
        const model = createLayoutModel();
        const A = leaf("A"), B = leaf("B");
        const root = newLayoutNode(FlexDirection.Row, 10, [A, B]);
        model.treeState.rootNode = root;
        model.updateTree();
        const [h] = handlesOf(model, root.id);
        const start = { a: rectOf(model, A)!, b: rectOf(model, B)! };
        expect(start.a.width).toBe(start.b.width);

        for (const dx of [-40, -120, -200, 60]) {
            expect(passesOf(model, () => model.onResizeMove(h, h.centerPx + dx, 100))).toBe(1);
            // The border follows the pointer: A takes the move, B gives it, nothing else changes.
            expect(rectOf(model, A)!.width).toBe(start.a.width + dx);
            expect(rectOf(model, B)!.width).toBe(start.b.width - dx);
            expect(rectOf(model, B)!.left).toBe(start.b.left + dx);
            expect(rectOf(model, A)!.height).toBe(start.a.height);
        }

        // The release commits what the last move showed, and moves nothing.
        const shown = { a: rectOf(model, A), b: rectOf(model, B) };
        model.onResizeEnd();
        expect({ a: rectOf(model, A), b: rectOf(model, B) }).toEqual(shown);
        expect(model.getter(model.pendingTreeAction.currentValueAtom)).toBeUndefined();
    });

    it("a border drag in a nested tree with a collapsed pane, plain and with Shift, lays it out once per move", () => {
        for (const group of [false, true]) {
            const model = createLayoutModel();
            const A = leaf("A"), B1 = leaf("B1"), B2 = leaf("B2"), chip = leaf("chip", true), C = leaf("C");
            const column = newLayoutNode(FlexDirection.Column, 10, [B1, chip, B2]);
            const root = newLayoutNode(FlexDirection.Row, 10, [A, column, C]);
            model.treeState.rootNode = root;
            model.updateTree();

            // The outer border between A and the column.
            const [outer] = handlesOf(model, root.id);
            const before = rectOf(model, C)!;
            for (const dx of [30, 90, 150]) {
                expect(passesOf(model, () => model.onResizeMove(outer, outer.centerPx + dx, 100, group))).toBe(1);
            }
            expect(rectOf(model, A)!.width).toBeGreaterThan(rectOf(model, B1)!.width);
            // A plain drag moves one border: the pane on the far side keeps its rect. With Shift it gives too.
            if (!group) expect(rectOf(model, C)).toEqual(before);
            else expect(rectOf(model, C)!.width).toBeLessThan(before.width);
            model.onResizeEnd();

            // The inner border across the collapsed pane.
            const inner = handlesOf(model, column.id)[0];
            const b1 = rectOf(model, B1)!;
            for (const dy of [20, 60]) {
                expect(passesOf(model, () => model.onResizeMove(inner, 500, inner.centerPx + dy, group))).toBe(1);
            }
            expect(rectOf(model, B1)!.height).toBe(b1.height + 60);
            const shown = published(model).props;
            model.onResizeEnd();
            const after = published(model).props;
            for (const n of [A, B1, B2, chip, C]) expect(after[n.id].rect).toEqual(shown[n.id].rect);
        }
    });

    it("a Shift window-edge resize lays the tree out once per tick, and feeds the edge pane only", () => {
        const model = createLayoutModel();
        const A = leaf("A"), B = leaf("B"), C = leaf("C");
        const root = newLayoutNode(FlexDirection.Row, 10, [A, B, C]);
        model.treeState.rootNode = root;
        model.updateTree();
        host.model = model;
        installWindowEdgeResizeListener();
        vi.runAllTicks();
        const fire = async (event: string, payload?: unknown) => {
            await vi.waitFor(() => expect(host.listeners.has(event)).toBe(true));
            host.listeners.get(event)!(payload);
        };
        const start = { a: rectOf(model, A)!, b: rectOf(model, B)!, c: rectOf(model, C)! };

        return (async () => {
            await fire("windowresize:begin");
            for (const width of [1260, 1380, 1500]) {
                // The window grew: the container reports it, then the host's tick stages the weights.
                box.width = width;
                model.onContainerResize(undefined, { borderBoxSize: [{ inlineSize: width, blockSize: box.height }] } as any);
                const tick = host.listeners.get("windowresize:tick")!;
                expect(passesOf(model, () => tick({ edge: "right", shiftHeld: true }))).toBe(1);
                expect(rectOf(model, A)).toEqual(start.a);
                expect(rectOf(model, B)).toEqual(start.b);
                expect(rectOf(model, C)!.width).toBe(start.c.width + (width - 1200));
            }
            // Shift released mid-resize: one pass again, back to proportional sizes.
            const tick = host.listeners.get("windowresize:tick")!;
            expect(passesOf(model, () => tick({ edge: "right", shiftHeld: false }))).toBe(1);
            expect(rectOf(model, A)!.width).toBe(rectOf(model, C)!.width);

            expect(passesOf(model, () => tick({ edge: "right", shiftHeld: true }))).toBe(1);
            const shown = { a: rectOf(model, A), b: rectOf(model, B), c: rectOf(model, C) };
            await fire("windowresize:end");
            expect({ a: rectOf(model, A), b: rectOf(model, B), c: rectOf(model, C) }).toEqual(shown);
            expect(model.getter(model.pendingTreeAction.currentValueAtom)).toBeUndefined();
        })();
    });
});
