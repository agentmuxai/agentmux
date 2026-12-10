// Copyright 2025, Command Line Inc.
// Copyright 2025-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { beforeEach, afterEach, describe, expect, it, vi } from "vitest";
import { createSignal } from "solid-js";
import { setChromeZoomSignal } from "@/app/store/chrome-zoom";
import { LayoutModel } from "@/layout/lib/layoutModel";
import { isInResizeHandleZone } from "@/layout/lib/layoutGeometry";
import { newLayoutNode } from "@/layout/lib/layoutNode";
import {
    FlexDirection,
    LayoutNode,
    LayoutTreeActionType,
    LayoutTreeInsertNodeAction,
    LayoutTreeSplitHorizontalAction,
    LayoutTreeSetPendingAction,
    LayoutTreeCommitPendingAction,
    LayoutTreeFocusNodeAction,
    LayoutTreeDeleteNodeAction,
} from "@/layout/lib/types";
import type { SignalAtom } from "@/util/util";

// Mock layoutState store keyed by oref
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

// Layout intents: recorded, answered with a version no mocked row reaches so
// the model keeps its own tree (layoutIntents.ts compares only with a row that
// includes its intents).
const intentCalls = vi.hoisted(() => [] as { command: string; data: any }[]);
vi.mock("@/app/store/rpc-util", () => ({
    TabRpcClient: {
        rpcCall: async (command: string, data: any) => {
            intentCalls.push({ command, data });
            return { applied: true, version: Number.MAX_SAFE_INTEGER };
        },
    },
}));

vi.mock("@/app/store/global", () => {
    return {
        MOS: {
            makeORef: (_otype: string, oid: string) => oid,
            getMuxObjectAtom: (oid: string) => {
                if (!layoutStateSignals.has(oid)) {
                    layoutStateSignals.set(oid, makeLayoutStateSignal(oid));
                }
                return layoutStateSignals.get(oid);
            },
            getObjectValue: (oref: string) => {
                const sig = layoutStateSignals.get(oref);
                return sig ? sig() : undefined;
            },
            setObjectValue: (value: any) => {
                const oref = `${value.otype}:${value.oid}`;
                const sig = layoutStateSignals.get(value.oid) ?? layoutStateSignals.get(oref);
                if (sig) sig._set(value);
            },
        },
        getSettingsKeyAtom: () => {
            const [get] = createSignal(0.75);
            return get;
        },
        globalStore: {
            get: (accessor: any) => (typeof accessor === "function" ? accessor() : undefined),
            set: (setter: any, value: any) => {
                if (setter && typeof setter._set === "function") setter._set(value);
                else if (typeof setter === "function") setter(value);
            },
        },
    };
});

// SPEC_PANE_SELECT_AUTOFOCUS_2026_09_22.md: `requestNodeFocus()` used to be
// a no-op, so InsertNode/FocusNode/MagnifyNodeToggle calling it here was
// inert. Now real, it reaches into `@/app/store/global`'s `atoms` (which
// this file's own minimal mock above deliberately doesn't provide — these
// tests exercise pure tree-mutation logic, not app-wide focus plumbing) via
// `getLayoutModelForStaticTab()`. Mocked out entirely rather than backfilled
// into the mock above, same reasoning as that mock's own narrow surface.
//
// `requestNodeFocus` is a capturing spy, not a plain no-op: ReAgent P0 on PR
// #3519 caught treeReducer calling the real requestNodeFocus() INLINE inside
// its switch statement, before localTreeStateAtom (and focusedNodeIdStack)
// ever committed — so it resolved to the PREVIOUSLY-focused node, stale by
// exactly one selection. This spy exists so a test below can assert what
// treeReducer's own state looks like AT THE MOMENT requestNodeFocus() fires,
// which a plain no-op (or a test that mocks getLayoutModelForStaticTab
// directly, bypassing treeReducer's real call-ordering entirely) cannot
// catch. `requestNodeFocusCaptureModel` is set by the test right before it
// triggers the action under test.
let requestNodeFocusCaptureModel: LayoutModel | null = null;
// SPEC_FOCUS_FOLLOWS_SELECTION_2026_10_08.md R1: the selection observer's calls.
const ensureSelectionFocusedCalls: { reason: string; model: unknown }[] = [];
const requestNodeFocusCaptures: { focusedNodeId: string | undefined; focusedNodeDataId: string | undefined }[] = [];
vi.mock("@/app/store/focusManager", () => ({
    focusManager: {
        requestNodeFocus: () => {
            requestNodeFocusCaptures.push({
                focusedNodeId: requestNodeFocusCaptureModel?.focusedNodeId,
                focusedNodeDataId: requestNodeFocusCaptureModel?.focusedNode()?.id,
            });
        },
        refocusNode: () => {},
        ensureSelectionFocused: (reason: string, model: unknown) => ensureSelectionFocusedCalls.push({ reason, model }),
        claimFocusOnMount: () => {},
    },
}));

/** `measureContainer`: keep the model's own `getBoundingRect`, which measures the container given here. */
function createLayoutModel(measureContainer?: () => { top: number; left: number; width: number; height: number }): LayoutModel {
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
    if (measureContainer) {
        model.displayContainerRef.current = { getBoundingClientRect: measureContainer } as any;
        return model;
    }
    model.getBoundingRect = () => ({
        top: 0,
        left: 0,
        width: 800,
        height: 600,
    });
    model.displayContainerRef.current = {
        getBoundingClientRect: () => ({
            top: 0,
            left: 0,
            width: 800,
            height: 600,
        }),
    } as any;
    return model;
}

