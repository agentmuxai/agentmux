// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// The release of a border drag: only the panes the drag resized hold their body, from its first move to its end.
//
// A pane holds its body while the layout says a splitter is dragged and the pane is one the drag holds
// (app/block/pane-body-hold.ts `paneHeldByDrag`). The release cleared the set of held panes before the staged
// resize, and "no set" reads as "every pane", so for a moment every other pane of the layout took a hold too and
// dropped it again: one hold per pane that was not resized, on every release. These tests count the holds.

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { createEffect, createRoot, createSignal } from "solid-js";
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
                layoutStateSignals.set(oid, Object.assign(() => get(), { _set: set }) as unknown as SignalAtom<LayoutState>);
            }
            return layoutStateSignals.get(oid);
        },
        getObjectValue: (oref: string) => layoutStateSignals.get(oref)?.(),
        setObjectValue: (value: LayoutState) => layoutStateSignals.get(value.oid)?._set(value),
    },
    getSettingsKeyAtom: () => createSignal(0.75)[0],
    globalStore: {
        get: (accessor: unknown) => (typeof accessor === "function" ? accessor() : undefined),
        set: (setter: { _set?: (value: unknown) => void } | undefined, value: unknown) => setter?._set?.(value),
    },
}));

vi.mock("@/app/store/focusManager", () => ({
    focusManager: { requestNodeFocus: () => {}, refocusNode: () => {}, ensureSelectionFocused: () => {}, claimFocusOnMount: () => {} },
}));

import { paneHeldByDrag } from "@/app/block/pane-body-hold";
import { LayoutModel } from "@/layout/lib/layoutModel";
import { newLayoutNode } from "@/layout/lib/layoutNode";
import { FlexDirection, LayoutTreeActionType, type LayoutNode, type LayoutTreeDeleteNodeAction } from "@/layout/lib/types";

const undo: (() => void)[] = [];

const leaf = (id: string): LayoutNode => newLayoutNode(FlexDirection.Column, 10, undefined, { blockId: id });

/** A layout of `ids` in a row, laid out, with a count of how often each pane takes a body hold. */
function rowOf(ids: string[]) {
    const [getTab] = createSignal<Tab>({ otype: "tab", oid: "tab-1", version: 1, meta: {}, name: "t", layoutstate: "layout-1", blockids: [] });
    const model = new LayoutModel(getTab);
    model.displayContainerRef.current = { getBoundingClientRect: () => ({ top: 0, left: 0, width: 1600, height: 800 }) } as unknown as HTMLDivElement;
    const panes = ids.map(leaf);
    const root = newLayoutNode(FlexDirection.Row, 10, panes);
    model.treeState.rootNode = root;
    model.updateTree();
    const handles = [...(model.additionalProps()[root.id]?.resizeHandles ?? [])].sort((a, b) => a.centerPx - b.centerPx);
    const holds: Record<string, number> = Object.fromEntries(ids.map((id) => [id, 0]));
    const holding = new Set<string>();
    const dispose = createRoot((off) => {
        for (const [i, pane] of panes.entries()) {
            const nodeModel = model.getNodeModel(pane);
            // What block.tsx gives `usePaneBodyHold`: each time it turns true the pane measures and holds its body.
            createEffect(() => {
                const held = paneHeldByDrag(nodeModel);
                if (held && !holding.has(ids[i])) holds[ids[i]]++;
                if (held) holding.add(ids[i]);
                else holding.delete(ids[i]);
            });
        }
        return off;
    });
    undo.push(dispose, () => model.dispose());
    return { model, handles, holds, holding };
}

beforeEach(() => {
    layoutStateSignals.clear();
    vi.useFakeTimers();
});

afterEach(() => {
    for (const stop of undo.splice(0)) stop();
    vi.useRealTimers();
});

