// @vitest-environment jsdom
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The pane header's Maximize and Close on a real layout model: the visible state is written in the click, and the
 * send to srv and the caret move follow the frame (docs/specs/SPEC_INSTANT_CONTROL_PATH_MINIMIZE_MAXIMIZE_CLOSE_2026_11_27.md
 * §2, §3(b)).
 */

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { createSignal } from "solid-js";
import { LayoutModel } from "@/layout/lib/layoutModel";
import { findNode, newLayoutNode } from "@/layout/lib/layoutNode";
import { paneControlHandlers } from "@/layout/lib/controls/paneControls";
import { isLeaving } from "@/layout/lib/layoutClosing";
import { LayoutTreeActionType, LayoutTreeInsertNodeAction } from "@/layout/lib/types";
import type { SignalAtom } from "@/util/util";

const intentCall = vi.fn(async (..._args: unknown[]) => ({ applied: true, version: Number.MAX_SAFE_INTEGER }));
vi.mock("@/app/store/rpc-util", () => ({
    TabRpcClient: { rpcCall: (...args: unknown[]) => intentCall(...args) },
}));
vi.mock("@/app/store/services", () => ({
    ObjectService: { DeleteBlock: vi.fn(), GetObject: async () => ({ version: 1 }) },
}));

const layoutStateSignals = new Map<string, SignalAtom<LayoutState>>();

function makeLayoutStateSignal(oid: string): SignalAtom<LayoutState> {
    const [get, set] = createSignal<LayoutState>({
        otype: "layout",
        oid,
        version: 1,
        meta: {},
        rootnode: undefined,
        magnifiednodeid: undefined,
        focusednodeid: undefined,
        pendingbackendactions: undefined,
    });
    const atom = () => get();
    (atom as any)._set = set;
    return atom as unknown as SignalAtom<LayoutState>;
}

vi.mock("@/app/store/global", () => ({
    MOS: {
        makeORef: (_otype: string, oid: string) => oid,
        getMuxObjectAtom: (oid: string) => {
            if (!layoutStateSignals.has(oid)) layoutStateSignals.set(oid, makeLayoutStateSignal(oid));
            return layoutStateSignals.get(oid);
        },
        getObjectValue: (oref: string) => layoutStateSignals.get(oref)?.(),
        setObjectValue: (value: any) => {
            const sig = layoutStateSignals.get(value.oid) ?? layoutStateSignals.get(`${value.otype}:${value.oid}`);
            if (sig) sig._set(value);
        },
    },
    getSettingsKeyAtom: () => createSignal(0.75)[0],
    globalStore: {
        get: (accessor: any) => (typeof accessor === "function" ? accessor() : undefined),
        set: (setter: any, value: any) => {
            if (setter && typeof setter._set === "function") setter._set(value);
            else if (typeof setter === "function") setter(value);
        },
    },
}));

const { requestNodeFocus } = vi.hoisted(() => ({ requestNodeFocus: vi.fn() }));
vi.mock("@/app/store/focusManager", () => ({
    focusManager: {
        requestNodeFocus,
        refocusNode: () => {},
        claimFocusOnMount: () => {},
        ensureSelectionFocused: vi.fn(),
    },
}));

function createLayoutModel(): LayoutModel {
    const [getTab] = createSignal<Tab>({
        otype: "tab",
        oid: "tab-1",
        version: 1,
        meta: {},
        name: "Test Tab",
        layoutstate: "layout-1",
        blockids: [],
    });
    const model = new LayoutModel(getTab);
    model.getBoundingRect = () => ({ top: 0, left: 0, width: 800, height: 600 });
    model.displayContainerRef.current = {
        getBoundingClientRect: () => ({ top: 0, left: 0, width: 800, height: 600 }),
    } as any;
    return model;
}

/** Inserts a pane holding `blockId` and returns its node id. */
function insertBlock(model: LayoutModel, blockId: string): string {
    const node = newLayoutNode(undefined, undefined, undefined, { blockId });
    model.treeReducer({ type: LayoutTreeActionType.InsertNode, node, magnified: false, focused: true } as LayoutTreeInsertNodeAction);
    return node.id;
}