describe("LayoutModel", () => {
    beforeEach(() => {
        layoutStateSignals.clear();
        vi.useFakeTimers();
        requestNodeFocusCaptureModel = null;
        requestNodeFocusCaptures.length = 0;
        ensureSelectionFocusedCalls.length = 0;
    });

    afterEach(() => {
        vi.useRealTimers();
    });

    // ReAgent P0 on PR #3519 (SPEC_PANE_SELECT_AUTOFOCUS_2026_09_22.md):
    // treeReducer's FocusNode case used to call focusManager.requestNodeFocus()
    // BEFORE this function's own state commit further down (localTreeStateAtom
    // ._set() and the focusedNodeIdStack sync). Since requestNodeFocus() ->
    // refocusNode() resolves "the focused node" via a memo keyed off
    // localTreeStateAtom(), and focusNode()'s own no-op guard reads
    // focusedNodeIdStack, calling it mid-switch meant both read the
    // PREVIOUSLY-focused node — every pane selection would have re-focused
    // the OLD pane, not the one just clicked/navigated to.
    it("only calls requestNodeFocus() AFTER the newly-focused node is visible in committed state", () => {
        const model = createLayoutModel();
        const first = newLayoutNode(undefined, undefined, undefined, { blockId: "left" });
        model.treeReducer({
            type: LayoutTreeActionType.InsertNode,
            node: first,
            magnified: false,
            focused: true,
        } as LayoutTreeInsertNodeAction);

        const second = newLayoutNode(undefined, undefined, undefined, { blockId: "right" });
        model.treeReducer(
            {
                type: LayoutTreeActionType.SplitHorizontal,
                targetNodeId: model.treeState.rootNode!.id,
                newNode: second,
                position: "after",
                focused: false,
            } as LayoutTreeSplitHorizontalAction,
            false
        );
        vi.advanceTimersByTime(20);

        // Sanity: `first` is still focused, `second` exists but isn't.
        expect(model.treeState.focusedNodeId).toBe(first.id);
        requestNodeFocusCaptures.length = 0;

        // Now select `second` — the interaction this whole PR is about
        // (click, arrow-key nav, Cmd+1..9 all funnel through this same
        // FocusNode action).
        requestNodeFocusCaptureModel = model;
        model.treeReducer({
            type: LayoutTreeActionType.FocusNode,
            nodeId: second.id,
        } as LayoutTreeFocusNodeAction);

        expect(requestNodeFocusCaptures).toHaveLength(1);
        // Both reads happened at the moment requestNodeFocus() fired — if
        // either still names `first`, the fix regressed.
        expect(requestNodeFocusCaptures[0].focusedNodeId).toBe(second.id);
        expect(requestNodeFocusCaptures[0].focusedNodeDataId).toBe(second.id);
    });

    // SPEC_EDITOR_REUSE_RESTORES_MINIMIZED_PANE_2026_09_30.md: an agent's
    // file-open un-magnifies a pane hiding the Editor, but must not take the
    // user's focus. A plain MagnifyNodeToggle always requests it.
    it("magnifyNodeToggle(id, true, false) commits and sends the un-magnify without requesting focus", async () => {
        const model = createLayoutModel();
        const first = newLayoutNode(undefined, undefined, undefined, { blockId: "left" });
        model.treeReducer({
            type: LayoutTreeActionType.InsertNode,
            node: first,
            magnified: false,
            focused: true,
        } as LayoutTreeInsertNodeAction);
        const second = newLayoutNode(undefined, undefined, undefined, { blockId: "right" });
        model.treeReducer(
            {
                type: LayoutTreeActionType.SplitHorizontal,
                targetNodeId: model.treeState.rootNode!.id,
                newNode: second,
                position: "after",
                focused: false,
            } as LayoutTreeSplitHorizontalAction,
            false
        );
        model.magnifyNodeToggle(second.id);
        expect(model.magnifiedNodeId).toBe(second.id);
        expect(requestNodeFocusCaptures.length).toBeGreaterThan(0); // the default still focuses

        requestNodeFocusCaptures.length = 0;
        intentCalls.length = 0;
        model.magnifyNodeToggle(second.id, true, false);

        expect(model.magnifiedNodeId).toBeUndefined();
        expect(model.localTreeStateAtom().magnifiedNodeId).toBeUndefined();
        await vi.waitFor(() => expect(intentCalls.some((c) => c.data.intent.type === "view")).toBe(true));
        const view = intentCalls.find((c) => c.data.intent.type === "view")!;
        expect(view.command).toBe("layout.applyIntent");
        expect(view.data.magnified_node_id).toBe("");
        expect(requestNodeFocusCaptures).toHaveLength(0);
    });

    // Task #49800: a magnify toggle must not republish the tree's geometry. The republished additionalProps rewrite
    // every tile's style, and the layout read that moves the maximized leaf then lays out every pane behind it (15 → 76
    // ms measured), which made maximizing slower than with `display: none`. The geometry does not change on a magnify.
    it("a magnify toggle leaves the published geometry alone", () => {
        const model = createLayoutModel();
        const first = newLayoutNode(undefined, undefined, undefined, { blockId: "left" });
        model.treeReducer({
            type: LayoutTreeActionType.InsertNode,
            node: first,
            magnified: false,
            focused: true,
        } as LayoutTreeInsertNodeAction);
        const second = newLayoutNode(undefined, undefined, undefined, { blockId: "right" });
        model.treeReducer(
            {
                type: LayoutTreeActionType.SplitHorizontal,
                targetNodeId: model.treeState.rootNode!.id,
                newNode: second,
                position: "after",
                focused: false,
            } as LayoutTreeSplitHorizontalAction,
            false
        );
        model.updateTree();
        const published = model.getter(model.additionalProps);

        model.magnifyNodeToggle(second.id);
        expect(model.magnifiedNodeId).toBe(second.id);
        // Same object: no tile's style was rewritten for the maximize.
        expect(model.getter(model.additionalProps)).toBe(published);

        // A real tree change still publishes a fresh geometry.
        model.updateTree();
        expect(model.getter(model.additionalProps)).not.toBe(published);
    });

    it("a restore after a maximize publishes the last-magnified z-index for the restored tile alone", () => {
        const model = createLayoutModel();
        const first = newLayoutNode(undefined, undefined, undefined, { blockId: "left" });
        model.treeReducer({
            type: LayoutTreeActionType.InsertNode,
            node: first,
            magnified: false,
            focused: true,
        } as LayoutTreeInsertNodeAction);
        const second = newLayoutNode(undefined, undefined, undefined, { blockId: "right" });
        model.treeReducer(
            {
                type: LayoutTreeActionType.SplitHorizontal,
                targetNodeId: model.treeState.rootNode!.id,
                newNode: second,
                position: "after",
                focused: false,
            } as LayoutTreeSplitHorizontalAction,
            false
        );
        model.updateTree();
        model.magnifyNodeToggle(second.id);
        const maximizedProps = model.getter(model.additionalProps);

        model.magnifyNodeToggle(second.id);
        const restoredProps = model.getter(model.additionalProps);
        // The restored tile sits above the others while it comes back from the overlay...
        expect(restoredProps[second.id].transform.zIndex).toBe("var(--z-layout-last-magnified)");
        // ...and only its props were replaced: no other tile's style is rewritten for the restore.
        expect(restoredProps[first.id]).toBe(maximizedProps[first.id]);

        // A later maximize moves the marker off it; the stale z-index is cleared.
        model.magnifyNodeToggle(first.id);
        expect(model.getter(model.additionalProps)[second.id].transform.zIndex).toBeUndefined();
    });

    it("a floating pane follows the magnified size across a magnify toggle", () => {
        const model = createLayoutModel();
        model.magnifiedNodeSizeAtom = () => 0.8;
        const first = newLayoutNode(undefined, undefined, undefined, { blockId: "left" });
        model.treeReducer({
            type: LayoutTreeActionType.InsertNode,
            node: first,
            magnified: false,
            focused: true,
        } as LayoutTreeInsertNodeAction);
        const second = newLayoutNode(undefined, undefined, undefined, { blockId: "right" });
        model.treeReducer(
            {
                type: LayoutTreeActionType.SplitHorizontal,
                targetNodeId: model.treeState.rootNode!.id,
                newNode: second,
                position: "after",
                focused: false,
            } as LayoutTreeSplitHorizontalAction,
            false
        );
        model.updateTree();

        model.newEphemeralNode("float");
        const ephemeral = model.ephemeralNode();
        const floatingWidth = () => model.getter(model.additionalProps)[ephemeral.id]?.transform.width;
        const size = 0.8;
        expect(floatingWidth()).toBe(`${Math.ceil(800 * size)}px`); // 0.8 of the 800 px container

        model.magnifyNodeToggle(second.id);
        expect(model.magnifiedNodeId).toBe(second.id);
        expect(floatingWidth()).toBe(`${Math.ceil(800 * (size * size))}px`); // 0.8 × 0.8: the floating pane shrinks with it

        model.magnifyNodeToggle(second.id);
        expect(model.magnifiedNodeId).toBeUndefined();
        expect(floatingWidth()).toBe(`${Math.ceil(800 * size)}px`);
    });

    it("a magnify toggle on the tab's only pane does nothing (the reducer refuses the root pane)", () => {
        const model = createLayoutModel();
        const only = newLayoutNode(undefined, undefined, undefined, { blockId: "solo" });
        model.treeReducer({
            type: LayoutTreeActionType.InsertNode,
            node: only,
            magnified: false,
            focused: true,
        } as LayoutTreeInsertNodeAction);
        model.updateTree();
        model.magnifyNodeToggle(only.id);
        expect(model.magnifiedNodeId).toBeUndefined();
        expect(model.localTreeStateAtom().magnifiedNodeId).toBeUndefined();
    });

    it("minimizeNodeToggle on the maximized pane ends the maximize and minimizes it in one intent", async () => {
        const model = createLayoutModel();
        const first = newLayoutNode(undefined, undefined, undefined, { blockId: "left" });
        model.treeReducer({
            type: LayoutTreeActionType.InsertNode,
            node: first,
            magnified: false,
            focused: true,
        } as LayoutTreeInsertNodeAction);
        const second = newLayoutNode(undefined, undefined, undefined, { blockId: "right" });
        model.treeReducer(
            {
                type: LayoutTreeActionType.SplitHorizontal,
                targetNodeId: model.treeState.rootNode!.id,
                newNode: second,
                position: "after",
                focused: false,
            } as LayoutTreeSplitHorizontalAction,
            false
        );
        model.updateTree();
        model.magnifyNodeToggle(second.id);
        expect(model.magnifiedNodeId).toBe(second.id);
        const sizesBefore = JSON.stringify(model.treeState.rootNode!.children!.map((c) => c.size));

        requestNodeFocusCaptures.length = 0;
        intentCalls.length = 0;
        model.minimizeNodeToggle(second.id);

        expect(model.magnifiedNodeId).toBeUndefined();
        expect(model.treeState.magnifiedNodeId).toBeUndefined();
        expect(model.localTreeStateAtom().magnifiedNodeId).toBeUndefined();
        expect(model.minimizedNodeIds().has(second.id)).toBe(true);
        await vi.waitFor(() => expect(intentCalls.map((c) => c.data.intent.type)).toContain("minimize"));
        const sent = intentCalls.find((c) => c.data.intent.type === "minimize")!;
        expect(sent.data.intent.nodeId).toBe(second.id);
        expect(sent.data.magnified_node_id).toBe("");
        expect(requestNodeFocusCaptures).toHaveLength(0);
        expect(JSON.stringify(model.treeState.rootNode!.children!.map((c) => c.size))).toBe(sizesBefore);

        // Restore goes back to the tile, not to maximized.
        model.minimizeNodeToggle(second.id);
        expect(model.minimizedNodeIds().has(second.id)).toBe(false);
        expect(model.magnifiedNodeId).toBeUndefined();
    });

    // A minimized chip that is then maximized is both. The header's Minimize
    // (collapseMaximizedNode) puts it back as a chip; minimizeNodeToggle, which
    // showBlockInPane calls to make a pane visible, still restores it.
    it("collapseMaximizedNode keeps a minimized-and-maximized pane a chip; minimizeNodeToggle restores it", () => {
        const model = createLayoutModel();
        const first = newLayoutNode(undefined, undefined, undefined, { blockId: "left" });
        model.treeReducer({
            type: LayoutTreeActionType.InsertNode,
            node: first,
            magnified: false,
            focused: true,
        } as LayoutTreeInsertNodeAction);
        const second = newLayoutNode(undefined, undefined, undefined, { blockId: "right" });
        model.treeReducer(
            {
                type: LayoutTreeActionType.SplitHorizontal,
                targetNodeId: model.treeState.rootNode!.id,
                newNode: second,
                position: "after",
                focused: false,
            } as LayoutTreeSplitHorizontalAction,
            false
        );
        model.updateTree();
        model.minimizeNodeToggle(second.id);
        model.magnifyNodeToggle(second.id);
        expect(model.minimizedNodeIds().has(second.id)).toBe(true);
        expect(model.magnifiedNodeId).toBe(second.id);

        model.collapseMaximizedNode(second.id);
        expect(model.magnifiedNodeId).toBeUndefined();
        expect(model.minimizedNodeIds().has(second.id)).toBe(true);

        model.magnifyNodeToggle(second.id);
        model.minimizeNodeToggle(second.id); // the programmatic toggle: a restore
        expect(model.minimizedNodeIds().has(second.id)).toBe(false);
        expect(model.magnifiedNodeId).toBe(second.id);
    });

    // The maximize button's Restore on a chip that was maximized: back to the tile, expanded, not to a chip.
    it("restoreMaximizedNode shows a minimized-and-maximized pane expanded in its tile", () => {
        const model = createLayoutModel();
        const first = newLayoutNode(undefined, undefined, undefined, { blockId: "left" });
        model.treeReducer({ type: LayoutTreeActionType.InsertNode, node: first, magnified: false, focused: true } as LayoutTreeInsertNodeAction);
        const second = newLayoutNode(undefined, undefined, undefined, { blockId: "right" });
        model.treeReducer(
            {
                type: LayoutTreeActionType.SplitHorizontal,
                targetNodeId: model.treeState.rootNode!.id,
                newNode: second,
                position: "after",
                focused: false,
            } as LayoutTreeSplitHorizontalAction,
            false
        );
        model.updateTree();
        model.minimizeNodeToggle(second.id);
        model.magnifyNodeToggle(second.id);
        expect(model.minimizedNodeIds().has(second.id)).toBe(true);
        expect(model.magnifiedNodeId).toBe(second.id);

        model.restoreMaximizedNode(second.id);
        expect(model.magnifiedNodeId).toBeUndefined();
        expect(model.minimizedNodeIds().has(second.id)).toBe(false);
    });

    // SPEC_FOCUS_FOLLOWS_SELECTION_2026_10_08.md R1: closing the selected pane
    // moves the selection to a neighbour without any FocusNode action, so no
    // requestNodeFocus(); the model's own selection observer hands the caret on.
    it("asks for the caret on the next frame when closing the selected pane moves the selection", () => {
        const model = createLayoutModel();
        const first = newLayoutNode(undefined, undefined, undefined, { blockId: "left" });
        model.treeReducer({
            type: LayoutTreeActionType.InsertNode,
            node: first,
            magnified: false,
            focused: true,
        } as LayoutTreeInsertNodeAction);
        const second = newLayoutNode(undefined, undefined, undefined, { blockId: "right" });
        model.treeReducer(
            {
                type: LayoutTreeActionType.SplitHorizontal,
                targetNodeId: model.treeState.rootNode!.id,
                newNode: second,
                position: "after",
                focused: false,
            } as LayoutTreeSplitHorizontalAction,
            false
        );
        vi.advanceTimersByTime(20);
        ensureSelectionFocusedCalls.length = 0;

        model.treeReducer({ type: LayoutTreeActionType.DeleteNode, nodeId: first.id } as LayoutTreeDeleteNodeAction);
        expect(model.focusedNode()?.data?.blockId).toBe("right");
        expect(ensureSelectionFocusedCalls).toHaveLength(0); // not inline: the DOM hasn't updated yet

        vi.advanceTimersByTime(20);
        expect(ensureSelectionFocusedCalls).toEqual([{ reason: "selection", model }]);

        // A change that leaves the selection where it is asks for nothing.
        ensureSelectionFocusedCalls.length = 0;
        model.treeReducer({ type: LayoutTreeActionType.FocusNode, nodeId: second.id } as LayoutTreeFocusNodeAction);
        vi.advanceTimersByTime(20);
        expect(ensureSelectionFocusedCalls).toHaveLength(0);
    });

    it("creates a root node and focuses it when inserting the first block", () => {
        const model = createLayoutModel();
        const node = newLayoutNode(undefined, undefined, undefined, { blockId: "block-1" });

        model.treeReducer({
            type: LayoutTreeActionType.InsertNode,
            node,
            magnified: false,
            focused: true,
        } as LayoutTreeInsertNodeAction);

        expect(model.treeState.rootNode?.data?.blockId).toBe("block-1");
        expect(model.treeState.focusedNodeId).toBe(node.id);
        expect(model.treeState.rootNode?.children).toBeUndefined();
    });

    it("splits an existing node horizontally and focuses the new block", () => {
        const model = createLayoutModel();
        const first = newLayoutNode(undefined, undefined, undefined, { blockId: "left" });
        model.treeReducer({
            type: LayoutTreeActionType.InsertNode,
            node: first,
            magnified: false,
            focused: true,
        } as LayoutTreeInsertNodeAction);

        const second = newLayoutNode(undefined, undefined, undefined, { blockId: "right" });
        model.treeReducer(
            {
                type: LayoutTreeActionType.SplitHorizontal,
                targetNodeId: model.treeState.rootNode!.id,
                newNode: second,
                position: "after",
                focused: true,
            } as LayoutTreeSplitHorizontalAction,
            false,
        );

        const root = model.treeState.rootNode!;
        expect(root.flexDirection).toBe(FlexDirection.Row);
        expect(root.children).toHaveLength(2);
        expect(root.children![0].data?.blockId).toBe("left");
        expect(root.children![1].data?.blockId).toBe("right");
        expect(model.treeState.focusedNodeId).toBe(second.id);
    });

    it("commits pending insert actions through the pending action queue", () => {
        const model = createLayoutModel();
        const first = newLayoutNode(undefined, undefined, undefined, { blockId: "primary" });
        model.treeReducer({
            type: LayoutTreeActionType.InsertNode,
            node: first,
            magnified: false,
            focused: true,
        } as LayoutTreeInsertNodeAction);

        const pending = newLayoutNode(undefined, undefined, undefined, { blockId: "secondary" });
        model.treeReducer(
            {
                type: LayoutTreeActionType.SetPendingAction,
                action: {
                    type: LayoutTreeActionType.InsertNode,
                    node: pending,
                    magnified: false,
                    focused: true,
                } as LayoutTreeInsertNodeAction,
            } as LayoutTreeSetPendingAction,
            false,
        );

        model.treeReducer({ type: LayoutTreeActionType.CommitPendingAction } as LayoutTreeCommitPendingAction, false);

        // Advance timers to allow throttled signal to update
        vi.advanceTimersByTime(20);

        const root = model.treeState.rootNode!;
        const leafBlocks = root.children
            ? root.children.map((child) => child.data?.blockId)
            : [root.data?.blockId];
        expect(leafBlocks).toContain("primary");
        expect(leafBlocks).toContain("secondary");

        // After commit, the pending action should be cleared
        const pendingAction = model.pendingTreeAction.throttledValueAtom();
        expect(pendingAction).toBeUndefined();
    });

    // Regression / feature restoration: the exact user-reported repro
    // (docs/retro/retro-minimize-display-mode-lost-slip-requirement-2026-07-17.md)
    // — minimize cpu then swarm in the default agent/cpu/swarm layout. Per
    // SPEC_PANE_MINIMIZE_COLUMN_DISSOLVE_2026_06_27.md, right_col (now fully
    // minimized) must dock its stacked headers onto agent — not render as a
    // separate narrow column beside it — with agent's content area shrinking
    // to make room and absorbing right_col's freed width.
    it("docks a fully-minimized column's header stack onto its Row sibling instead of a separate slot", () => {
        const model = createLayoutModel();
        const agent = newLayoutNode(FlexDirection.Column, 5, undefined, { blockId: "agent" });
        const cpu = newLayoutNode(FlexDirection.Row, 2, undefined, { blockId: "cpu" });
        const swarm = newLayoutNode(FlexDirection.Row, 8, undefined, { blockId: "swarm" });
        const rightCol = newLayoutNode(FlexDirection.Column, 5, [cpu, swarm]);
        const root = newLayoutNode(FlexDirection.Row, 10, [agent, rightCol]);
        model.treeState.rootNode = root;

        model.updateTree();
        const beforeProps = model.additionalProps();
        expect(beforeProps[rightCol.id].rect.width).toBeGreaterThan(0);
        expect(beforeProps[agent.id].rect.width).toBeGreaterThan(0);

        cpu.minimized = true;
        model.updateTree();
        swarm.minimized = true;
        model.updateTree();

        const gap = model.gapSizePx();
        const headerH = 33; // HeaderHeightPx
        const props = model.additionalProps();

        // agent's own slot absorbed ALL of rightCol's freed width — the
        // reported bug (a separate ~180px-wide narrow strip next to agent)
        // must not exist: agent's rect now spans the full row width.
        expect(props[agent.id].rect.width).toBeCloseTo(800, 0);

        // agent's content area shrank + shifted down to leave room for the
        // 2-chip stack docked above it (cpu, then swarm).
        const dockedHeight = 2 * (headerH + gap);
        expect(props[agent.id].rect.top).toBeCloseTo(dockedHeight, 0);
        expect(props[agent.id].rect.height).toBeCloseTo(600 - dockedHeight, 0);

        // rightCol itself renders as the chip-stack overlay, pinned to the
        // TOP of agent's original slot — same width as agent, not its own
        // separate narrow column.
        expect(props[rightCol.id].rect.top).toBeCloseTo(0, 0);
        expect(props[rightCol.id].rect.width).toBeCloseTo(800, 0);
        expect(props[rightCol.id].rect.height).toBeCloseTo(dockedHeight, 0);

        // The two chips inside rightCol's (now correctly clamped) box stack
        // with zero dead space between or below them.
        expect(props[cpu.id].rect.top).toBeCloseTo(0, 0);
        expect(props[cpu.id].rect.height).toBeCloseTo(headerH + gap, 0);
        expect(props[swarm.id].rect.top).toBeCloseTo(headerH + gap, 0);
        expect(props[swarm.id].rect.height).toBeCloseTo(headerH + gap, 0);

        // No resize handle survives between agent and the now-docked rightCol.
        expect(props[root.id].resizeHandles).toHaveLength(0);
    });

    // REPORT_MINIMIZED_PANE_CHROME_ZOOM_DESYNC_2026_10_10.md: the header is
    // drawn at 33px × chrome zoom, so updateTree must size chips from the
    // live chrome zoom — docked (Row) and stacked (Column) alike.
    it("sizes minimized chips from the current chrome zoom", () => {
        const model = createLayoutModel();
        const gap = model.gapSizePx();
        const headerH = 33; // HeaderHeightPx
        try {
            for (const zoom of [0.5, 2]) {
                setChromeZoomSignal(zoom);

                // Column: the minimized pane's slot is one zoomed header.
                const top = newLayoutNode(FlexDirection.Row, 5, undefined, { blockId: "top" });
                const bottom = newLayoutNode(FlexDirection.Row, 5, undefined, { blockId: "bottom" });
                top.minimized = true;
                model.treeState.rootNode = newLayoutNode(FlexDirection.Column, 10, [top, bottom]);
                model.updateTree();
                let props = model.additionalProps();
                expect(props[top.id].rect.height).toBeCloseTo(headerH * zoom + gap, 3);
                expect(props[bottom.id].rect.top).toBeCloseTo(headerH * zoom + gap, 3);

                // Row: the minimized pane docks as a zoomed-header chip.
                const left = newLayoutNode(FlexDirection.Column, 5, undefined, { blockId: "left" });
                const right = newLayoutNode(FlexDirection.Column, 5, undefined, { blockId: "right" });
                left.minimized = true;
                model.treeState.rootNode = newLayoutNode(FlexDirection.Row, 10, [left, right]);
                model.updateTree();
                props = model.additionalProps();
                expect(props[left.id].rect.height).toBeCloseTo(headerH * zoom + gap, 3);
                expect(props[right.id].rect.top).toBeCloseTo(headerH * zoom + gap, 3);
            }
        } finally {
            setChromeZoomSignal(1);
        }
    });

    // Regression (reagent P1, PR #2211): when several minimized panes
    // converge on one small anchor, their combined stacked chip height can
    // exceed the anchor's available cross-axis space. Each chip must scale
    // down proportionally (mirroring computeMainAxisAllocation's `scale`
    // factor for its analogous fixed-chip path) so the stack stays within
    // the target's (and therefore the row's) bounds instead of overflowing
    // past it.
    it("scales down chip heights proportionally when a slip group's total height exceeds the target's space", () => {
        const model = createLayoutModel();
        model.getBoundingRect = () => ({ top: 0, left: 0, width: 800, height: 200 });
        model.displayContainerRef.current = {
            getBoundingClientRect: () => ({ top: 0, left: 0, width: 800, height: 200 }),
        } as any;

        // 6 minimized leaves stacked onto 1 anchor: 6 * (33 + gap) comfortably
        // exceeds the 200px container height available to dock into.
        const minimizedLeaves = Array.from({ length: 6 }, (_, i) => {
            const n = newLayoutNode(FlexDirection.Row, 5, undefined, { blockId: `min${i}` });
            n.minimized = true;
            return n;
        });
        const anchor = newLayoutNode(FlexDirection.Row, 5, undefined, { blockId: "anchor" });
        const root = newLayoutNode(FlexDirection.Row, 10, [anchor, ...minimizedLeaves]);
        model.treeState.rootNode = root;
        model.updateTree();

        const gap = model.gapSizePx();
        const headerH = 33;
        const rawTotal = 6 * (headerH + gap);
        const props = model.additionalProps();

        // The chip stack must not exceed the anchor's original slot height.
        const lastChip = props[minimizedLeaves[5].id].rect;
        expect(lastChip.top + lastChip.height).toBeLessThanOrEqual(200 + 0.01);

        // Each individual chip shrank by the same scale factor — combined
        // height of all 6 (scaled) chips fills but does not exceed 200px,
        // and is strictly less than the raw (unscaled) total would have been.
        const totalScaledHeight = minimizedLeaves.reduce((s, c) => s + props[c.id].rect.height, 0);
        expect(totalScaledHeight).toBeCloseTo(200, 0);
        expect(totalScaledHeight).toBeLessThan(rawTotal);

        // The anchor's own content area is fully consumed (0 height left) —
        // the whole container is chips when they overflow this badly.
        expect(props[anchor.id].rect.height).toBeCloseTo(0, 0);
    });

    // End-to-end regression for ANALYSIS_PANE_MINIMIZE_ROW_BRANCH_DISTORTIONS
    // _2026_08_30 §3, through the REAL updateTree rather than a reimplementation
    // of Phase C's pairing rule (layoutMinimize.test.ts mirrors that rule for
    // the enumeration cases; this one proves the shipped path agrees with it).
    it("emits one resize handle SPANNING a slipped minimized pane, flanking the two expanded panes", () => {
        const model = createLayoutModel();
        const mk = (id: string, min = false) => {
            const n = newLayoutNode(FlexDirection.Row, 10, undefined, { blockId: id });
            if (min) n.minimized = true;
            return n;
        };
        const A = mk("A"), B = mk("B", true), C = mk("C");
        const root = newLayoutNode(FlexDirection.Row, 10, [A, B, C]);
        model.treeState.rootNode = root;
        model.updateTree();

        const props = model.additionalProps();
        const handles = props[root.id]?.resizeHandles ?? [];

        // Was ZERO before this fix: Phase C skipped both A|B and B|C because
        // B is minimized, leaving A and C rendered flush with nothing to drag.
        expect(handles).toHaveLength(1);

        // And it must flank A and C — not A and B. `afterIndex` is 2, so it is
        // NOT parentIndex + 1; onResizeMove reads it rather than assuming.
        expect(handles[0].parentIndex).toBe(0);
        expect(handles[0].afterIndex).toBe(2);

        // A and C really are flush — that adjacency is what makes a spanning
        // handle correct rather than a hack.
        const aRect = props[A.id].rect;
        expect(props[C.id].rect.left).toBeCloseTo(aRect.left + aRect.width, 0);

        // Note B's rect is NOT zero-width here even though its main-axis
        // ALLOCATION is: Phase A gives a slip child 0px, then Phase B replaces
        // that rect with the docked chip, which takes the host's geometry. So
        // B's rect sits on top of C, which is exactly what "docked onto C"
        // means — asserting width 0 here would be asserting the pre-Phase-B
        // intermediate, not what renders.
        expect(props[B.id].rect.left).toBeCloseTo(props[C.id].rect.left, 0);
    });

    // codex P2 on PR #2855: the spanning handle must cover only the edge the
    // two flanking panes ACTUALLY share. Phase B pushes the slip host's top
    // down to make room for the docked chip, so deriving the span from the
    // before-pane alone put the handle alongside the chip.
    it("the spanning handle covers only the flanking panes' shared edge, not the chip beside it", () => {
        const model = createLayoutModel();
        const mk = (id: string, min = false) => {
            const n = newLayoutNode(FlexDirection.Row, 10, undefined, { blockId: id });
            if (min) n.minimized = true;
            return n;
        };
        const A = mk("A"), B = mk("B", true), C = mk("C");
        const root = newLayoutNode(FlexDirection.Row, 10, [A, B, C]);
        model.treeState.rootNode = root;
        model.updateTree();

        const props = model.additionalProps();
        const handle = (props[root.id]?.resizeHandles ?? [])[0];
        const aRect = props[A.id].rect;
        const cRect = props[C.id].rect;

        // C really was pushed down by the docked chip — otherwise this test
        // proves nothing.
        expect(cRect.top).toBeGreaterThan(aRect.top);

        // The handle starts at the shared edge (C's top), NOT at A's top.
        expect(handle.perpMinPx).toBeCloseTo(cRect.top, 0);
        expect(handle.perpMinPx).toBeGreaterThan(aRect.top);
        // ...and ends where the shorter of the two ends.
        expect(handle.perpMaxPx).toBeCloseTo(Math.min(aRect.top + aRect.height, cRect.top + cRect.height), 0);
    });

    it("two ordinary siblings are unaffected — the intersection equals the full shared span", () => {
        const model = createLayoutModel();
        const mk = (id: string) => newLayoutNode(FlexDirection.Row, 10, undefined, { blockId: id });
        const A = mk("A"), B = mk("B");
        const root = newLayoutNode(FlexDirection.Row, 10, [A, B]);
        model.treeState.rootNode = root;
        model.updateTree();
        const props = model.additionalProps();
        const handle = (props[root.id]?.resizeHandles ?? [])[0];
        const aRect = props[A.id].rect;
        expect(handle.perpMinPx).toBeCloseTo(aRect.top, 0);
        expect(handle.perpMaxPx).toBeCloseTo(aRect.top + aRect.height, 0);
    });

    // End-to-end regression for the exact user-reported corruption
    // (2026-07-18): a blind InsertNode (e.g. a new pane created via the "+"
    // button or an agent creating a terminal) whose heuristic target
    // resolves onto a minimized leaf must not promote that leaf into a
    // branch — the promotion left `minimized` stranded on the branch
    // (violating the doctor's I2) while the id-inheriting intermediate
    // child silently lost it, and the separately-tracked minimizedNodeIds
    // set kept the stale id — so an EXPANDED pane showed a Restore button.
    it("InsertNode never promotes a minimized leaf, and minimizedNodeIds cannot desync from the tree", () => {
        const model = createLayoutModel();
        // Root must be AT capacity (5 children, DEFAULT_MAX_CHILDREN=5) so it
        // is excluded as an insert candidate itself — otherwise root always
        // wins regardless of any leaf's minimize state and this test would
        // pass trivially without ever exercising the corrupted path. With 5
        // same-depth leaf candidates tied on score, the heuristic's (stable)
        // sort picks whichever was visited first — reverse child order means
        // the LAST array element wins the tie; put the minimized leaf there
        // so, absent the fix, it's exactly what would get promoted.
        const leaves = ["a", "b", "c", "d", "minimized"].map((id) =>
            newLayoutNode(FlexDirection.Column, 5, undefined, { blockId: id })
        );
        const minimized = leaves[4];
        minimized.minimized = true;
        const root = newLayoutNode(FlexDirection.Row, 10, leaves);
        model.treeState.rootNode = root;
        model.updateTree();
        expect(model.additionalProps()).toHaveProperty(minimized.id);

        const newBlock = newLayoutNode(undefined, undefined, undefined, { blockId: "new" });
        model.treeReducer({
            type: LayoutTreeActionType.InsertNode,
            node: newBlock,
            magnified: false,
            focused: false,
        } as LayoutTreeInsertNodeAction);

        // The minimized leaf must still be a LEAF, still minimized, still
        // exactly where it was — untouched by the insert.
        const stillMinimized = model.treeState.rootNode!.children!.find((c) => c.data?.blockId === "minimized");
        expect(stillMinimized).toBeDefined();
        expect(stillMinimized!.children).toBeUndefined();
        expect(stillMinimized!.minimized).toBe(true);

        // No node anywhere in the tree is a branch carrying `minimized` (the
        // exact corruption) — walk the whole tree and check.
        function walk(node: LayoutNode | undefined, assertNotCorrupted: (n: LayoutNode) => void) {
            if (!node) return;
            assertNotCorrupted(node);
            node.children?.forEach((c) => walk(c, assertNotCorrupted));
        }
        walk(model.treeState.rootNode, (n) => {
            if (n.children?.length) expect(n.minimized).toBeUndefined();
        });

        // minimizedNodeIds (derived fresh by updateTree, which treeReducer
        // just triggered) exactly matches reality: the minimized leaf and
        // nothing else.
        expect(model.minimizedNodeIds()).toEqual(new Set([stillMinimized!.id]));
    });
});