describe("the body holds of a border drag", () => {
    it("are taken by the two panes beside the border only, once each, through a release that comes after a pause", () => {
        const { model, handles, holds, holding } = rowOf(["A", "B", "C", "D", "E", "F"]);
        for (const dx of [20, 60, 90]) {
            model.onResizeMove(handles[0], handles[0].centerPx + dx, 100);
            vi.advanceTimersByTime(16);
        }
        expect([...holding].sort()).toEqual(["A", "B"]);
        // The pointer rested, as it does behind the handle's release debounce on Windows and macOS.
        vi.advanceTimersByTime(40);
        model.onResizeEnd();
        vi.advanceTimersByTime(40);
        expect(holding.size).toBe(0);
        expect(holds).toEqual({ A: 1, B: 1, C: 0, D: 0, E: 0, F: 0 });
    });

    it("are taken by those two only when the release follows the last move at once", () => {
        const { model, handles, holds, holding } = rowOf(["A", "B", "C", "D", "E", "F"]);
        model.onResizeMove(handles[2], handles[2].centerPx - 30, 100);
        vi.advanceTimersByTime(16);
        model.onResizeMove(handles[2], handles[2].centerPx - 50, 100);
        // A `pointerup` right behind the move (Linux): the layout says the drag is over a few ms later.
        model.onResizeEnd();
        expect(holds).toEqual({ A: 0, B: 0, C: 1, D: 1, E: 0, F: 0 });
        vi.advanceTimersByTime(40);
        expect(holding.size).toBe(0);
        expect(holds).toEqual({ A: 0, B: 0, C: 1, D: 1, E: 0, F: 0 });
    });

    it("are taken by every pane of the group with Shift, and by no other at the release", () => {
        const { model, handles, holds } = rowOf(["A", "B", "C", "D"]);
        model.onResizeMove(handles[1], handles[1].centerPx + 40, 100, true);
        vi.advanceTimersByTime(40);
        model.onResizeEnd();
        vi.advanceTimersByTime(40);
        expect(holds).toEqual({ A: 1, B: 1, C: 1, D: 1 });
    });

    it("are taken again by the panes of the next drag, and only by them", () => {
        const { model, handles, holds } = rowOf(["A", "B", "C", "D"]);
        model.onResizeMove(handles[0], handles[0].centerPx + 40, 100);
        vi.advanceTimersByTime(40);
        model.onResizeEnd();
        vi.advanceTimersByTime(40);
        model.onResizeMove(handles[2], handles[2].centerPx - 40, 100);
        vi.advanceTimersByTime(40);
        model.onResizeEnd();
        vi.advanceTimersByTime(40);
        expect(holds).toEqual({ A: 1, B: 1, C: 1, D: 1 });
    });

    it("leave no pane held, and the set of held panes empty, once the drag is over", () => {
        const { model, handles, holding } = rowOf(["A", "B", "C"]);
        model.onResizeMove(handles[0], handles[0].centerPx + 40, 100);
        expect(model.splitterHeldNodeIds()).not.toBeNull();
        model.onResizeEnd();
        vi.advanceTimersByTime(40);
        expect(model.splitterHeldNodeIds()).toBeNull();
        expect(holding.size).toBe(0);
    });
});

describe("a pane that goes while its border is dragged", () => {
    it("is released without a throw, resizes nothing and leaves the window not resizing", () => {
        const { model, handles } = rowOf(["A", "B", "C"]);
        model.onResizeMove(handles[0], handles[0].centerPx + 40, 100);
        vi.advanceTimersByTime(40);
        model.treeReducer({ type: LayoutTreeActionType.DeleteNode, nodeId: model.treeState.rootNode.children![1].id } as LayoutTreeDeleteNodeAction);
        const sizes = () => model.treeState.rootNode.children!.map((c) => c.size);
        const before = sizes();
        expect(() => model.onResizeEnd()).not.toThrow();
        vi.advanceTimersByTime(40);
        expect(model.isSplitterDragging()).toBe(false);
        expect(sizes()).toEqual(before);
    });
});