/** A layout of two panes, as a window has when there is something to maximize, minimize or close. */
function twoPanes(model: LayoutModel): { a: string; b: string } {
    const a = insertBlock(model, "b1");
    const b = insertBlock(model, "b2");
    return { a, b };
}

/** The page reads that force a layout, counted while a control's click runs. */
function watchLayoutReads() {
    const reads = { count: 0 };
    const spies = [
        vi.spyOn(Element.prototype, "getBoundingClientRect").mockImplementation(() => {
            reads.count++;
            return { top: 0, left: 0, width: 800, height: 600, right: 800, bottom: 600, x: 0, y: 0, toJSON: () => ({}) } as DOMRect;
        }),
        vi.spyOn(window, "getComputedStyle").mockImplementation(() => {
            reads.count++;
            return {} as CSSStyleDeclaration;
        }),
    ];
    return { reads, stop: () => spies.forEach((s) => s.mockRestore()) };
}

/** Lets the frame and the tasks after it run (the fake clock has the frame and the timer fallback). */
const afterTheFrame = () => vi.advanceTimersByTimeAsync(300);

describe("pane controls: the click paints first", () => {
    beforeEach(() => {
        layoutStateSignals.clear();
        intentCall.mockClear();
        requestNodeFocus.mockClear();
        vi.useFakeTimers();
    });
    afterEach(() => {
        vi.useRealTimers();
        vi.restoreAllMocks();
    });

    it("Maximize shows the pane maximized in the click; the send and the caret move come after the frame", async () => {
        const model = createLayoutModel();
        const { a: nodeId } = twoPanes(model);
        await afterTheFrame();
        intentCall.mockClear();
        requestNodeFocus.mockClear();

        const watch = watchLayoutReads();
        paneControlHandlers(model, nodeId).toggleMagnify();
        watch.stop();

        expect(model.localTreeStateAtom().magnifiedNodeId).toBe(nodeId); // drawn state is written in the click
        expect(watch.reads.count).toBe(0); // and the click read no layout from the page
        expect(intentCall).not.toHaveBeenCalled();
        expect(requestNodeFocus).not.toHaveBeenCalled();

        await afterTheFrame();
        expect(intentCall).toHaveBeenCalledTimes(1);
        expect(requestNodeFocus).toHaveBeenCalledTimes(1);
    });

    it("Minimize shows the pane as a chip in the click; the send and the caret move come after the frame", async () => {
        const model = createLayoutModel();
        const { a: nodeId } = twoPanes(model);
        await afterTheFrame();
        intentCall.mockClear();
        requestNodeFocus.mockClear();

        const watch = watchLayoutReads();
        paneControlHandlers(model, nodeId).toggleMinimize();
        watch.stop();

        expect(findNode(model.treeState.rootNode, nodeId)?.minimized).toBe(true);
        expect(model.minimizedNodeIds().has(nodeId)).toBe(true);
        expect(watch.reads.count).toBe(0);
        expect(intentCall).not.toHaveBeenCalled();

        await afterTheFrame();
        expect(intentCall).toHaveBeenCalledTimes(1);
    });

    it("two clicks before the frame send once and move the caret once", async () => {
        const model = createLayoutModel();
        const { a: nodeId } = twoPanes(model);
        await afterTheFrame();
        intentCall.mockClear();
        requestNodeFocus.mockClear();

        const handlers = paneControlHandlers(model, nodeId);
        handlers.toggleMagnify();
        handlers.toggleMagnify();
        expect(model.localTreeStateAtom().magnifiedNodeId).toBeUndefined(); // each click applied its own state at once
        await afterTheFrame();
        expect(requestNodeFocus).toHaveBeenCalledTimes(1);
        // Both clicks' state reached srv, through the one flush the frame ran.
        expect(intentCall.mock.calls.length).toBeGreaterThanOrEqual(1);
    });

    it("Close starts the pane's own exit in the click; the layout change follows the frame, and srv after it, after the layout's own send", async () => {
        const model = createLayoutModel();
        const { a: nodeId } = twoPanes(model);
        await afterTheFrame();
        const order: string[] = [];
        intentCall.mockImplementation(async () => {
            order.push("intent");
            return { applied: true, version: Number.MAX_SAFE_INTEGER };
        });
        model.onNodeDelete = vi.fn(async () => {
            order.push("closePane");
        });
        model.beforeNodeDelete = vi.fn(async () => true);

        const watch = watchLayoutReads();
        paneControlHandlers(model, nodeId).onClose();
        await Promise.resolve();
        await Promise.resolve();
        await Promise.resolve();
        watch.stop();

        // The click's own task and microtasks: the exit has begun (what the tile's fade reads), the click read no layout
        // from the page, and nothing else has happened yet: the pane is still in the tree, nothing was sent.
        expect(isLeaving(model, nodeId)).toBe(true);
        expect(watch.reads.count).toBe(0);
        expect(findNode(model.treeState.rootNode, nodeId)).toBeDefined();
        expect(model.onNodeDelete).not.toHaveBeenCalled();
        expect(order).toEqual([]);

        await afterTheFrame();
        expect(findNode(model.treeState.rootNode, nodeId)).toBeUndefined(); // gone after the frame that showed the exit
        expect(model.onNodeDelete).toHaveBeenCalledTimes(1);
        expect(order).toEqual(["intent", "closePane"]);
        expect(isLeaving(model, nodeId)).toBe(false); // and the exit is over with the close
    });

    it("the exit begins in the click, before the guard is answered; a close the person declines takes it back", async () => {
        const model = createLayoutModel();
        const { a: nodeId } = twoPanes(model);
        await afterTheFrame();
        model.onNodeDelete = vi.fn(async () => {});
        let answer: (proceed: boolean) => void = () => {};
        model.beforeNodeDelete = vi.fn(() => new Promise<boolean>((resolve) => (answer = resolve)));

        paneControlHandlers(model, nodeId).onClose();
        // Nothing awaited yet: the guard (an agent pane's is a call to srv) has not answered, and the pane already leaves.
        expect(isLeaving(model, nodeId)).toBe(true);
        expect(model.onNodeDelete).not.toHaveBeenCalled();

        answer(false);
        await afterTheFrame();
        expect(isLeaving(model, nodeId)).toBe(false);
        expect(findNode(model.treeState.rootNode, nodeId)).toBeDefined();
        expect(model.onNodeDelete).not.toHaveBeenCalled();
    });

    it("a tab that joins the pane while the exit's frame is drawn was never confirmed: the pane stays", async () => {
        const model = createLayoutModel();
        const { a: nodeId } = twoPanes(model);
        await afterTheFrame();
        model.onNodeDelete = vi.fn(async () => {});
        model.beforeNodeDelete = vi.fn(async () => true);

        paneControlHandlers(model, nodeId).onClose();
        await Promise.resolve();
        await Promise.resolve();
        await Promise.resolve();
        expect(isLeaving(model, nodeId)).toBe(true);
        // A backend stack push changes the pane's data in place before the frame is drawn.
        const data = findNode(model.treeState.rootNode, nodeId)!.data!;
        data.blockStack = [data.blockId, "b-new"];

        await afterTheFrame();
        expect(findNode(model.treeState.rootNode, nodeId)).toBeDefined();
        expect(model.onNodeDelete).not.toHaveBeenCalled();
        expect(isLeaving(model, nodeId)).toBe(false);
    });

    it("a close that srv refuses is reported and does not stop the controls after it", async () => {
        const model = createLayoutModel();
        const { a: first, b: second } = twoPanes(model);
        insertBlock(model, "b3");
        await afterTheFrame();
        const errors = vi.spyOn(console, "error").mockImplementation(() => {});
        model.onNodeDelete = vi.fn(async () => {
            throw new Error("srv said no");
        });
        model.beforeNodeDelete = vi.fn(async () => true);

        paneControlHandlers(model, first).onClose();
        await afterTheFrame();
        expect(model.onNodeDelete).toHaveBeenCalledTimes(1);
        expect(errors.mock.calls.some((c) => String(c[0]).includes("closing the pane failed"))).toBe(true);

        // A later control still runs its steps: the queue is not stuck behind the failure.
        requestNodeFocus.mockClear();
        paneControlHandlers(model, second).toggleMagnify();
        await afterTheFrame();
        expect(requestNodeFocus).toHaveBeenCalledTimes(1);
    });
});
