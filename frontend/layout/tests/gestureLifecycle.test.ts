// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
// @vitest-environment jsdom

// Every gesture of a layout is on while it lasts and off when it is over, as the window is asked about it
// (app/drag/gesture.ts): a border drag, a Shift window-edge resize and a pane drag, each ended the ways it can
// end (a release, Escape, a pointer the window lost, the layout going away). The gestures are driven through the
// real layout model; a gesture left on would keep the catch-up of hidden panes waiting for ever.

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { createSignal } from "solid-js";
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

// The window-edge session takes its events from the host and its model from the showing tab.
const host = vi.hoisted(() => ({
    listeners: new Map<string, (payload?: unknown) => void>(),
    model: undefined as unknown,
}));
vi.mock("@/util/app-api", () => ({
    getApi: () => ({
        listen: async (event: string, callback: (payload?: unknown) => void) => {
            host.listeners.set(event, callback);
            return () => {};
        },
    }),
}));
vi.mock("@/layout/lib/layoutModelHooks", async (importOriginal) => ({
    ...(await importOriginal<object>()),
    getLayoutModelForStaticTab: () => host.model,
}));

// A pane drag's own collaborators outside the layout: the host's Escape answer and the cross-window payload.
vi.mock("@/app/drag/native-cancel", () => ({ endedByEscape: async () => false }));
vi.mock("@/app/drag/CrossWindowDragMonitor", () => ({ setCurrentDragPayload: () => {} }));

import { endDrag, markEscaped } from "@/app/drag/drag-session";
import { gestureOn, gesturesOn } from "@/app/drag/gesture";
import { layoutBehind, markLayoutBehind, noteWindowResize, resetWindowResizeForTests, WINDOW_RESIZE_SETTLE_MS } from "@/app/platform/window-resize";
import { LayoutModel } from "@/layout/lib/layoutModel";
import { newLayoutNode } from "@/layout/lib/layoutNode";
import { endTileDrag, releaseTileDrag, startTileDrag } from "@/layout/lib/tile-drag";
import { FlexDirection, type LayoutNode } from "@/layout/lib/types";
import { installWindowEdgeResizeListener } from "@/layout/lib/windowEdgeResize";

const box = { top: 0, left: 0, width: 1200, height: 800 };
const models: LayoutModel[] = [];

function createLayoutModel(tabId = "tab-1"): LayoutModel {
    const [getTab] = createSignal<Tab>({ otype: "tab", oid: tabId, version: 1, meta: {}, name: "t", layoutstate: `layout-${tabId}`, blockids: [] });
    const model = new LayoutModel(getTab);
    model.displayContainerRef.current = { getBoundingClientRect: () => ({ ...box }) } as unknown as HTMLDivElement;
    models.push(model);
    return model;
}

const leaf = (id: string): LayoutNode => newLayoutNode(FlexDirection.Column, 10, undefined, { blockId: id });

/** A layout of three panes in a row, laid out. */
function threePanes(tabId?: string) {
    const model = createLayoutModel(tabId);
    const panes = [leaf("A"), leaf("B"), leaf("C")];
    const root = newLayoutNode(FlexDirection.Row, 10, panes);
    model.treeState.rootNode = root;
    model.updateTree();
    const handles = [...(model.additionalProps()[root.id]?.resizeHandles ?? [])].sort((a, b) => a.centerPx - b.centerPx);
    return { model, panes, handles };
}

/** The staged resize is published at most this long after it is cleared (the layout's pending-action throttle). */
const settle = () => vi.advanceTimersByTime(10);

beforeEach(() => {
    layoutStateSignals.clear();
    host.listeners.clear();
    host.model = undefined;
    vi.useFakeTimers();
});

afterEach(() => {
    endDrag("cancel");
    for (const model of models.splice(0)) model.dispose();
    resetWindowResizeForTests();
    vi.useRealTimers();
    vi.unstubAllGlobals();
});