// SPEC_RESIZE_THROUGH_COLLAPSED_PANES_2026_10_03.md: every edge of a run of
// collapsed panes between two expanded panes in a column is a handle for
// those two panes. Through the REAL updateTree.
describe("resize through collapsed panes", () => {
    const leaf = (id: string, min = false) => {
        const n = newLayoutNode(FlexDirection.Column, 10, undefined, { blockId: id });
        if (min) n.minimized = true;
        return n;
    };
    const handlesOf = (model: LayoutModel, nodeId: string) =>
        [...(model.additionalProps()[nodeId]?.resizeHandles ?? [])].sort((a, b) => a.centerPx - b.centerPx);

    it("one collapsed pane in a column: both its edges resize the panes above and below (was none)", () => {
        const model = createLayoutModel();
        const A = leaf("A"), B = leaf("B", true), C = leaf("C");
        const root = newLayoutNode(FlexDirection.Column, 10, [A, B, C]);
        model.treeState.rootNode = root;
        model.updateTree();

        const props = model.additionalProps();
        const handles = handlesOf(model, root.id);
        expect(handles).toHaveLength(2);
        for (const h of handles) {
            expect(h.parentIndex).toBe(0); // A
            expect(h.afterIndex).toBe(2); // C, never the collapsed B
        }
        expect(new Set(handles.map((h) => h.id)).size).toBe(2);
        const a = props[A.id].rect, b = props[B.id].rect, c = props[C.id].rect;
        expect(handles[0].centerPx).toBeCloseTo(a.top + a.height, 3);
        expect(handles[1].centerPx).toBeCloseTo(b.top + b.height, 3);
        expect(handles[1].centerPx).toBeCloseTo(c.top, 3);
    });

    it("three collapsed panes: four handles, one per edge, all on the same expanded pair", () => {
        const model = createLayoutModel();
        const A = leaf("A"), E = leaf("E");
        const chips = [leaf("B", true), leaf("C", true), leaf("D", true)];
        const root = newLayoutNode(FlexDirection.Column, 10, [A, ...chips, E]);
        model.treeState.rootNode = root;
        model.updateTree();

        const props = model.additionalProps();
        const handles = handlesOf(model, root.id);
        expect(handles).toHaveLength(4);
        expect(handles.every((h) => h.parentIndex === 0 && h.afterIndex === 4)).toBe(true);
        const edges = [props[A.id].rect, ...chips.map((c) => props[c.id].rect)].map((r) => r.top + r.height);
        handles.forEach((h, i) => expect(h.centerPx).toBeCloseTo(edges[i], 3));
    });

    it("a pane docked on top of the lower pane inside a nested Row: its bottom edge is a handle too", () => {
        const model = createLayoutModel();
        const Top = leaf("Top"), Mid = leaf("Mid", true), Bottom = leaf("Bottom");
        const row = newLayoutNode(FlexDirection.Row, 10, [Mid, Bottom]);
        const root = newLayoutNode(FlexDirection.Column, 10, [Top, row]);
        model.treeState.rootNode = root;
        model.updateTree();

        const props = model.additionalProps();
        const handles = handlesOf(model, root.id);
        // Was one: only the chip's top edge (Top's bottom).
        expect(handles).toHaveLength(2);
        expect(handles.every((h) => h.parentIndex === 0 && h.afterIndex === 1)).toBe(true);
        const mid = props[Mid.id].rect;
        expect(handles[0].centerPx).toBeCloseTo(mid.top, 3);
        expect(handles[1].centerPx).toBeCloseTo(mid.top + mid.height, 3);
        expect(handles[1].centerPx).toBeCloseTo(props[Bottom.id].rect.top, 3);
    });

    it("a fully collapsed Row between two panes: its bottom edge is one handle across its whole width (#4260)", () => {
        const model = createLayoutModel();
        const A = leaf("A"), C = leaf("C");
        const B = leaf("B", true), D = leaf("D", true);
        const row = newLayoutNode(FlexDirection.Row, 10, [B, D]);
        const root = newLayoutNode(FlexDirection.Column, 10, [A, row, C]);
        model.treeState.rootNode = root;
        model.updateTree();

        const props = model.additionalProps();
        const handles = handlesOf(model, root.id);
        expect(handles.every((h) => h.parentIndex === 0 && h.afterIndex === 2)).toBe(true);
        // B and D sit side by side, so the row has two edges: its top (A's
        // bottom) and its bottom (C's top), and no more.
        expect(handles).toHaveLength(2);
        const c = props[C.id].rect;
        const bottom = handles[1];
        expect(bottom.centerPx).toBeCloseTo(c.top, 3);
        // One handle spanning the whole row, under both chips (and any space
        // beside them), not just under the first chip.
        const rowRect = props[row.id].rect;
        expect(bottom.perpMinPx).toBeLessThanOrEqual(Math.min(props[B.id].rect.left, props[D.id].rect.left) + 0.01);
        expect(bottom.perpMaxPx).toBeGreaterThanOrEqual(
            Math.max(props[B.id].rect.left + props[B.id].rect.width, props[D.id].rect.left + props[D.id].rect.width) - 0.01
        );
        expect(bottom.perpMaxPx - bottom.perpMinPx).toBeCloseTo(rowRect.width, 1);
    });

    it("a collapsed Row of stacked chips: one handle per edge, never two on the same stretch (#4260)", () => {
        const model = createLayoutModel();
        const A = leaf("A"), C = leaf("C");
        const B1 = leaf("B1", true), B2 = leaf("B2", true), D1 = leaf("D1", true), D2 = leaf("D2", true);
        const row = newLayoutNode(FlexDirection.Row, 10, [
            newLayoutNode(FlexDirection.Column, 10, [B1, B2]),
            newLayoutNode(FlexDirection.Column, 10, [D1, D2]),
        ]);
        const root = newLayoutNode(FlexDirection.Column, 10, [A, row, C]);
        model.treeState.rootNode = root;
        model.updateTree();

        const props = model.additionalProps();
        const handles = handlesOf(model, root.id);
        expect(handles.every((h) => h.parentIndex === 0 && h.afterIndex === 2)).toBe(true);
        // No two handles overlap on the same edge.
        for (let i = 0; i < handles.length; i++) {
            for (let j = i + 1; j < handles.length; j++) {
                const a = handles[i], b = handles[j];
                if (Math.abs(a.centerPx - b.centerPx) < 0.5) {
                    expect(a.perpMaxPx <= b.perpMinPx + 0.01 || b.perpMaxPx <= a.perpMinPx + 0.01).toBe(true);
                }
            }
        }
        // Every edge of the run has one: A's bottom, the chips' middle edge, C's top.
        const edges = (xs: number[]) => [...new Set(xs.map((x) => Math.round(x)))].sort((p, q) => p - q);
        const a = props[A.id].rect, b1 = props[B1.id].rect, c = props[C.id].rect;
        expect(edges(handles.map((h) => h.centerPx))).toEqual(edges([a.top + a.height, b1.top + b1.height, c.top]));
    });

    it("a collapsed run at the edge of the column adds no handle (nothing to resize against)", () => {
        const model = createLayoutModel();
        const root = newLayoutNode(FlexDirection.Column, 10, [leaf("A"), leaf("B"), leaf("C", true)]);
        model.treeState.rootNode = root;
        model.updateTree();
        const handles = handlesOf(model, root.id);
        expect(handles).toHaveLength(1); // A|B only
        expect(handles[0].afterIndex).toBe(1);
    });

    it("dragging the lowest edge resizes exactly like dragging the highest, in both modes", () => {
        for (const group of [false, true]) {
            const results: string[] = [];
            for (const pick of ["first", "last"] as const) {
                const model = createLayoutModel();
                const A = leaf("A"), C = leaf("C");
                const root = newLayoutNode(FlexDirection.Column, 10, [A, leaf("B", true), C]);
                model.treeState.rootNode = root;
                model.updateTree();
                const handles = handlesOf(model, root.id);
                const h = pick === "first" ? handles[0] : handles[handles.length - 1];
                model.onResizeMove(h, 100, h.centerPx + 40, group);
                const pending = model.getter(model.pendingTreeAction.currentValueAtom) as any;
                const ops = pending?.resizeOperations ?? pending?.action?.resizeOperations;
                results.push(
                    JSON.stringify(
                        (ops ?? []).map((o: any) => [o.nodeId === A.id ? "A" : o.nodeId === C.id ? "C" : "?", Math.round(o.size * 1000)])
                    )
                );
            }
            expect(results[0]).not.toBe("[]");
            expect(results[1]).toBe(results[0]);
        }
    });

    it("the tiles follow the container when its size changes after the first layout, up and down, with no reload", () => {
        // The web build has no native window: the layout's size is the page's, reported by the container's
        // resize observer. A container that grows (a window enlarged, a zoom ended) or shrinks after
        // the first layout must lay every pane out for the new size.
        const box = { width: 400, height: 300 };
        const model = createLayoutModel(() => ({ top: 0, left: 0, ...box }));
        const A = leaf("A"), B = leaf("B");
        const root = newLayoutNode(FlexDirection.Row, 10, [A, B]);
        model.treeState.rootNode = root;
        model.updateTree();
        const extent = () => {
            const rects = Object.values(model.additionalProps()).map((p) => p.rect).filter(Boolean);
            return { right: Math.max(...rects.map((r) => r!.left + r!.width)), bottom: Math.max(...rects.map((r) => r!.top + r!.height)) };
        };
        const resizeTo = (width: number, height: number) => {
            box.width = width;
            box.height = height;
            model.onContainerResize(undefined, { borderBoxSize: [{ inlineSize: width, blockSize: height }] } as any);
        };

        const small = extent();
        expect(small.right).toBeLessThanOrEqual(400);
        expect(small.bottom).toBeLessThanOrEqual(300);

        resizeTo(1280, 900);
        const large = extent();
        expect(large.right).toBeGreaterThan(small.right * 2);
        expect(large.right).toBeLessThanOrEqual(1280);
        expect(large.bottom).toBeGreaterThan(small.bottom * 2);
        expect(large.bottom).toBeLessThanOrEqual(900);

        resizeTo(320, 480);
        const phone = extent();
        expect(phone.right).toBeLessThanOrEqual(320);
        expect(phone.bottom).toBeLessThanOrEqual(480);
        expect(phone.right).toBeLessThan(large.right);
    });

    it("a splitter drag measures the container once, not on every move", () => {
        const measured = { count: 0 };
        const box = { width: 800, height: 600 };
        const model = createLayoutModel(() => {
            measured.count++;
            return { top: 0, left: 0, ...box };
        });
        const A = leaf("A"), B = leaf("B");
        const root = newLayoutNode(FlexDirection.Column, 10, [A, B]);
        model.treeState.rootNode = root;
        model.updateTree();
        const [h] = handlesOf(model, root.id);

        measured.count = 0;
        for (const dy of [10, 20, 30, 40]) model.onResizeMove(h, 100, h.centerPx + dy);
        expect(measured.count).toBe(1); // when the drag began

        // The container changes size mid-drag: the drag takes the new measure, and the layout uses it.
        box.height = 500;
        model.onContainerResize(undefined, { borderBoxSize: [{ inlineSize: 800, blockSize: 500 }] } as any);
        measured.count = 0;
        model.onResizeMove(h, 100, h.centerPx + 50);
        expect(measured.count).toBe(0);
        const rects = Object.values(model.additionalProps()).map((p) => p.rect).filter(Boolean);
        expect(Math.max(...rects.map((r) => r!.top + r!.height))).toBeLessThanOrEqual(500);

        model.onResizeEnd();
        expect(measured.count).toBe(0); // the release's commit uses the drag's measure: no layout of the page right after it
        model.updateTree();
        expect(measured.count).toBeGreaterThan(0); // after the drag the container is read as before
    });

    it("a chip's grab zones stop a third of the way in, so its middle stays clickable", () => {
        const model = createLayoutModel();
        model.gapSizePx._set(20); // a large tile gap: 40 px handles
        const B = leaf("B", true);
        const root = newLayoutNode(FlexDirection.Column, 10, [leaf("A"), B, leaf("C")]);
        model.treeState.rootNode = root;
        model.updateTree();
        const b = model.additionalProps()[B.id].rect;
        // The handle added at the chip's bottom edge.
        const added = handlesOf(model, root.id).filter((h) => Math.abs(h.centerPx - (b.top + b.height)) < 0.01);
        expect(added).toHaveLength(1);
        // setTransform positions by translate3d(left, top) and floors it.
        const m = /translate3d\(\s*[-\d.]+px\s*,\s*([-\d.]+)px/.exec(String(added[0].transform.transform));
        expect(m).not.toBeNull();
        const zoneTop = parseFloat(m![1]);
        // At most a third of the way up into the chip (1 px for the floor).
        expect(zoneTop).toBeGreaterThanOrEqual(b.top + (2 * b.height) / 3 - 1);
        // Without the clamp a 40 px handle would reach 20 px into this chip.
        expect(b.top + b.height - zoneTop).toBeLessThan(20);

        // The drag-rejection zone (TileLayout.win32 rejectDragAt) uses the
        // same clamped extent, so a pane drag from the chip's lower half is
        // not refused (#4260).
        const handles = model.resizeHandles();
        const x = b.left + b.width / 2;
        const half = model.resizeHandleSizePx() / 2; // 20
        const lowerHalf = b.top + b.height - added[0].halfSizePx! - 1;
        expect(lowerHalf).toBeGreaterThan(b.top + b.height / 2);
        expect(isInResizeHandleZone(handles, half, x, lowerHalf)).toBe(false);
        expect(isInResizeHandleZone(handles, half, x, b.top + b.height - 1)).toBe(true);
    });

    it("a Row's collapsed pane is unchanged: one handle spanning it", () => {
        const model = createLayoutModel();
        const rowLeaf = (id: string, min = false) => {
            const n = newLayoutNode(FlexDirection.Row, 10, undefined, { blockId: id });
            if (min) n.minimized = true;
            return n;
        };
        const root = newLayoutNode(FlexDirection.Row, 10, [rowLeaf("A"), rowLeaf("B", true), rowLeaf("C")]);
        model.treeState.rootNode = root;
        model.updateTree();
        expect(model.additionalProps()[root.id]?.resizeHandles ?? []).toHaveLength(1);
    });
});

describe("the container size held for a pane drag", () => {
    it("is measured once for every read until it is released, and again after a resize", () => {
        let reads = 0;
        let box = { width: 800, height: 600 };
        const model = createLayoutModel(() => {
            reads++;
            return { top: 0, left: 0, ...box };
        });
        model.holdContainerRect();
        model.holdContainerRect();
        expect(reads).toBe(1);
        box = { width: 900, height: 700 };
        expect(model.getBoundingRect()).toEqual({ top: 0, left: 0, width: 800, height: 600 });
        expect(model.getBoundingRect()).toEqual({ top: 0, left: 0, width: 800, height: 600 });
        expect(reads).toBe(1);
        model.releaseContainerRect();
        expect(model.getBoundingRect()).toEqual({ top: 0, left: 0, width: 900, height: 700 });
        expect(reads).toBe(2);
        model.holdContainerRect();
        model.onContainerResize();
        expect(model.getBoundingRect()).toEqual({ top: 0, left: 0, width: 900, height: 700 });
    });
});
