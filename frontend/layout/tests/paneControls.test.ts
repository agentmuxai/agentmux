// @vitest-environment jsdom
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The pane header's Maximize, Minimize and Close on a real layout model: the click says it was heard in its own frame
 * (Maximize and Minimize dim the pane's tile, Close starts its exit), and the layout change, the send to srv and the
 * caret move follow the frame (docs/specs/SPEC_INSTANT_CONTROL_PATH_MINIMIZE_MAXIMIZE_CLOSE_2026_11_27.md
 * §2, §3(b)). A Restore from the maximized pane covers the window tab in the click (layoutRestoreCover.ts).
 */

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { createSignal } from "solid-js";
import { LayoutModel } from "@/layout/lib/layoutModel";
import { findNode, newLayoutNode } from "@/layout/lib/layoutNode";
import { paneControlHandlers } from "@/layout/lib/controls/paneControls";
import { isLeaving } from "@/layout/lib/layoutClosing";
import { __resetTabSwitchCover, tabSwitchCover } from "@/app/store/tab-switch-cover";
import { CONTROL_MARK_OPACITY, beginControlMark, endControlMark, isControlMarked, markedGhostCarryMs } from "@/layout/lib/layoutControlMark";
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
    atoms: { activeTabId: () => "tab-1" },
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
        __resetTabSwitchCover();
        vi.useRealTimers();
        vi.restoreAllMocks();
    });

    it("Maximize dims the pane in the click and makes the change after the frame; the send and the caret move follow it", async () => {
        const model = createLayoutModel();
        const { a: nodeId } = twoPanes(model);
        await afterTheFrame();
        intentCall.mockClear();
        requestNodeFocus.mockClear();

        const watch = watchLayoutReads();
        paneControlHandlers(model, nodeId).toggleMagnify();
        watch.stop();

        // The click's own task: the pane has heard it (the dim), nothing was read from the page, and the layout change that
        // would make the next frame slow has not been made.
        expect(isControlMarked(model, nodeId)).toBe(true);
        expect(model.localTreeStateAtom().magnifiedNodeId).toBeUndefined();
        expect(watch.reads.count).toBe(0);
        expect(intentCall).not.toHaveBeenCalled();
        expect(requestNodeFocus).not.toHaveBeenCalled();

        await afterTheFrame();
        expect(model.localTreeStateAtom().magnifiedNodeId).toBe(nodeId);
        expect(isControlMarked(model, nodeId)).toBe(false);
        expect(intentCall).toHaveBeenCalledTimes(1);
        expect(requestNodeFocus).toHaveBeenCalledTimes(1);
    });

    it("Minimize dims the pane in the click and makes the chip after the frame; the send follows it", async () => {
        const model = createLayoutModel();
        const { a: nodeId } = twoPanes(model);
        await afterTheFrame();
        intentCall.mockClear();
        requestNodeFocus.mockClear();

        const watch = watchLayoutReads();
        paneControlHandlers(model, nodeId).toggleMinimize({ chip: true });
        watch.stop();

        expect(isControlMarked(model, nodeId)).toBe(true);
        expect(findNode(model.treeState.rootNode, nodeId)?.minimized).toBeFalsy();
        expect(model.minimizedNodeIds().has(nodeId)).toBe(false);
        expect(watch.reads.count).toBe(0);
        expect(intentCall).not.toHaveBeenCalled();

        await afterTheFrame();
        expect(findNode(model.treeState.rootNode, nodeId)?.minimized).toBe(true);
        expect(model.minimizedNodeIds().has(nodeId)).toBe(true);
        expect(isControlMarked(model, nodeId)).toBe(false);
        expect(intentCall).toHaveBeenCalledTimes(1);
    });

    it("Restore from the maximized pane covers the window tab in the click; the change follows the frame", async () => {
        const model = createLayoutModel();
        const { a: nodeId } = twoPanes(model);
        await afterTheFrame();
        paneControlHandlers(model, nodeId).toggleMagnify();
        await afterTheFrame();
        expect(model.localTreeStateAtom().magnifiedNodeId).toBe(nodeId);
        intentCall.mockClear();

        const watch = watchLayoutReads();
        paneControlHandlers(model, nodeId).toggleMagnify();
        watch.stop();

        // The click's own task: one cover over the whole tab, nothing read from the page, and the change that gives every
        // pane back has not been made, nor sent.
        expect(tabSwitchCover()).toMatchObject({ phase: "covered", target: null });
        expect(model.localTreeStateAtom().magnifiedNodeId).toBe(nodeId);
        expect(isControlMarked(model, nodeId)).toBe(false);
        expect(watch.reads.count).toBe(0);
        expect(intentCall).not.toHaveBeenCalled();

        await afterTheFrame();
        expect(model.localTreeStateAtom().magnifiedNodeId).toBeUndefined();
        // Now the tab is what it will be: the workspace lifts the cover once it has settled.
        expect(tabSwitchCover()).toMatchObject({ phase: "covered", target: "tab-1", waitShows: true });
        expect(intentCall).toHaveBeenCalledTimes(1);
    });

    it("a restore whose change throws still lets the cover go, and a later restore works", async () => {
        const model = createLayoutModel();
        const { a: nodeId } = twoPanes(model);
        await afterTheFrame();
        paneControlHandlers(model, nodeId).toggleMagnify();
        await afterTheFrame();
        const warn = vi.spyOn(console, "warn").mockImplementation(() => {});
        const real = model.restoreMaximizedNode.bind(model);
        model.restoreMaximizedNode = () => {
            throw new Error("the layout refused");
        };
        paneControlHandlers(model, nodeId).toggleMagnify();
        expect(tabSwitchCover().phase).toBe("covered");
        await afterTheFrame();
        expect(tabSwitchCover().target).toBe("tab-1");
        expect(warn.mock.calls.some((c) => String(c[0]).includes("after-paint control step"))).toBe(true);

        model.restoreMaximizedNode = real;
        __resetTabSwitchCover();
        paneControlHandlers(model, nodeId).toggleMagnify();
        await afterTheFrame();
        expect(model.localTreeStateAtom().magnifiedNodeId).toBeUndefined();
    });

    it("a restore of a pane that is not in the tree brings no pane back: no cover, and its change is made in the click", async () => {
        const model = createLayoutModel();
        twoPanes(model);
        await afterTheFrame();
        const restore = vi.fn();
        model.restoreMaximizedNode = restore;
        model.localTreeStateAtom = (() => ({ magnifiedNodeId: "a-floating-pane" })) as unknown as typeof model.localTreeStateAtom;
        paneControlHandlers(model, "a-floating-pane").toggleMagnify();
        expect(restore).toHaveBeenCalledWith("a-floating-pane");
        expect(tabSwitchCover().phase).toBe("hidden");
    });

    it("two clicks before the frame make the change once and move the caret once", async () => {
        const model = createLayoutModel();
        const { a: nodeId } = twoPanes(model);
        await afterTheFrame();
        intentCall.mockClear();
        requestNodeFocus.mockClear();

        const handlers = paneControlHandlers(model, nodeId);
        handlers.toggleMagnify();
        handlers.toggleMagnify();
        expect(model.localTreeStateAtom().magnifiedNodeId).toBeUndefined(); // neither has made its change yet
        await afterTheFrame();
        // The second click replaced the first, so the pane is maximized once, not maximized and restored.
        expect(model.localTreeStateAtom().magnifiedNodeId).toBe(nodeId);
        expect(requestNodeFocus).toHaveBeenCalledTimes(1);
        expect(intentCall.mock.calls.length).toBeGreaterThanOrEqual(1);
        expect(isControlMarked(model, nodeId)).toBe(false);
    });

    it("a change that throws still takes the dim off, and does not stop the controls after it", async () => {
        const model = createLayoutModel();
        const { a: first, b: second } = twoPanes(model);
        await afterTheFrame();
        const warn = vi.spyOn(console, "warn").mockImplementation(() => {});
        const real = model.magnifyNodeToggle.bind(model);
        model.magnifyNodeToggle = () => {
            throw new Error("the layout refused");
        };
        paneControlHandlers(model, first).toggleMagnify();
        expect(isControlMarked(model, first)).toBe(true);
        await afterTheFrame();
        expect(isControlMarked(model, first)).toBe(false);
        expect(warn.mock.calls.some((c) => String(c[0]).includes("after-paint control step"))).toBe(true);

        model.magnifyNodeToggle = real;
        paneControlHandlers(model, second).toggleMagnify();
        await afterTheFrame();
        expect(model.localTreeStateAtom().magnifiedNodeId).toBe(second);
    });

    it("a ghost carries on from the opacity the dim has reached, not from the dim's elapsed time", () => {
        const model = createLayoutModel();
        const now = vi.spyOn(performance, "now");
        now.mockReturnValue(1000);
        expect(markedGhostCarryMs(model, "p", false)).toBe(0);
        beginControlMark(model, "p");
        const lostWhenDimmed = 1 - CONTROL_MARK_OPACITY;
        // Not yet dimmed at all: the ghost starts whole.
        expect(markedGhostCarryMs(model, "p", false)).toBe(0);
        // Part way (60 of the dim's 120 ms): half the opacity the dim loses, of the ghost's 160 ms.
        now.mockReturnValue(1060);
        expect(markedGhostCarryMs(model, "p", false)).toBeCloseTo(lostWhenDimmed * 0.5 * 160);
        // A change that waited far longer than the ghost's whole fade: still only the dim's loss, never a gone ghost.
        now.mockReturnValue(1000 + 5000);
        expect(markedGhostCarryMs(model, "p", false)).toBeCloseTo(lostWhenDimmed * 160);
        expect(markedGhostCarryMs(model, "p", false)).toBeLessThan(160);
        endControlMark(model, "p");
        expect(markedGhostCarryMs(model, "p", false)).toBe(0);
    });

    it("a pane that is not in the tree has no tile to dim: its change is made in the click", async () => {
        const model = createLayoutModel();
        twoPanes(model);
        await afterTheFrame();
        const toggle = vi.fn();
        model.magnifyNodeToggle = toggle;
        paneControlHandlers(model, "a-floating-pane").toggleMagnify();
        expect(toggle).toHaveBeenCalledWith("a-floating-pane");
        expect(isControlMarked(model, "a-floating-pane")).toBe(false);
        await afterTheFrame();
    });

    it("with 26 panes (past the glide's limit) every control still dims the pane in the click, and Shift+Minimize too", async () => {
        const model = createLayoutModel();
        const ids = Array.from({ length: 26 }, (_, i) => insertBlock(model, `many-${i}`));
        await afterTheFrame();
        const [chip, maximize, merge] = [ids[25], ids[24], ids[23]];

        const watch = watchLayoutReads();
        paneControlHandlers(model, chip).toggleMinimize({ chip: true });
        paneControlHandlers(model, maximize).toggleMagnify();
        paneControlHandlers(model, merge).toggleMinimize();
        watch.stop();

        expect([chip, maximize, merge].map((id) => isControlMarked(model, id))).toEqual([true, true, true]);
        expect(watch.reads.count).toBe(0);
        expect(findNode(model.treeState.rootNode, chip)?.minimized).toBeFalsy();
        await afterTheFrame();
        expect(findNode(model.treeState.rootNode, chip)?.minimized).toBe(true);
        expect([chip, maximize, merge].map((id) => isControlMarked(model, id))).toEqual([false, false, false]);
    });

    it("restoring a minimized pane makes its change in the click: its tile is not dimmed", async () => {
        const model = createLayoutModel();
        const { a: nodeId } = twoPanes(model);
        await afterTheFrame();
        paneControlHandlers(model, nodeId).toggleMinimize();
        await afterTheFrame();
        expect(findNode(model.treeState.rootNode, nodeId)?.minimized).toBe(true);

        paneControlHandlers(model, nodeId).toggleMinimize();
        expect(isControlMarked(model, nodeId)).toBe(false);
        expect(findNode(model.treeState.rootNode, nodeId)?.minimized).toBeFalsy();
        await afterTheFrame();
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