describe("a border drag", () => {
    it("is on from its first move to its release", () => {
        const { model, handles } = threePanes();
        expect(gesturesOn()).toEqual([]);
        for (const dx of [-40, -120, 60]) {
            model.onResizeMove(handles[0], handles[0].centerPx + dx, 100);
            expect(gesturesOn()).toEqual(["splitter"]);
        }
        model.onResizeEnd();
        settle();
        expect(gestureOn()).toBe(false);
    });

    it("is over when the handle loses its pointer: every platform's handle ends it as a release does", () => {
        const { model, handles } = threePanes();
        model.onResizeMove(handles[1], handles[1].centerPx + 30, 100, true);
        expect(gestureOn("splitter")).toBe(true);
        // `lostpointercapture` (Windows, macOS), `pointercancel` and a move with no button down (Linux) all call this.
        model.onResizeEnd();
        model.onResizeEnd();
        settle();
        expect(gesturesOn()).toEqual([]);
    });

    it("is never on for a press on a border that is released without a move", () => {
        const { model } = threePanes();
        model.onResizeEnd();
        settle();
        expect(gestureOn()).toBe(false);
    });

    it("pauses the catch-up of hidden panes once, and lets it go on at the release", () => {
        vi.stubGlobal("requestIdleCallback", undefined);
        const { model, handles } = threePanes();
        noteWindowResize();
        for (const id of ["a", "b", "c"]) markLayoutBehind(id);
        vi.advanceTimersByTime(WINDOW_RESIZE_SETTLE_MS + 16);
        expect(["a", "b", "c"].map(layoutBehind)).toEqual([false, true, true]);

        model.onResizeMove(handles[0], handles[0].centerPx + 40, 100);
        model.onResizeMove(handles[0], handles[0].centerPx + 80, 100);
        vi.advanceTimersByTime(500);
        expect(["a", "b", "c"].map(layoutBehind)).toEqual([false, true, true]);

        model.onResizeEnd();
        settle();
        vi.advanceTimersByTime(16);
        expect(["a", "b", "c"].map(layoutBehind)).toEqual([false, false, true]);
    });
});

describe("a Shift window-edge resize", () => {
    it("is on from the first tick that stages sizes to the end of the resize, with Shift held or let go", async () => {
        for (const shiftAtEnd of [true, false]) {
            const { model } = threePanes();
            host.model = model;
            installWindowEdgeResizeListener();
            vi.runAllTicks();
            await vi.waitFor(() => expect(host.listeners.has("windowresize:end")).toBe(true));
            const fire = (event: string, payload?: unknown) => host.listeners.get(event)!(payload);

            fire("windowresize:begin");
            // No Shift: the panes keep their shares, nothing is staged, no gesture of the layout's.
            fire("windowresize:tick", { edge: "right", shiftHeld: false });
            expect(gestureOn("splitter")).toBe(false);

            box.width = 1300;
            model.onContainerResize(undefined, { borderBoxSize: [{ inlineSize: 1300, blockSize: box.height }] } as unknown as ResizeObserverEntry);
            fire("windowresize:tick", { edge: "right", shiftHeld: true });
            expect(gestureOn("splitter")).toBe(true);
            if (!shiftAtEnd) fire("windowresize:tick", { edge: "right", shiftHeld: false });
            expect(gestureOn("splitter")).toBe(true);

            fire("windowresize:end");
            settle();
            expect(gesturesOn(), `shift at end: ${shiftAtEnd}`).toEqual([]);
            box.width = 1200;
        }
    });
});

describe("a pane drag", () => {
    it("is on from its start; the layout's part ends at the release, the drag at the end of its session", () => {
        const { model, panes } = threePanes();
        startTileDrag(panes[0], model);
        expect(gesturesOn()).toEqual(["drag", "pane-drag"]);
        releaseTileDrag(model);
        expect(gesturesOn()).toEqual(["drag"]);
        endTileDrag("drop");
        expect(gestureOn()).toBe(false);
    });

    it("is over after Escape", () => {
        const { model, panes } = threePanes();
        startTileDrag(panes[1], model);
        markEscaped();
        expect(gesturesOn()).toEqual(["drag", "pane-drag"]);
        releaseTileDrag(model);
        endTileDrag("cancel");
        expect(gesturesOn()).toEqual([]);
    });

    it("is over when the window lost the pointer: no release reached the source, the next press or dragend ends it", () => {
        for (const lost of ["pointerdown", "dragend"]) {
            const { model, panes } = threePanes();
            startTileDrag(panes[2], model);
            expect(gestureOn("pane-drag")).toBe(true);
            window.dispatchEvent(new Event(lost));
            expect(gesturesOn(), lost).toEqual([]);
            expect(model.activeDrag()).toBe(false);
        }
    });

    it("is over in a layout shown under the drag when that layout is told so", () => {
        const source = threePanes("tab-1");
        const under = threePanes("tab-2");
        startTileDrag(source.panes[0], source.model);
        // A pane dragged over another window tab: that tab's layout shows the drag too (droppable-tab.tsx).
        under.model.activeDrag._set(true);
        releaseTileDrag(source.model);
        expect(gestureOn("pane-drag")).toBe(true);
        under.model.activeDrag._set(false);
        expect(gestureOn("pane-drag")).toBe(false);
        endTileDrag("drop");
        expect(gestureOn()).toBe(false);
    });
});

describe("a layout that goes away", () => {
    it("takes its gestures with it, even one left on", () => {
        const { model, panes, handles } = threePanes();
        model.onResizeMove(handles[0], handles[0].centerPx + 40, 100);
        model.activeDrag._set(true);
        expect(gesturesOn()).toEqual(["pane-drag", "splitter"]);
        models.splice(models.indexOf(model), 1);
        model.dispose();
        expect(gesturesOn()).toEqual([]);
        expect(panes).toHaveLength(3);
    });
});
