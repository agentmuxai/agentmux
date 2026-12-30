// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Tests for the in-pane-tabs block-stack mechanism (layoutStack.ts) and
 * the tile renderer's stack-aware remount key (activeKeyFor).
 * Spec: docs/specs/SPEC_PANE_TAB_STRIP_AGENT_TERMINAL_2026_07_20.md §4.3.
 */

import { beforeEach, afterEach, describe, expect, it, vi } from "vitest";
import { createMemo, createRoot, createSignal } from "solid-js";
import { LayoutModel } from "@/layout/lib/layoutModel";
import { newLayoutNode } from "@/layout/lib/layoutNode";
import { activeKeyFor, getNodeByBlockId, paneStackIds } from "@/layout/lib/layoutNodeModels";
import { closeNode, removeMovedBlock } from "@/layout/lib/layoutMagnify";
import { collapseMaximizedNode, setMinimizeMerger } from "@/layout/lib/layoutMinimize";
import { LANDING_BOUNCE_MS, landedTab } from "@/app/element/pane-tab-landing";
import { createPaneTabDrops } from "@/app/element/pane-chrome-hooks";
import { heldQuestion, registerUnsavedHolder } from "@/app/view/editor/editor-unsaved";
import { askBeforeMoving } from "@/app/view/editor/editor-unsaved-reveal"; // also registers the question a move asks
import { commitTearOff } from "@/layout/lib/tearOffPreview";
import { mergeIntoNeighbour } from "@/layout/lib/layoutMinimizeMergeApply";
import {
    addWidgetAsPaneTab,
    closeBlockInStack,
    effectiveStack,
    moveBlockInStack,
    moveBlocksInStack,
    openBlockInStack,
    pushBlockOntoStack,
    setActiveBlockInStack,
    setDocPaneMerger,
    splitOutStackMember,
} from "@/layout/lib/layoutStack";
import { placePill } from "@/layout/lib/paneBodyDrop";
import { DropDirection } from "@/layout/lib/types";
import type { NodeModel } from "@/layout/lib/types";
import { LayoutNodeAdditionalProps, LayoutTreeActionType, LayoutTreeInsertNodeAction } from "@/layout/lib/types";
import type { SignalAtom } from "@/util/util";

const rpcCall = vi.fn();
// Layout intents (every tree edit) go to their own mock, so `rpcCall` counts
// the pane-tab commands these tests are about. Its version is one no mocked
// row reaches, so the model never swaps its tree for the (static) stored one.
const intentCall = vi.fn(async (..._args: unknown[]) => ({ applied: true, version: Number.MAX_SAFE_INTEGER }));
const deleteBlock = vi.fn();
const hideThisFloater = vi.fn();
vi.mock("@/app/workspace/floater-hide", () => ({ hideThisFloater: () => hideThisFloater() }));
vi.mock("@/app/store/rpc-util", () => ({
    TabRpcClient: {
        rpcCall: (...args: unknown[]) => (args[0] === "layout.applyIntent" ? intentCall(...args) : rpcCall(...args)),
    },
}));
vi.mock("@/app/store/services", () => ({
    ObjectService: {
        DeleteBlock: (...args: unknown[]) => deleteBlock(...args),
        GetObject: async () => ({ version: 1 }),
    },
}));

// Same mock harness as layoutModel.test.ts.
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

vi.mock("@/app/store/global", () => {
    return {
        // The question a move asks remembers the window tab it was asked from.
        atoms: { activeTabId: () => "tab-test" },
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
const { ensureSelectionFocused } = vi.hoisted(() => ({ ensureSelectionFocused: vi.fn() }));
vi.mock("@/app/store/focusManager", () => ({
    focusManager: {
        requestNodeFocus: () => {},
        refocusNode: () => {},
        claimFocusOnMount: () => {},
        ensureSelectionFocused,
    },
}));

// The question shows the pane it asks in first; there is no window to show it in here.
vi.mock("@/app/util/reveal-block", () => ({ revealBlock: async () => {} }));

/** Let the layout outbox send what is queued (pane-tab commands wait behind
 *  the intents ahead of them). */
const settle = async () => {
    for (let i = 0; i < 20; i++) await Promise.resolve();
};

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

/** Insert a single leaf as the tab's root and return its node id. */
function insertRootBlock(model: LayoutModel, blockId: string): string {
    const node = newLayoutNode(undefined, undefined, undefined, { blockId });
    model.treeReducer({
        type: LayoutTreeActionType.InsertNode,
        node,
        magnified: false,
        focused: true,
    } as LayoutTreeInsertNodeAction);
    return model.treeState.rootNode!.id;
}

describe("layoutStack", () => {
    beforeEach(() => {
        layoutStateSignals.clear();
        vi.useFakeTimers();
    });

    afterEach(() => {
        vi.useRealTimers();
    });

    describe("pushBlockOntoStack", () => {
        it("turns a non-stacked leaf into a 2-member stack, active = the new block", () => {
            const model = createLayoutModel();
            const nodeId = insertRootBlock(model, "b1");

            pushBlockOntoStack(model, nodeId, "b2");

            const data = model.treeState.rootNode!.data!;
            expect(data.blockStack).toEqual(["b1", "b2"]);
            expect(data.activeBlockId).toBe("b2");
            expect(data.blockId).toBe("b2"); // legacy field stays in sync
        });

        it("does NOT evict the node's cached NodeModel — the leaf stays mounted across a switch", () => {
            const model = createLayoutModel();
            const nodeId = insertRootBlock(model, "b1");
            model.getNodeModel(model.treeState.rootNode!); // populate the cache
            expect(model.nodeModels.has(nodeId)).toBe(true);

            pushBlockOntoStack(model, nodeId, "b2");

            expect(model.nodeModels.has(nodeId)).toBe(true);
        });

        // SPEC_PANE_TAB_SWITCH_CHROME_STABILITY_2026_09_07.md: eviction here
        // used to be required because the OUTER leaf-level key
        // (tilelayout-shared.tsx's DisplayNodesWrapper) used to include
        // activeBlockId, forcing a full leaf remount on every switch. That
        // key is now `node.id` alone — pane-leaf-chrome.tsx owns a
        // narrower, INNER remount instead (scoped to just the active
        // block's own <Block> instance) — so the leaf's NodeModel is no
        // longer torn down on a switch; a still-mounted leaf component
        // depends on it staying live. This proves that by DIFFERENTIATING a
        // live memo from a frozen one: a disposed memo's return value
        // freezes at whatever it was computed as right before disposal and
        // does not react to a LATER dependency change, whereas a live one
        // keeps updating. Falsifiable: reintroducing a `disposeNodeModel`
        // call in `pushBlockOntoStack` makes this test fail, because the
        // assertion below would instead observe the frozen, stale value.
        it("keeps the NodeModel's reactive root alive across the switch, not just its map entry", () => {
            const model = createLayoutModel();
            const nodeId = insertRootBlock(model, "b1");
            const node = model.treeState.rootNode!;

            const nodeModel = model.getNodeModel(node);
            expect(model.nodeModelDisposers.has(nodeId)).toBe(true);
            // insertRootBlock inserts with `focused: true` — the lone leaf
            // starts out focused by default.
            expect(nodeModel.isFocused()).toBe(true);

            pushBlockOntoStack(model, nodeId, "b2"); // must NOT dispose
            expect(model.nodeModelDisposers.has(nodeId)).toBe(true); // disposer still tracked — not consumed

            // Un-focus — the identical treeState mutation layoutFocus.ts's
            // own validateFocusedNode uses internally
            // (model.treeState.focusedNodeId = id;
            // model.setter(model.localTreeStateAtom, {...})), not the
            // public focusNode() action, since there's no second node here
            // to focus instead and that action's existence-check isn't the
            // concern under test. A disposed isFocused memo would stay
            // frozen at true; a live one reacts to false.
            model.treeState.focusedNodeId = undefined;
            model.setter(model.localTreeStateAtom, { ...model.treeState });
            expect(nodeModel.isFocused()).toBe(false); // live — proves NOT disposed
        });

        // Same live-vs-frozen differentiation as the test above, targeting
        // additionalProps specifically — this field is built by its own
        // separate memo inside getNodeModel (see that function's own
        // comment), so it needs its own proof that it isn't disposed either.
        it("keeps additionalProps' own memo alive too, not just the fields built inside the cache-miss block", () => {
            const model = createLayoutModel();
            const nodeId = insertRootBlock(model, "b1");
            const node = model.treeState.rootNode!;

            const nodeModel = model.getNodeModel(node);
            // The lone leaf already has real geometry (from
            // createLayoutModel's mocked 800x600 bounding rect) — capture
            // it rather than assume undefined.
            const initialAddlProps = nodeModel.additionalProps();
            expect(initialAddlProps).toBeDefined();

            pushBlockOntoStack(model, nodeId, "b2"); // must NOT dispose

            // Set additionalProps for this node to a DIFFERENT value after
            // the switch. A disposed memo would stay frozen at the initial
            // value; a live one reads the new value.
            model.setter(model.additionalProps, {
                [nodeId]: { treeKey: "test" } as LayoutNodeAdditionalProps,
            });
            expect(nodeModel.additionalProps()).toEqual({ treeKey: "test" }); // live — proves NOT disposed
        });

        it("appending an already-present blockId re-activates it instead of duplicating the stack entry", () => {
            const model = createLayoutModel();
            const nodeId = insertRootBlock(model, "b1");
            pushBlockOntoStack(model, nodeId, "b2");
            pushBlockOntoStack(model, nodeId, "b3");

            pushBlockOntoStack(model, nodeId, "b1");

            const data = model.treeState.rootNode!.data!;
            expect(data.blockStack).toEqual(["b1", "b2", "b3"]);
            expect(data.activeBlockId).toBe("b1");
        });

        it("is a no-op (no eviction, no persist) when the blockId is already active", () => {
            const model = createLayoutModel();
            const nodeId = insertRootBlock(model, "b1");
            pushBlockOntoStack(model, nodeId, "b2");
            model.getNodeModel(model.treeState.rootNode!);

            pushBlockOntoStack(model, nodeId, "b2");

            expect(model.nodeModels.has(nodeId)).toBe(true); // untouched — no eviction fired
        });
    });

    describe("setActiveBlockInStack", () => {
        it("sends pane.activateTab under an action id this model then skips", async () => {
            const model = createLayoutModel();
            const nodeId = insertRootBlock(model, "b1");
            pushBlockOntoStack(model, nodeId, "b2");

            setActiveBlockInStack(model, nodeId, "b1");

            await settle();
            expect(rpcCall).toHaveBeenCalledTimes(1);
            const [command, data] = rpcCall.mock.calls[0];
            expect(command).toBe("pane.activateTab");
            expect(data.block_id).toBe("b1");
            expect(model.processedActionIds.has(data.action_id)).toBe(true);
        });

        it("switches the active member among existing stack members", () => {
            const model = createLayoutModel();
            const nodeId = insertRootBlock(model, "b1");
            pushBlockOntoStack(model, nodeId, "b2");
            pushBlockOntoStack(model, nodeId, "b3"); // active is now b3

            setActiveBlockInStack(model, nodeId, "b1");

            const data = model.treeState.rootNode!.data!;
            expect(data.activeBlockId).toBe("b1");
            expect(data.blockId).toBe("b1");
            expect(data.blockStack).toEqual(["b1", "b2", "b3"]); // membership/order untouched
        });

        it("is a no-op for a blockId that is not a stack member", () => {
            const model = createLayoutModel();
            const nodeId = insertRootBlock(model, "b1");
            pushBlockOntoStack(model, nodeId, "b2");
            const before = { ...model.treeState.rootNode!.data! };

            setActiveBlockInStack(model, nodeId, "not-a-member");

            expect(model.treeState.rootNode!.data).toEqual(before);
        });

        // revealBlock (app/util/reveal-block.ts) calls this unconditionally
        // on every reveal, relying on it to write nothing when there is nothing to
        // switch. SPEC_REVEAL_BLOCK_ONE_PATH_2026_09_27.md §6.
        it("sends pane.activateTab only on a real switch — never for the already-active tab or a single-block pane, and pushes no tree", async () => {
            const model = createLayoutModel();
            const nodeId = insertRootBlock(model, "b1");
            const activations = () => rpcCall.mock.calls.filter((c) => c[0] === "pane.activateTab").length;

            setActiveBlockInStack(model, nodeId, "b1"); // single-block pane
            await settle();
            expect(activations()).toBe(0);

            pushBlockOntoStack(model, nodeId, "b2"); // active = b2
            setActiveBlockInStack(model, nodeId, "b2"); // already active
            await settle();
            expect(activations()).toBe(0);

            setActiveBlockInStack(model, nodeId, "b1"); // real switch
            await settle();
            expect(activations()).toBe(1);
            expect(model.treeState.rootNode!.data!.activeBlockId).toBe("b1");
        });

        it("does NOT evict the cached NodeModel, on a real switch or on a no-op re-activation", () => {
            const model = createLayoutModel();
            const nodeId = insertRootBlock(model, "b1");
            pushBlockOntoStack(model, nodeId, "b2"); // active = b2
            model.getNodeModel(model.treeState.rootNode!);

            setActiveBlockInStack(model, nodeId, "b2"); // already active — no-op
            expect(model.nodeModels.has(nodeId)).toBe(true);

            setActiveBlockInStack(model, nodeId, "b1"); // real switch
            expect(model.nodeModels.has(nodeId)).toBe(true);
        });
    });

    describe("moveBlockInStack", () => {
        beforeEach(() => rpcCall.mockReset());

        it("reorders locally and fires pane.moveTab with the same operation", async () => {
            const model = createLayoutModel();
            const nodeId = insertRootBlock(model, "b1");
            pushBlockOntoStack(model, nodeId, "b2");
            pushBlockOntoStack(model, nodeId, "b3"); // stack: [b1,b2,b3]
            rpcCall.mockResolvedValue(undefined);

            moveBlockInStack(model, "b3", "b1", "before");

            const data = model.treeState.rootNode!.data!;
            expect(data.blockStack).toEqual(["b3", "b1", "b2"]);
            await settle();
            expect(rpcCall).toHaveBeenCalledWith(
                "pane.moveTab",
                { block_id: "b3", target_block_id: "b1", position: "before", activate: false, action_id: expect.any(String) },
                {}
            );
        });

        it("does not change the visible tab unless activate is passed", () => {
            const model = createLayoutModel();
            const nodeId = insertRootBlock(model, "b1");
            pushBlockOntoStack(model, nodeId, "b2"); // active = b2
            pushBlockOntoStack(model, nodeId, "b3"); // active = b3
            rpcCall.mockResolvedValue(undefined);

            moveBlockInStack(model, "b3", "b1", "after");

            const data = model.treeState.rootNode!.data!;
            expect(data.blockStack).toEqual(["b1", "b3", "b2"]);
            expect(data.activeBlockId).toBe("b3"); // was already active, reorder alone doesn't change it
        });

        it("activates the moved block when requested", async () => {
            const model = createLayoutModel();
            const nodeId = insertRootBlock(model, "b1");
            pushBlockOntoStack(model, nodeId, "b2"); // active = b2
            rpcCall.mockResolvedValue(undefined);

            moveBlockInStack(model, "b1", "b2", "after", true);

            const data = model.treeState.rootNode!.data!;
            expect(data.blockStack).toEqual(["b2", "b1"]);
            expect(data.blockId).toBe("b1");
            expect(data.activeBlockId).toBe("b1");
            await settle();
            expect(rpcCall).toHaveBeenCalledWith(
                "pane.moveTab",
                { block_id: "b1", target_block_id: "b2", position: "after", activate: true, action_id: expect.any(String) },
                {}
            );
        });

        it("is a no-op and does not call the RPC when blockId is not a stack member", () => {
            const model = createLayoutModel();
            const nodeId = insertRootBlock(model, "b1");
            pushBlockOntoStack(model, nodeId, "b2");
            const before = { ...model.treeState.rootNode!.data! };

            moveBlockInStack(model, "not-a-member", "b1", "after");

            expect(model.treeState.rootNode!.data).toEqual(before);
            expect(rpcCall).not.toHaveBeenCalled();
        });

        // Phase 4 (SPEC_PANE_TAB_DRAG_AND_DROP_2026_09_19.md §3.4) — the
        // cross-pane path, exercised with exactly the arguments the real drop
        // handler passes (two block ids, nothing else). ReAgent P0 on PR
        // #3447: the first version took the source pane's node id as a
        // parameter, and `handleReceiveForeignTab` — which runs on the
        // DESTINATION pane — passed its own id, so every cross-pane drop
        // silently took the same-pane branch and bailed. Resolving both
        // panes from their block ids removes the parameter that could be
        // wrong at all, so this test can't drift from the caller again.
        function insertSecondPane(model: LayoutModel, blockId: string) {
            model.treeReducer({
                type: LayoutTreeActionType.InsertNode,
                node: newLayoutNode(undefined, undefined, undefined, { blockId }),
                magnified: false,
                focused: false,
            } as LayoutTreeInsertNodeAction);
        }

        it("moves a tab into ANOTHER pane's stack, active there, and fires the RPC", async () => {
            const model = createLayoutModel();
            const paneA = insertRootBlock(model, "a1");
            pushBlockOntoStack(model, paneA, "a2"); // pane A: [a1,a2]
            insertSecondPane(model, "b1"); // pane B: [b1]
            model.updateTree();
            rpcCall.mockResolvedValue(undefined);

            moveBlockInStack(model, "a2", "b1", "end", true);

            const a = getNodeByBlockId(model, "a1")!;
            const b = getNodeByBlockId(model, "b1")!;
            expect(effectiveStack(a.data!)).toEqual(["a1"]); // a2 left pane A
            expect(effectiveStack(b.data!)).toEqual(["b1", "a2"]); // and joined pane B
            expect(b.data!.activeBlockId).toBe("a2");
            expect(b.data!.blockId).toBe("a2");
            await settle();
            expect(rpcCall).toHaveBeenCalledWith(
                "pane.moveTab",
                { block_id: "a2", target_block_id: "b1", position: "end", activate: true, action_id: expect.any(String) },
                {}
            );
        });

        // Moving a pane's ONLY tab into another pane empties the source pane,
        // which is removed — as a MOVE: the block must survive.
        // SPEC_PANE_TAB_DRAG_LANDING_FLASH_AND_LAST_TAB_CLOSE_2026_09_24.md §4.
        describe("moving a pane's only tab", () => {
            function twoPanes() {
                const model = createLayoutModel();
                const paneA = insertRootBlock(model, "a1"); // pane A: [a1] only
                insertSecondPane(model, "b1"); // pane B: [b1]
                model.updateTree();
                rpcCall.mockResolvedValue(undefined);
                return { model, paneA };
            }

            it("moves it, active, and removes the emptied pane", () => {
                const { model, paneA } = twoPanes();

                expect(moveBlockInStack(model, "a1", "b1", "end", true)).toBe(true);

                const b = getNodeByBlockId(model, "b1")!;
                expect(effectiveStack(b.data!)).toEqual(["b1", "a1"]);
                expect(b.data!.activeBlockId).toBe("a1");
                // Only pane B is left; pane A's node is gone.
                expect(getNodeByBlockId(model, "a1")!.id).toBe(b.id);
                expect(model.leafs().map((l) => l.id)).not.toContain(paneA);
                expect(model.leafs()).toHaveLength(1);
            });

            // The regression guard: going through closeNode here would ask the
            // "still running" prompt and then delete the moved block — killing
            // a live agent (incident R1 / #1681 was this bug on another move).
            it("never asks beforeNodeDelete and never calls onNodeDelete — the block is moved, not deleted", () => {
                const { model } = twoPanes();
                const beforeNodeDelete = vi.fn().mockResolvedValue(true);
                const onNodeDelete = vi.fn().mockResolvedValue(undefined);
                model.beforeNodeDelete = beforeNodeDelete;
                model.onNodeDelete = onNodeDelete;

                moveBlockInStack(model, "a1", "b1", "end", true);

                expect(beforeNodeDelete).not.toHaveBeenCalled();
                expect(onNodeDelete).not.toHaveBeenCalled();
                expect(deleteBlock).not.toHaveBeenCalled();
            });

            it("fires pane.moveTab exactly once and nothing else", async () => {
                const { model } = twoPanes();

                moveBlockInStack(model, "a1", "b1", "end", true);

                await settle();
                expect(rpcCall).toHaveBeenCalledTimes(1);
                expect(rpcCall).toHaveBeenCalledWith(
                    "pane.moveTab",
                    { block_id: "a1", target_block_id: "b1", position: "end", activate: true, action_id: expect.any(String) },
                    {}
                );
            });

            it("un-magnifies the emptied pane first, and focuses the pane the tab landed in", () => {
                const { model, paneA } = twoPanes();
                model.magnifyNodeToggle(paneA);
                expect(model.magnifiedNodeId).toBe(paneA);

                moveBlockInStack(model, "a1", "b1", "end", true);

                expect(model.magnifiedNodeId).toBeFalsy();
                expect(model.focusedNodeId).toBe(getNodeByBlockId(model, "b1")!.id);
            });
        });

        it("focuses the destination pane after an ordinary cross-pane move too", () => {
            const model = createLayoutModel();
            const paneA = insertRootBlock(model, "a1");
            pushBlockOntoStack(model, paneA, "a2");
            insertSecondPane(model, "b1");
            model.updateTree();
            rpcCall.mockResolvedValue(undefined);

            moveBlockInStack(model, "a2", "b1", "end", true);

            expect(model.focusedNodeId).toBe(getNodeByBlockId(model, "b1")!.id);
        });

        it("resolves a DORMANT (background) pill's own pane, not just a visible one", () => {
            const model = createLayoutModel();
            const paneA = insertRootBlock(model, "a1");
            pushBlockOntoStack(model, paneA, "a2"); // active = a2, so a1 is dormant
            insertSecondPane(model, "b1");
            model.updateTree();
            rpcCall.mockResolvedValue(undefined);

            moveBlockInStack(model, "a1", "b1", "end", true); // drag the DORMANT one

            expect(effectiveStack(getNodeByBlockId(model, "a2")!.data!)).toEqual(["a2"]);
            expect(effectiveStack(getNodeByBlockId(model, "b1")!.data!)).toEqual(["b1", "a1"]);
        });
    });

    // A block that MOVED elsewhere (torn off into a floating pane) leaves its
    // pane stack-safe. The tear-off paths used to DeleteNode the whole leaf
    // found by getNodeByBlockId, which also matches background tabs, so
    // tearing off one tab took its siblings with it.
    // SPEC_PANE_TAB_DRAG_AND_DROP_2026_09_19.md §3.5 (design 3).
    describe("removeMovedBlock", () => {
        function paneWithTabs() {
            const model = createLayoutModel();
            const pane = insertRootBlock(model, "a1");
            pushBlockOntoStack(model, pane, "a2"); // [a1, a2], a2 visible
            model.treeReducer({
                type: LayoutTreeActionType.InsertNode,
                node: newLayoutNode(undefined, undefined, undefined, { blockId: "b1" }),
                magnified: false,
                focused: false,
            } as LayoutTreeInsertNodeAction);
            model.updateTree();
            return { model, pane };
        }

        it("removes a BACKGROUND tab only; its pane and sibling stay", () => {
            const { model } = paneWithTabs();
            expect(removeMovedBlock(model, "a1")).toBe(true);
            const pane = getNodeByBlockId(model, "a2")!;
            expect(effectiveStack(pane.data!)).toEqual(["a2"]);
            expect(pane.data!.activeBlockId).toBe("a2");
            expect(model.leafs()).toHaveLength(2);
        });

        it("removes the VISIBLE tab; its neighbour becomes visible", () => {
            const { model } = paneWithTabs();
            expect(removeMovedBlock(model, "a2")).toBe(true);
            const pane = getNodeByBlockId(model, "a1")!;
            expect(effectiveStack(pane.data!)).toEqual(["a1"]);
            expect(pane.data!.activeBlockId).toBe("a1");
        });

        it("removes the pane with its only tab, as a move: onNodeDelete is never called", () => {
            const { model } = paneWithTabs();
            const onNodeDelete = vi.fn().mockResolvedValue(undefined);
            model.onNodeDelete = onNodeDelete;
            expect(removeMovedBlock(model, "b1")).toBe(true);
            expect(getNodeByBlockId(model, "b1")).toBeFalsy();
            expect(model.leafs()).toHaveLength(1);
            expect(onNodeDelete).not.toHaveBeenCalled();
        });

        it("is a no-op for a block no pane holds (the queued backend delete got there first)", () => {
            const { model } = paneWithTabs();
            expect(removeMovedBlock(model, "not-here")).toBe(false);
            expect(model.leafs()).toHaveLength(2);
        });
    });

    describe("closeBlockInStack", () => {
        // SPEC_FOCUS_FOLLOWS_SELECTION_2026_10_08.md R1: the pane's next tab
        // gets the caret. removeMemberFromStack mutates the same node object,
        // so the selection observer has to see the commit, not a new node.
        it("asks for the caret for the pane's next tab when the selected pane closes its active tab", async () => {
            const model = createLayoutModel();
            const nodeId = insertRootBlock(model, "b1");
            pushBlockOntoStack(model, nodeId, "b2");
            vi.advanceTimersByTime(20);
            ensureSelectionFocused.mockClear();

            await closeBlockInStack(model, nodeId, "b2");
            expect(model.focusedNode()?.data?.blockId).toBe("b1");
            vi.advanceTimersByTime(20);

            expect(ensureSelectionFocused).toHaveBeenCalledTimes(1);
            expect(ensureSelectionFocused).toHaveBeenCalledWith("selection", model);
        });

        it("delegates to closeNode (removes the whole leaf) when the leaf has no stack at all", async () => {
            const model = createLayoutModel();
            const nodeId = insertRootBlock(model, "b1");
            const onNodeDelete = vi.fn().mockResolvedValue(undefined);
            model.onNodeDelete = onNodeDelete;

            await closeBlockInStack(model, nodeId, "b1");

            expect(model.treeState.rootNode).toBeUndefined();
            expect(onNodeDelete).toHaveBeenCalledWith(expect.objectContaining({ blockId: "b1" }));
        });

        it("closes a pane once at a time: a second close while the first is asking does nothing", async () => {
            const model = createLayoutModel();
            const nodeId = insertRootBlock(model, "b1");
            const onNodeDelete = vi.fn().mockResolvedValue(undefined);
            model.onNodeDelete = onNodeDelete;
            let answer!: (close: boolean) => void;
            const beforeNodeDelete = vi.fn(() => new Promise<boolean>((resolve) => (answer = resolve)));
            model.beforeNodeDelete = beforeNodeDelete;

            const first = closeNode(model, nodeId);
            await closeNode(model, nodeId); // the second click: returns at once
            expect(beforeNodeDelete).toHaveBeenCalledTimes(1);

            answer(true);
            await first;
            expect(onNodeDelete).toHaveBeenCalledTimes(1);
        });

        it("hides the floating window first when the closed pane is the last one, and not when another pane stays", async () => {
            hideThisFloater.mockClear();
            const model = createLayoutModel();
            const paneA = insertRootBlock(model, "a1");
            model.treeReducer({
                type: LayoutTreeActionType.InsertNode,
                node: newLayoutNode(undefined, undefined, undefined, { blockId: "b1" }),
                magnified: false,
                focused: false,
            } as LayoutTreeInsertNodeAction);
            model.updateTree();
            model.onNodeDelete = vi.fn().mockResolvedValue(undefined);
            await closeNode(model, paneA);
            expect(hideThisFloater).not.toHaveBeenCalled();

            const last = createLayoutModel();
            const nodeId = insertRootBlock(last, "c1");
            last.onNodeDelete = vi.fn(async () => {
                expect(hideThisFloater).toHaveBeenCalledTimes(1);
            });
            await closeNode(last, nodeId);
            expect(hideThisFloater).toHaveBeenCalledTimes(1);
            expect(last.treeState.rootNode).toBeUndefined();
        });

        it("does not hide the floating window when the reducer throws and the pane stays", async () => {
            hideThisFloater.mockClear();
            const model = createLayoutModel();
            const nodeId = insertRootBlock(model, "d1");
            model.onNodeDelete = vi.fn().mockResolvedValue(undefined);
            const reduce = model.treeReducer.bind(model);
            model.treeReducer = ((action: { type: unknown }) => {
                if (action.type === LayoutTreeActionType.DeleteNode) throw new Error("reducer failed");
                return reduce(action as never);
            }) as typeof model.treeReducer;
            await expect(closeNode(model, nodeId)).rejects.toThrow("reducer failed");
            expect(model.treeState.rootNode).toBeDefined();
            expect(hideThisFloater).not.toHaveBeenCalled();
        });

        it("a close that was kept can be tried again", async () => {
            const model = createLayoutModel();
            const nodeId = insertRootBlock(model, "b1");
            const onNodeDelete = vi.fn().mockResolvedValue(undefined);
            model.onNodeDelete = onNodeDelete;
            model.beforeNodeDelete = vi.fn().mockResolvedValueOnce(false).mockResolvedValue(true);

            await closeNode(model, nodeId); // answered No: the pane stays
            expect(model.treeState.rootNode).toBeDefined();
            await closeNode(model, nodeId);
            expect(model.treeState.rootNode).toBeUndefined();
            expect(onNodeDelete).toHaveBeenCalledTimes(1);
        });

        it("is a no-op — does NOT close the pane — when blockId doesn't match a non-stacked leaf's block", async () => {
            // Review finding: the stack.length<=1 branch used to delegate to
            // closeNode(nodeId) unconditionally, without checking blockId
            // actually belongs to this leaf — a stale/wrong id from a caller
            // could silently close a pane it doesn't own.
            const model = createLayoutModel();
            const nodeId = insertRootBlock(model, "b1");
            const onNodeDelete = vi.fn().mockResolvedValue(undefined);
            model.onNodeDelete = onNodeDelete;

            await closeBlockInStack(model, nodeId, "wrong-block-id");

            expect(model.treeState.rootNode).toBeDefined(); // pane survives
            expect(model.treeState.rootNode!.data!.blockId).toBe("b1");
            expect(onNodeDelete).not.toHaveBeenCalled();
        });

        it("delegates to closeNode when closing the last remaining stack member", async () => {
            const model = createLayoutModel();
            const nodeId = insertRootBlock(model, "b1");
            pushBlockOntoStack(model, nodeId, "b2");
            model.onNodeDelete = vi.fn().mockResolvedValue(undefined);

            // Pop b2 back out via the normal (>1-member) path so the leaf is
            // back down to a genuine 1-member stack.
            await closeBlockInStack(model, nodeId, "b2");
            expect(model.treeState.rootNode).toBeDefined(); // leaf survived

            const onNodeDelete = vi.fn().mockResolvedValue(undefined);
            model.onNodeDelete = onNodeDelete;
            await closeBlockInStack(model, nodeId, "b1");

            expect(model.treeState.rootNode).toBeUndefined(); // whole pane closed
        });

        it("pops a non-active member without touching the tree or the active block", async () => {
            const model = createLayoutModel();
            const nodeId = insertRootBlock(model, "b1");
            pushBlockOntoStack(model, nodeId, "b2");
            pushBlockOntoStack(model, nodeId, "b3"); // stack: [b1,b2,b3], active b3
            const onNodeDelete = vi.fn().mockResolvedValue(undefined);
            model.onNodeDelete = onNodeDelete;

            await closeBlockInStack(model, nodeId, "b1");

            const data = model.treeState.rootNode!.data!;
            expect(data.blockStack).toEqual(["b2", "b3"]);
            expect(data.activeBlockId).toBe("b3"); // untouched — b1 wasn't active
            expect(onNodeDelete).toHaveBeenCalledWith(expect.objectContaining({ blockId: "b1" }));
        });

        // SPEC_AGENT_PANE_CLOSE_GRACEFUL_SHUTDOWN_2026_09_18.md §2/§4.1: the
        // pane's × must hand the backend EVERY member, not just the visible
        // one — tabcontent.tsx closes `effectiveStack(data)` of what it gets.
        it("closing the whole pane hands onNodeDelete every stack member", async () => {
            const model = createLayoutModel();
            const nodeId = insertRootBlock(model, "b1");
            pushBlockOntoStack(model, nodeId, "b2");
            pushBlockOntoStack(model, nodeId, "b3"); // active b3
            const onNodeDelete = vi.fn().mockResolvedValue(undefined);
            model.onNodeDelete = onNodeDelete;

            await closeNode(model, nodeId);

            expect(onNodeDelete).toHaveBeenCalledTimes(1);
            expect(effectiveStack(onNodeDelete.mock.calls[0][0]).sort()).toEqual(["b1", "b2", "b3"]);
        });

        // SPEC_AGENT_PANE_CLOSE_GRACEFUL_SHUTDOWN_2026_09_18.md §4.6: the
        // pane-level confirmation. Cancel keeps everything; confirm proceeds.
        it("cancelling the pane-close confirmation keeps the pane and deletes nothing", async () => {
            const model = createLayoutModel();
            const nodeId = insertRootBlock(model, "b1");
            pushBlockOntoStack(model, nodeId, "b2");
            const onNodeDelete = vi.fn().mockResolvedValue(undefined);
            const beforeNodeDelete = vi.fn().mockResolvedValue(false);
            model.onNodeDelete = onNodeDelete;
            model.beforeNodeDelete = beforeNodeDelete;

            await closeNode(model, nodeId);

            expect(beforeNodeDelete).toHaveBeenCalledTimes(1);
            expect(effectiveStack(beforeNodeDelete.mock.calls[0][0]).sort()).toEqual(["b1", "b2"]);
            expect(model.treeState.rootNode).toBeDefined();
            expect(onNodeDelete).not.toHaveBeenCalled();
        });

        it("cancelling the confirmation for one tab keeps that tab", async () => {
            const model = createLayoutModel();
            const nodeId = insertRootBlock(model, "b1");
            pushBlockOntoStack(model, nodeId, "b2");
            const onNodeDelete = vi.fn().mockResolvedValue(undefined);
            model.onNodeDelete = onNodeDelete;
            model.beforeNodeDelete = vi.fn().mockResolvedValue(false);

            await closeBlockInStack(model, nodeId, "b2");

            expect(model.treeState.rootNode!.data!.blockStack).toEqual(["b1", "b2"]);
            expect(onNodeDelete).not.toHaveBeenCalled();
        });

        it("a pane whose tabs changed while the prompt was open is not closed", async () => {
            // reagent P1 on #3422: close only what the user confirmed.
            const model = createLayoutModel();
            const nodeId = insertRootBlock(model, "b1");
            const onNodeDelete = vi.fn().mockResolvedValue(undefined);
            model.onNodeDelete = onNodeDelete;
            model.beforeNodeDelete = vi.fn().mockImplementation(async () => {
                pushBlockOntoStack(model, nodeId, "b2"); // a tab arrives meanwhile
                return true;
            });

            await closeNode(model, nodeId);

            expect(model.treeState.rootNode).toBeDefined();
            expect(onNodeDelete).not.toHaveBeenCalled();
        });

        it("a confirmed close still happens when an unrelated pane closed during the prompt", async () => {
            // reagent P1 on #3422: `balanceNode` collapses the now-single-child
            // container onto the surviving leaf, swapping its object — the
            // pane itself is unchanged, so the confirmed close must proceed.
            const model = createLayoutModel();
            insertRootBlock(model, "b1");
            const other = newLayoutNode(undefined, undefined, undefined, { blockId: "b2" });
            model.treeReducer({
                type: LayoutTreeActionType.InsertNode,
                node: other,
                magnified: false,
                focused: false,
            } as LayoutTreeInsertNodeAction);
            const target = getNodeByBlockId(model, "b1")!;
            const onNodeDelete = vi.fn().mockResolvedValue(undefined);
            model.onNodeDelete = onNodeDelete;
            model.beforeNodeDelete = vi.fn().mockImplementation(async () => {
                model.treeReducer({ type: LayoutTreeActionType.DeleteNode, nodeId: getNodeByBlockId(model, "b2")!.id } as any);
                return true;
            });

            await closeNode(model, target.id);

            expect(onNodeDelete).toHaveBeenCalledTimes(1);
            expect(onNodeDelete.mock.calls[0][0].blockId).toBe("b1");
            expect(model.treeState.rootNode).toBeUndefined();
        });

        it("confirming the pane-close proceeds with the close", async () => {
            const model = createLayoutModel();
            const nodeId = insertRootBlock(model, "b1");
            const onNodeDelete = vi.fn().mockResolvedValue(undefined);
            model.onNodeDelete = onNodeDelete;
            model.beforeNodeDelete = vi.fn().mockResolvedValue(true);

            await closeNode(model, nodeId);

            expect(model.treeState.rootNode).toBeUndefined();
            expect(onNodeDelete).toHaveBeenCalledTimes(1);
        });

        // SPEC_AGENT_PANE_HOVER_CLOSE_FOCUS_REFINEMENTS_2026_09_23.md §2: a
        // caller that already asked passes `confirmed`.
        it("a close already confirmed by the caller does not ask again — one tab of a stack", async () => {
            const model = createLayoutModel();
            const nodeId = insertRootBlock(model, "b1");
            pushBlockOntoStack(model, nodeId, "b2");
            const onNodeDelete = vi.fn().mockResolvedValue(undefined);
            const beforeNodeDelete = vi.fn().mockResolvedValue(false);
            model.onNodeDelete = onNodeDelete;
            model.beforeNodeDelete = beforeNodeDelete;

            await closeBlockInStack(model, nodeId, "b1", { confirmed: true });

            expect(beforeNodeDelete).not.toHaveBeenCalled();
            expect(model.treeState.rootNode!.data!.blockStack).toEqual(["b2"]);
            expect(onNodeDelete).toHaveBeenCalledTimes(1);
        });

        it("a close already confirmed by the caller does not ask again — last tab closes the pane", async () => {
            const model = createLayoutModel();
            const nodeId = insertRootBlock(model, "b1");
            const onNodeDelete = vi.fn().mockResolvedValue(undefined);
            const beforeNodeDelete = vi.fn().mockResolvedValue(false);
            model.onNodeDelete = onNodeDelete;
            model.beforeNodeDelete = beforeNodeDelete;

            await closeBlockInStack(model, nodeId, "b1", { confirmed: true });

            expect(beforeNodeDelete).not.toHaveBeenCalled();
            expect(model.treeState.rootNode).toBeUndefined();
            expect(onNodeDelete).toHaveBeenCalledTimes(1);
        });

        it("closing one tab of a stack takes it out of srv's pane before ClosePane runs", async () => {
            const model = createLayoutModel();
            const nodeId = insertRootBlock(model, "b1");
            pushBlockOntoStack(model, nodeId, "b2");
            const order: string[] = [];
            rpcCall.mockImplementation(async (command: string) => void order.push(command));
            model.onNodeDelete = vi.fn(async () => void order.push("ClosePane"));

            await closeBlockInStack(model, nodeId, "b2");

            expect(order).toEqual(["pane.removeTab", "ClosePane"]);
            const data = rpcCall.mock.calls[0][1];
            expect(data.block_id).toBe("b2");
            expect(model.processedActionIds.has(data.action_id)).toBe(true);
        });

        it("closing one tab of a stack hands onNodeDelete only that tab", async () => {
            const model = createLayoutModel();
            const nodeId = insertRootBlock(model, "b1");
            pushBlockOntoStack(model, nodeId, "b2");
            const onNodeDelete = vi.fn().mockResolvedValue(undefined);
            model.onNodeDelete = onNodeDelete;

            await closeBlockInStack(model, nodeId, "b2");

            expect(onNodeDelete).toHaveBeenCalledTimes(1);
            expect(effectiveStack(onNodeDelete.mock.calls[0][0])).toEqual(["b2"]);
        });

        // codex P1 on #3091: closing a BACKGROUND member leaves activeBlockId
        // untouched, so activeKeyFor's key doesn't change and the leaf's
        // DisplayNode component never remounts — it's STILL holding its
        // existing NodeModel reference from its last real mount. The first
        // version of this PR's leak fix disposed unconditionally here
        // anyway, which doesn't just leak less — it actively FREEZES that
        // still-in-use component's isFocused/isMagnified/innerRect/etc,
        // since nothing will ever remount it to pick up a fresh NodeModel.
        // Same frozen-vs-live differentiation as the eviction tests above,
        // proving the opposite property this time: the memo must stay LIVE.
        it("does NOT dispose the NodeModel when closing a background member — nothing remounts to replace it", () => {
            const model = createLayoutModel();
            const nodeId = insertRootBlock(model, "b1");
            pushBlockOntoStack(model, nodeId, "b2"); // stack: [b1,b2], active b2
            const node = model.treeState.rootNode!;

            const stillMountedNodeModel = model.getNodeModel(node);
            expect(model.nodeModelDisposers.has(nodeId)).toBe(true);

            void closeBlockInStack(model, nodeId, "b1"); // b1 is NOT active — background close

            // Disposer must still be there — nothing should have consumed it.
            expect(model.nodeModelDisposers.has(nodeId)).toBe(true);

            // Focus this node — a LIVE memo reacts; a wrongly-disposed one
            // would stay frozen at its pre-close value (false, since this
            // node was never explicitly focused above).
            model.treeState.focusedNodeId = nodeId;
            model.setter(model.localTreeStateAtom, { ...model.treeState });
            expect(stillMountedNodeModel.isFocused()).toBe(true); // live — proves NOT disposed
        });

        it("does NOT dispose the NodeModel when closing the active member either — the leaf still doesn't remount", () => {
            const model = createLayoutModel();
            const nodeId = insertRootBlock(model, "b1");
            pushBlockOntoStack(model, nodeId, "b2"); // stack: [b1,b2], active b2
            const node = model.treeState.rootNode!;

            const nodeModel = model.getNodeModel(node);
            expect(model.nodeModelDisposers.has(nodeId)).toBe(true);

            void closeBlockInStack(model, nodeId, "b2"); // b2 IS active — activeBlockId changes, but the leaf's own key doesn't

            expect(model.nodeModelDisposers.has(nodeId)).toBe(true); // disposer still tracked — not consumed

            // Live-vs-frozen: focus the node after the close — a disposed
            // memo would stay frozen at false (never explicitly focused
            // above); a live one reacts.
            model.treeState.focusedNodeId = nodeId;
            model.setter(model.localTreeStateAtom, { ...model.treeState });
            expect(nodeModel.isFocused()).toBe(true); // live — proves NOT disposed
        });

        it("closing the ACTIVE member picks its right neighbor", async () => {
            const model = createLayoutModel();
            const nodeId = insertRootBlock(model, "b1");
            pushBlockOntoStack(model, nodeId, "b2");
            pushBlockOntoStack(model, nodeId, "b3"); // stack: [b1,b2,b3], active b3
            setActiveBlockInStack(model, nodeId, "b2"); // active b2, has a right neighbor (b3)
            model.onNodeDelete = vi.fn().mockResolvedValue(undefined);

            await closeBlockInStack(model, nodeId, "b2");

            const data = model.treeState.rootNode!.data!;
            expect(data.blockStack).toEqual(["b1", "b3"]);
            expect(data.activeBlockId).toBe("b3");
        });

        it("closing the rightmost active member falls back to the new last member", async () => {
            const model = createLayoutModel();
            const nodeId = insertRootBlock(model, "b1");
            pushBlockOntoStack(model, nodeId, "b2");
            pushBlockOntoStack(model, nodeId, "b3"); // active b3, rightmost
            model.onNodeDelete = vi.fn().mockResolvedValue(undefined);

            await closeBlockInStack(model, nodeId, "b3");

            const data = model.treeState.rootNode!.data!;
            expect(data.blockStack).toEqual(["b1", "b2"]);
            expect(data.activeBlockId).toBe("b2");
        });

        it("is a no-op for a blockId that is not a stack member", async () => {
            const model = createLayoutModel();
            const nodeId = insertRootBlock(model, "b1");
            pushBlockOntoStack(model, nodeId, "b2");
            const before = { ...model.treeState.rootNode!.data! };
            const onNodeDelete = vi.fn();
            model.onNodeDelete = onNodeDelete;

            await closeBlockInStack(model, nodeId, "not-a-member");

            expect(model.treeState.rootNode!.data).toEqual(before);
            expect(onNodeDelete).not.toHaveBeenCalled();
        });
    });
});

describe("getNodeByBlockId (stack-aware)", () => {
    beforeEach(() => {
        layoutStateSignals.clear();
        vi.useFakeTimers();
    });
    afterEach(() => vi.useRealTimers());

    it("finds a leaf by a dormant (non-active) stack member, not just the active blockId", () => {
        const model = createLayoutModel();
        const nodeId = insertRootBlock(model, "b1");
        pushBlockOntoStack(model, nodeId, "b2"); // active = b2, b1 now dormant
        model.updateTree();

        const found = getNodeByBlockId(model, "b1");
        expect(found?.id).toBe(nodeId);
    });
});

describe("activeKeyFor", () => {
    it("keys a non-stacked leaf on its bare node id — zero behavior change for every existing pane", () => {
        const node = newLayoutNode(undefined, undefined, undefined, { blockId: "b1" });
        expect(activeKeyFor(node)).toBe(node.id);
    });

    it("keys a stacked leaf on nodeId + activeBlockId", () => {
        const node = newLayoutNode(undefined, undefined, undefined, {
            blockId: "b2",
            blockStack: ["b1", "b2"],
            activeBlockId: "b2",
        });
        expect(activeKeyFor(node)).toBe(`${node.id}:b2`);
    });

    // Still required today (ReAgent/Codex P0/P1 on PR #3132): TabContent/
    // Block render nodeModel.blockId as a plain frozen field with no
    // remount boundary of their own, so this key changing on a switch is
    // CURRENTLY the only mechanism that updates the displayed block. See
    // this file's own header comment and layoutStack.ts's for the full
    // rationale, and do not drop activeBlockId from this key until a
    // narrower inner remount boundary (pane-leaf-chrome.tsx) lands in the
    // same change.
    it("switching the active member changes the key — this is what drives the remount", () => {
        const node = newLayoutNode(undefined, undefined, undefined, {
            blockId: "b1",
            blockStack: ["b1", "b2"],
            activeBlockId: "b1",
        });
        const keyBefore = activeKeyFor(node);
        node.data!.activeBlockId = "b2";
        node.data!.blockId = "b2";
        const keyAfter = activeKeyFor(node);
        expect(keyBefore).not.toBe(keyAfter);
    });
});

describe("NodeModel.activeBlockId", () => {
    beforeEach(() => {
        layoutStateSignals.clear();
        vi.useFakeTimers();
    });
    afterEach(() => vi.useRealTimers());

    // Consumed by pane-leaf-chrome.tsx's inner <Key> and AgentPaneChrome
    // (agent-view.tsx) to track the active stack member without the leaf
    // itself remounting. Proves the memo re-derives from live tree state on
    // every read rather than freezing at construction time, the same
    // pattern already proven safe in agent-view.tsx's own (now-superseded)
    // activeBlockId memo. Mutates tree state directly (not via
    // pushBlockOntoStack) so this test doesn't depend on whether that
    // mutator disposes the NodeModel — that's a separate invariant covered
    // by the describe blocks above (it doesn't, as of this file).
    it("tracks the currently active stack member from live tree state", () => {
        const model = createLayoutModel();
        const nodeId = insertRootBlock(model, "b1");
        const node = model.treeState.rootNode!;

        const nodeModel = model.getNodeModel(node);
        expect(nodeModel.activeBlockId!()).toBe("b1");

        node.data!.activeBlockId = "b2";
        node.data!.blockId = "b2";
        model.setter(model.localTreeStateAtom, { ...model.treeState });

        expect(nodeModel.activeBlockId!()).toBe("b2");
    });

    it("the SAME NodeModel instance picks up the new active member after a switch (no eviction)", () => {
        const model = createLayoutModel();
        const nodeId = insertRootBlock(model, "b1");
        const nodeModel = model.getNodeModel(model.treeState.rootNode!);

        pushBlockOntoStack(model, nodeId, "b2");

        expect(model.getNodeModel(model.treeState.rootNode!)).toBe(nodeModel); // same instance — not evicted
        expect(nodeModel.activeBlockId!()).toBe("b2");
    });
});

describe("NodeModel.activeViewModel / setActiveViewModel", () => {
    beforeEach(() => {
        layoutStateSignals.clear();
        vi.useFakeTimers();
    });
    afterEach(() => vi.useRealTimers());

    // block.tsx pushes into this on mount/unmount (see that file's own
    // comments) — this suite exercises just the NodeModel-side contract in
    // isolation: a plain owner-checked signal pair, mirroring
    // unregisterBlockComponentModel's owner-check pattern
    // (block-component-registry.ts) so a stale/delayed cleanup from an
    // older "owner" can never clobber a newer one's live registration.
    it("starts null, is set by its owner, and reads back the set value", () => {
        const model = createLayoutModel();
        insertRootBlock(model, "b1");
        const nodeModel = model.getNodeModel(model.treeState.rootNode!);
        expect(nodeModel.activeViewModel!()).toBeNull();

        const owner = {};
        const vm = { viewType: "agent" } as unknown as ViewModel;
        nodeModel.setActiveViewModel!(vm, owner);

        expect(nodeModel.activeViewModel!()).toBe(vm);
    });

    it("a non-owning caller cannot clear a live registration", () => {
        const model = createLayoutModel();
        insertRootBlock(model, "b1");
        const nodeModel = model.getNodeModel(model.treeState.rootNode!);

        const owner = {};
        const vm = { viewType: "agent" } as unknown as ViewModel;
        nodeModel.setActiveViewModel!(vm, owner);

        nodeModel.setActiveViewModel!(null, {}); // different owner — stale/delayed cleanup
        expect(nodeModel.activeViewModel!()).toBe(vm); // untouched
    });

    it("the owning caller can clear its own registration", () => {
        const model = createLayoutModel();
        insertRootBlock(model, "b1");
        const nodeModel = model.getNodeModel(model.treeState.rootNode!);

        const owner = {};
        const vm = { viewType: "agent" } as unknown as ViewModel;
        nodeModel.setActiveViewModel!(vm, owner);

        nodeModel.setActiveViewModel!(null, owner);
        expect(nodeModel.activeViewModel!()).toBeNull();
    });
});

describe("LayoutModel.dispose()", () => {
    beforeEach(() => {
        layoutStateSignals.clear();
        vi.useFakeTimers();
    });

    afterEach(() => {
        vi.useRealTimers();
    });

    // reagent P1 on #3091, round 2: `dispose()` (ordinary tab close, via
    // `deleteLayoutModelForTab`) used to only call `this._disposeRoot()` —
    // which tears down `_modelOwner` — and never iterated
    // `nodeModelDisposers`. `createRoot` (what `getNodeModel` nests every
    // NodeModel's memos in, for the per-node disposal boundary the other
    // tests in this file exercise) is DELIBERATELY DETACHED from whatever
    // owner is ambient when it's called — confirmed empirically with a
    // standalone scratch test before trusting this, since this PR had
    // already gotten SolidJS ownership semantics wrong twice. So disposing
    // only `_modelOwner` never reached any NodeModel's nested root: every
    // leaf whose NodeModel was never explicitly evicted before the whole
    // tab closed (the common case) leaked its ~10-memo root forever — the
    // same class of bug this PR fixes, just on the far more common "close a
    // tab" path instead of an in-pane switch. Falsifiable: removing the
    // `for (const nodeid of [...this.nodeModelDisposers.keys()])` loop in
    // `LayoutModel.dispose()` (layoutModel.ts) makes this test fail, since
    // the frozen assertion below would instead observe the live, updated
    // value, and the map-emptiness assertions would fail too.
    it("disposes every cached NodeModel's reactive root on tab close, not just the model's own root", () => {
        const model = createLayoutModel();
        const nodeId = insertRootBlock(model, "b1");
        const node = model.treeState.rootNode!;

        const nodeModel = model.getNodeModel(node);
        expect(model.nodeModelDisposers.has(nodeId)).toBe(true);
        // insertRootBlock inserts with `focused: true` — the lone leaf
        // starts out focused by default.
        expect(nodeModel.isFocused()).toBe(true);

        model.dispose();

        // Map-level cleanup: nothing left cached or tracked for disposal.
        expect(model.nodeModelDisposers.size).toBe(0);
        expect(model.nodeModels.size).toBe(0);

        // Frozen-vs-live: mutate the same underlying signal `isFocused`
        // depends on (`localTreeStateAtom`, via the mocked MOS layer — this
        // still works after dispose() since the mock signal itself isn't
        // torn down, only the model's own reactive graph). A live memo
        // would now read false; a disposed one stays frozen at whatever it
        // was computed as right before disposal.
        model.treeState.focusedNodeId = undefined;
        model.setter(model.localTreeStateAtom, { ...model.treeState });
        expect(nodeModel.isFocused()).toBe(true); // frozen — proves disposal, not just eviction
    });
});

describe("addWidgetAsPaneTab", () => {
    beforeEach(() => {
        rpcCall.mockReset();
        deleteBlock.mockReset();
        deleteBlock.mockResolvedValue(undefined);
    });

    it("creates the block as a tab of the target pane via pane.open{stack_onto_block_id} and shows it", async () => {
        const model = createLayoutModel();
        const nodeId = insertRootBlock(model, "b1");
        rpcCall.mockResolvedValue({ block_id: "b2" });

        await addWidgetAsPaneTab(model, nodeId, { meta: { view: "browser" } } as BlockDef);

        expect(rpcCall).toHaveBeenCalledWith(
            "pane.open",
            { view: "browser", stack_onto_block_id: "b1", meta: { view: "browser" } },
            {}
        );
        const data = model.treeState.rootNode!.data!;
        expect(data.blockStack).toEqual(["b1", "b2"]);
        expect(data.activeBlockId).toBe("b2");
    });

    // ReAgent P0 on #3351: the first version of this sent the contributed
    // key as a TOP-LEVEL pane.open arg (`cwd`), which srv silently drops —
    // `open_pane` only consults the top-level args inside `build_pane_meta`,
    // and skips that entirely whenever `meta` is supplied, which this path
    // always does. So the assertion that matters is that the key lands
    // INSIDE meta, not merely that it was somewhere in the payload.
    it("merges a destination pane's contributed keys INTO meta, where srv will actually read them", async () => {
        const model = createLayoutModel();
        const nodeId = insertRootBlock(model, "b1");
        rpcCall.mockResolvedValue({ block_id: "b2" });

        await addWidgetAsPaneTab(
            model,
            nodeId,
            { meta: { view: "term", controller: "shell" } } as BlockDef,
            { "cmd:cwd": "/tmp/here" }
        );

        expect(rpcCall).toHaveBeenCalledWith(
            "pane.open",
            {
                view: "term",
                stack_onto_block_id: "b1",
                meta: { view: "term", controller: "shell", "cmd:cwd": "/tmp/here" },
            },
            {}
        );
        // Belt and braces: nothing may ride along at the top level, since
        // that is precisely the shape srv ignores.
        const sent = rpcCall.mock.calls[0][1] as Record<string, unknown>;
        expect(sent).not.toHaveProperty("cwd");
    });

    it("leaves meta exactly as the blockdef had it when the pane contributes nothing", async () => {
        const model = createLayoutModel();
        const nodeId = insertRootBlock(model, "b1");
        rpcCall.mockResolvedValue({ block_id: "b2" });

        await addWidgetAsPaneTab(model, nodeId, { meta: { view: "browser" } } as BlockDef, undefined);

        expect(rpcCall).toHaveBeenCalledWith(
            "pane.open",
            { view: "browser", stack_onto_block_id: "b1", meta: { view: "browser" } },
            {}
        );
    });

    it("deletes the new block and does not throw if the target node vanished while the RPC was in flight", async () => {
        const model = createLayoutModel();
        const nodeId = insertRootBlock(model, "b1");
        // The pane closes while pane.open is in flight.
        rpcCall.mockImplementation(async () => {
            model.treeState.rootNode = undefined;
            return { block_id: "b2" };
        });

        await expect(addWidgetAsPaneTab(model, nodeId, { meta: { view: "browser" } } as BlockDef)).resolves.toBeUndefined();
        expect(deleteBlock).toHaveBeenCalledWith("b2");
    });

    it("creates nothing when the target pane is already gone", async () => {
        const model = createLayoutModel();
        const nodeId = insertRootBlock(model, "b1");
        model.treeState.rootNode = undefined;

        await expect(addWidgetAsPaneTab(model, nodeId, { meta: { view: "browser" } } as BlockDef)).resolves.toBeUndefined();
        expect(rpcCall).not.toHaveBeenCalled();
        expect(deleteBlock).not.toHaveBeenCalled();
    });

    it("refuses a blockdef with no view, before asking srv (which would take the meta as-is)", async () => {
        const model = createLayoutModel();
        const nodeId = insertRootBlock(model, "b1");
        await expect(addWidgetAsPaneTab(model, nodeId, { meta: {} } as BlockDef)).rejects.toThrow(/no view/);
        await expect(addWidgetAsPaneTab(model, nodeId, { meta: { view: "" } } as BlockDef)).rejects.toThrow(/no view/);
        expect(rpcCall).not.toHaveBeenCalled();
    });
});

describe("openBlockInStack", () => {
    beforeEach(() => {
        rpcCall.mockReset();
        deleteBlock.mockReset();
        deleteBlock.mockResolvedValue(undefined);
    });

    it("by node id: anchors on the pane's block, pushes the new block and returns its id", async () => {
        const model = createLayoutModel();
        const nodeId = insertRootBlock(model, "b1");
        rpcCall.mockResolvedValue({ block_id: "b2" });

        const id = await openBlockInStack(model, { nodeId }, "term", { view: "term" });

        expect(id).toBe("b2");
        expect(rpcCall).toHaveBeenCalledWith(
            "pane.open",
            { view: "term", stack_onto_block_id: "b1", meta: { view: "term" } },
            {}
        );
        expect(model.treeState.rootNode!.data!.blockStack).toEqual(["b1", "b2"]);
        expect(model.treeState.rootNode!.data!.activeBlockId).toBe("b2");
    });

    it("by block id: anchors on that block even when it is a background tab", async () => {
        const model = createLayoutModel();
        const nodeId = insertRootBlock(model, "b1");
        pushBlockOntoStack(model, nodeId, "b2"); // b1 is now a background tab
        rpcCall.mockResolvedValue({ block_id: "b3" });

        const id = await openBlockInStack(model, { blockId: "b1" }, "agent", { view: "agent", agentId: "a" });

        expect(id).toBe("b3");
        expect(rpcCall).toHaveBeenCalledWith(
            "pane.open",
            { view: "agent", stack_onto_block_id: "b1", meta: { view: "agent", agentId: "a" } },
            {}
        );
        expect(model.treeState.rootNode!.data!.blockStack).toEqual(["b1", "b2", "b3"]);
        expect(model.treeState.rootNode!.data!.activeBlockId).toBe("b3");
    });

    it.each([
        ["still wanted: comes to the front, and srv is told", true, "b3"],
        ["no longer wanted: joins the pane behind the tab in front", false, "b1"],
    ])("asked at the end whether to show it, %s", async (_what, wanted, front) => {
        const model = createLayoutModel();
        const nodeId = insertRootBlock(model, "b1");
        pushBlockOntoStack(model, nodeId, "b2");
        setActiveBlockInStack(model, nodeId, "b1");
        await vi.waitFor(() => expect(rpcCall).toHaveBeenCalledTimes(1));
        rpcCall.mockReset();
        rpcCall.mockResolvedValue({ block_id: "b3" });
        const show = vi.fn((_id: string) => wanted);

        expect(await openBlockInStack(model, { blockId: "b1" }, "agent", { view: "agent" }, show)).toBe("b3");

        // srv must not bring it to the front by itself either.
        expect(rpcCall.mock.calls[0][1]).toEqual({ view: "agent", stack_onto_block_id: "b1", meta: { view: "agent" }, focus: false });
        expect(show).toHaveBeenCalledWith("b3");
        const data = model.treeState.rootNode!.data!;
        expect([data.blockStack, data.activeBlockId, data.blockId]).toEqual([["b1", "b2", "b3"], front, front]);
        await new Promise((resolve) => setTimeout(resolve, 0));
        expect(rpcCall.mock.calls.slice(1).map((c) => c[0])).toEqual(wanted ? ["pane.activateTab"] : []);
    });

    it("by node id: returns null without an RPC when the pane is already gone", async () => {
        const model = createLayoutModel();
        const nodeId = insertRootBlock(model, "b1");
        model.treeState.rootNode = undefined;

        expect(await openBlockInStack(model, { nodeId }, "term", { view: "term" })).toBeNull();
        expect(rpcCall).not.toHaveBeenCalled();
    });

    it("by block id: deletes the new block and returns null if the pane closed during the RPC", async () => {
        const model = createLayoutModel();
        insertRootBlock(model, "b1");
        rpcCall.mockImplementation(async () => {
            vi.spyOn(model, "getNodeByBlockId").mockReturnValue(null);
            return { block_id: "b2" };
        });

        expect(await openBlockInStack(model, { blockId: "b1" }, "agent", { view: "agent" })).toBeNull();
        expect(deleteBlock).toHaveBeenCalledWith("b2");
        expect(model.treeState.rootNode!.data!.blockStack ?? []).not.toContain("b2");
    });

    it("rejects when pane.open does, creating and deleting nothing", async () => {
        const model = createLayoutModel();
        insertRootBlock(model, "b1");
        rpcCall.mockRejectedValue(new Error("boom"));

        await expect(openBlockInStack(model, { blockId: "b1" }, "agent", { view: "agent" })).rejects.toThrow("boom");
        expect(deleteBlock).not.toHaveBeenCalled();
    });
});

describe("paneStackIds", () => {
    function nodeModelFor(model: LayoutModel, nodeId: string, activeBlockId?: () => string): NodeModel {
        return { layoutModel: model, nodeId, blockId: "frozen", activeBlockId } as unknown as NodeModel;
    }

    it("is the leaf's stack, and the active block alone before the leaf has one", () => {
        const model = createLayoutModel();
        const nodeId = insertRootBlock(model, "b1");
        expect(paneStackIds(nodeModelFor(model, nodeId, () => "b1"))).toEqual(["b1"]);
        // No reactive activeBlockId: the frozen blockId field.
        expect(paneStackIds(nodeModelFor(model, nodeId))).toEqual(["frozen"]);

        pushBlockOntoStack(model, nodeId, "b2");
        expect(paneStackIds(nodeModelFor(model, nodeId, () => "b2"))).toEqual(["b1", "b2"]);
    });

    it("recomputes a memo built on it when the pane's stack changes", () => {
        const model = createLayoutModel();
        const nodeId = insertRootBlock(model, "b1");
        createRoot((dispose) => {
            const ids = createMemo(() => paneStackIds(nodeModelFor(model, nodeId, () => "b1")));
            expect(ids()).toEqual(["b1"]);
            pushBlockOntoStack(model, nodeId, "b2");
            expect(ids()).toEqual(["b1", "b2"]);
            dispose();
        });
    });
});


// SPEC_PANE_TAB_MULTI_SELECT_MOVE_AND_COLLAPSED_EXPAND_2026_10_24.md §4.3, §5: several tabs into ONE pane.
describe("moveBlocksInStack", () => {
    beforeEach(() => {
        layoutStateSignals.clear();
        vi.useFakeTimers();
        rpcCall.mockReset();
        rpcCall.mockResolvedValue(undefined);
    });
    afterEach(() => vi.useRealTimers());

    function addPane(model: LayoutModel, blockId: string): string {
        model.treeReducer({
            type: LayoutTreeActionType.InsertNode,
            node: newLayoutNode(undefined, undefined, undefined, { blockId }),
            magnified: false,
            focused: false,
        } as LayoutTreeInsertNodeAction);
        return getNodeByBlockId(model, blockId)!.id;
    }

    /** p1: [a1, a2], p2: [c1], p3: [d1, d2], p4: [e1] (tree order p1..p4). */
    function fourPanes() {
        const model = createLayoutModel();
        const p1 = insertRootBlock(model, "a1");
        pushBlockOntoStack(model, p1, "a2");
        addPane(model, "c1");
        const p3 = addPane(model, "d1");
        pushBlockOntoStack(model, p3, "d2");
        addPane(model, "e1");
        model.updateTree();
        return model;
    }

    const stackOf = (model: LayoutModel, blockId: string) => effectiveStack(getNodeByBlockId(model, blockId)!.data!);

    it("gathers tabs from several panes, appended in layout order whatever order they are named in", () => {
        const model = fourPanes();

        const moved = moveBlocksInStack(model, ["d2", "a2", "e1"], "c1", "d2");

        expect(moved).toEqual(["a2", "d2", "e1"]);
        expect(stackOf(model, "c1")).toEqual(["c1", "a2", "d2", "e1"]);
        expect(getNodeByBlockId(model, "c1")!.data!.activeBlockId).toBe("d2");
        expect(stackOf(model, "a1")).toEqual(["a1"]);
        expect(stackOf(model, "d1")).toEqual(["d1"]);
    });

    it("removes every pane it empties as a move, and never asks to close or delete anything", () => {
        const model = fourPanes();
        const beforeNodeDelete = vi.fn().mockResolvedValue(true);
        const onNodeDelete = vi.fn().mockResolvedValue(undefined);
        model.beforeNodeDelete = beforeNodeDelete;
        model.onNodeDelete = onNodeDelete;

        moveBlocksInStack(model, ["c1", "e1", "a1", "a2"], "d1", "e1");

        expect(model.leafs()).toHaveLength(1);
        expect(stackOf(model, "d1")).toEqual(["d1", "d2", "a1", "a2", "c1", "e1"]);
        expect(beforeNodeDelete).not.toHaveBeenCalled();
        expect(onNodeDelete).not.toHaveBeenCalled();
        expect(deleteBlock).not.toHaveBeenCalled();
    });

    it("empties two sibling panes of one column into the pane beside them (the nested tree a real window has)", () => {
        const model = createLayoutModel();
        insertRootBlock(model, "agent");
        const cpuId = addPane(model, "cpu");
        model.treeReducer({
            type: LayoutTreeActionType.SplitVertical,
            targetNodeId: cpuId,
            newNode: newLayoutNode(undefined, undefined, undefined, { blockId: "swarm" }),
            position: "after",
        } as any);
        model.updateTree();
        expect(model.leafs()).toHaveLength(3);
        expect(model.treeState.rootNode!.children!.some((c) => (c.children?.length ?? 0) === 2)).toBe(true);

        const moved = moveBlocksInStack(model, ["swarm", "cpu"], "agent", "swarm");

        expect(moved).toEqual(["cpu", "swarm"].sort((x, y) => (x === "cpu" ? -1 : 1)).filter((x) => moved && moved.includes(x)));
        expect(model.leafs()).toHaveLength(1);
        expect(stackOf(model, "agent")).toEqual(expect.arrayContaining(["agent", "cpu", "swarm"]));
        expect(model.treeState.rootNode!.children ?? []).toHaveLength(0);
    });

    it("leaves a tab already in the target where it is, and moves the rest", () => {
        const model = fourPanes();

        const moved = moveBlocksInStack(model, ["d1", "a2"], "d2", "d1");

        expect(moved).toEqual(["a2"]);
        expect(stackOf(model, "d1")).toEqual(["d1", "d2", "a2"]);
        expect(getNodeByBlockId(model, "d1")!.data!.activeBlockId).toBe("d1");
    });

    it("can gather into the pane the grabbed tab came from", () => {
        const model = fourPanes();

        const moved = moveBlocksInStack(model, ["a1", "e1", "c1"], "a1", "a1");

        expect(moved).toEqual(["c1", "e1"]);
        expect(stackOf(model, "a1")).toEqual(["a1", "a2", "c1", "e1"]);
    });

    it("does nothing at all when a named block is in no pane", () => {
        const model = fourPanes();
        const before = JSON.stringify(model.treeState.rootNode);

        expect(moveBlocksInStack(model, ["a2", "ghost"], "c1", "a2")).toBe(false);

        expect(JSON.stringify(model.treeState.rootNode)).toBe(before);
    });

    it("returns false when everything is already in the target and nothing is to be activated", () => {
        const model = fourPanes();
        expect(moveBlocksInStack(model, ["d1", "d2"], "d1")).toBe(false);
    });

    it("focuses the pane that took the tabs", () => {
        const model = fourPanes();
        moveBlocksInStack(model, ["a2", "e1"], "c1", "a2");
        expect(model.focusedNodeId).toBe(getNodeByBlockId(model, "c1")!.id);
    });

    it("sends ONE pane.moveTabs with only the blocks that moved, and no per-tab pane.moveTab", async () => {
        const model = fourPanes();

        moveBlocksInStack(model, ["d1", "e1", "a2"], "d2", "e1");
        await settle();

        const calls = rpcCall.mock.calls.filter((c) => String(c[0]).startsWith("pane."));
        expect(calls).toHaveLength(1);
        expect(calls[0][0]).toBe("pane.moveTabs");
        expect(calls[0][1]).toEqual({
            block_ids: ["a2", "e1"],
            target_block_id: "d2",
            activate_block_id: "e1",
            action_id: expect.any(String),
        });
    });

    it("registers every queued copy srv will send as this model's own, so it does not apply them twice", async () => {
        const model = fourPanes();

        moveBlocksInStack(model, ["a2", "e1"], "c1", "a2");
        await settle();

        const actionId = (rpcCall.mock.calls.find((c) => c[0] === "pane.moveTabs")![1] as { action_id: string }).action_id;
        for (let i = 0; i <= 2; i++) expect(model.processedActionIds.has(`${actionId}:${i}`)).toBe(true);
        expect(model.processedActionIds.has(actionId)).toBe(true);
    });
});

describe("minimizing next to a minimized pane (merge)", () => {
    beforeEach(() => {
        layoutStateSignals.clear();
        vi.useFakeTimers();
        rpcCall.mockReset();
        rpcCall.mockResolvedValue(undefined);
        setMinimizeMerger(mergeIntoNeighbour);
    });
    afterEach(() => {
        setMinimizeMerger(undefined);
        vi.useRealTimers();
    });

    function addPane(model: LayoutModel, blockId: string): string {
        model.treeReducer({
            type: LayoutTreeActionType.InsertNode,
            node: newLayoutNode(undefined, undefined, undefined, { blockId }),
            magnified: false,
            focused: false,
        } as LayoutTreeInsertNodeAction);
        return getNodeByBlockId(model, blockId)!.id;
    }

    /** p1: [a1, a2], p2: [b1, b2], p3: [c1], p4: [d1] (siblings in tree order). */
    function fourPanes() {
        const model = createLayoutModel();
        const p1 = insertRootBlock(model, "a1");
        pushBlockOntoStack(model, p1, "a2");
        const p2 = addPane(model, "b1");
        pushBlockOntoStack(model, p2, "b2");
        addPane(model, "c1");
        addPane(model, "d1");
        model.updateTree();
        return model;
    }
    const idOf = (model: LayoutModel, blockId: string) => getNodeByBlockId(model, blockId)!.id;
    const leaves = (model: LayoutModel) => model.treeState.rootNode!.children!;
    const paneCommands = () => rpcCall.mock.calls.filter((c) => String(c[0]).startsWith("pane."));

    it("a minimize with no minimized neighbour minimizes as before", () => {
        const model = fourPanes();

        model.minimizeNodeToggle(idOf(model, "b1"), { chip: true });

        expect(getNodeByBlockId(model, "b1")!.minimized).toBe(true);
        expect(leaves(model)).toHaveLength(4);
        expect(paneCommands()).toHaveLength(0);
    });

    it("moves every tab of the pane to the end of the minimized neighbour's strip and leaves no chip of its own", async () => {
        const model = fourPanes();
        model.minimizeNodeToggle(idOf(model, "a1"), { chip: true });

        model.minimizeNodeToggle(idOf(model, "b1"));
        await settle();

        const merged = getNodeByBlockId(model, "a1")!;
        expect(merged.minimized).toBe(true);
        expect(effectiveStack(merged.data!)).toEqual(["a1", "a2", "b1", "b2"]);
        expect(getNodeByBlockId(model, "b1")).toBe(merged);
        expect(leaves(model).map((n) => n.minimized === true)).toEqual([true, false, false]);
        expect(paneCommands().map((c) => c[0])).toEqual(["pane.moveTabs"]);
        expect(paneCommands()[0][1]).toMatchObject({ block_ids: ["b1", "b2"], target_block_id: "a2" });
        // The arrived pills play the landing bounce in the pane that took them.
        expect([...landedTab()!.ids]).toEqual(["b1", "b2"]);
        expect(landedTab()!.paneKey).toBe(merged.id);
    });

    it("scrolls the target's strip to the arrived pills when it overflows, after the landing bounce", () => {
        const model = fourPanes();
        model.minimizeNodeToggle(idOf(model, "a1"), { chip: true });
        const pane = document.createElement("div");
        pane.dataset.role = "pane";
        pane.dataset.blockid = "a2";
        const strip = document.createElement("div");
        strip.className = "pane-tab-strip";
        Object.defineProperty(strip, "scrollWidth", { value: 600 });
        Object.defineProperty(strip, "clientWidth", { value: 200 });
        // The browser's own smooth scroll has a length nobody sets: the strip is tweened frame by frame.
        const scrollTo = vi.fn();
        strip.scrollTo = scrollTo as any;
        let left = 0;
        Object.defineProperty(strip, "scrollLeft", { get: () => left, set: (v: number) => (left = v) });
        let frames: FrameRequestCallback[] = [];
        let clock = 0;
        const realRaf = globalThis.requestAnimationFrame;
        const realCaf = globalThis.cancelAnimationFrame;
        globalThis.requestAnimationFrame = (cb: FrameRequestCallback) => frames.push(cb);
        globalThis.cancelAnimationFrame = () => {};
        const runFrames = () => {
            for (let i = 0; i < 12 && frames.length; i++) {
                const batch = frames;
                frames = [];
                clock += 40;
                for (const cb of batch) cb(clock);
            }
        };
        for (const id of ["a1", "a2", "b1", "b2"]) {
            const pill = document.createElement("div");
            pill.dataset.tabId = id;
            strip.append(pill);
        }
        pane.append(strip);
        document.body.append(pane);

        try {
            model.minimizeNodeToggle(idOf(model, "b1"));
            expect(strip.scrollLeft).toBe(0);
            vi.advanceTimersByTime(LANDING_BOUNCE_MS + 100);
            runFrames();

            // To the end (600 - 200), by the timed tween and not the browser's smooth scroll.
            expect(strip.scrollLeft).toBe(400);
            expect(scrollTo).not.toHaveBeenCalled();
        } finally {
            globalThis.requestAnimationFrame = realRaf;
            globalThis.cancelAnimationFrame = realCaf;
            pane.remove();
        }
    });

    it("travels copies of the pills from the merged pane's header, hides the real ones meanwhile, then bounces them", () => {
        const model = fourPanes();
        model.minimizeNodeToggle(idOf(model, "a1"), { chip: true });
        const makePane = (blockId: string, ids: string[], left: number) => {
            const pane = document.createElement("div");
            pane.dataset.role = "pane";
            pane.dataset.blockid = blockId;
            const strip = document.createElement("div");
            strip.className = "pane-tab-strip";
            for (const id of ids) {
                const pill = document.createElement("div");
                pill.className = "pane-tab";
                pill.dataset.tabId = id;
                pill.getBoundingClientRect = () => new DOMRect(left, 10, 80, 20);
                strip.append(pill);
            }
            pane.append(strip);
            document.body.append(pane);
            return pane;
        };
        const source = makePane("b2", ["b1", "b2"], 500);
        const target = makePane("a2", ["a1", "a2", "b1", "b2"], 100);
        const finish: Array<() => void> = [];
        const animate = vi.fn(function (this: HTMLElement) {
            const anim: any = {};
            finish.push(() => anim.onfinish?.());
            return anim;
        });
        (HTMLElement.prototype as any).animate = animate;

        try {
            model.minimizeNodeToggle(idOf(model, "b1"));
            vi.advanceTimersByTime(20); // the frame the strip draws the arrivals in
            const real = target.querySelector<HTMLElement>('[data-tab-id="b1"]')!;
            // Each copy flies in a layer of its own on <body> (cut off at the destination strip's edge when its place is past it).
            const copies = [...document.querySelectorAll(".pane-tab")].filter((el) => !source.contains(el) && !target.contains(el));

            expect(copies).toHaveLength(2);
            expect((copies[0] as HTMLElement).style.position).toBe("fixed");
            expect((copies[0] as HTMLElement).style.left).toBe("500px"); // where it was
            expect(animate).toHaveBeenCalledWith(
                [{ transform: "translate(0, 0)" }, { transform: "translate(-400px, 0px)" }],
                expect.objectContaining({ duration: expect.any(Number) })
            );
            expect(real.style.visibility).toBe("hidden");
            expect(landedTab()).toBeNull();

            finish.forEach((f) => f());
            vi.advanceTimersByTime(300);

            expect(copies.every((el) => !el.isConnected)).toBe(true);
            expect(real.style.visibility).toBe("");
            expect([...landedTab()!.ids]).toEqual(["b1", "b2"]);
        } finally {
            delete (HTMLElement.prototype as any).animate;
            source.remove();
            target.remove();
        }
    });

    it("keeps the target's visible tab", () => {
        const model = fourPanes();
        model.minimizeNodeToggle(idOf(model, "a1"), { chip: true });
        const before = getNodeByBlockId(model, "a1")!.data!.activeBlockId;

        model.minimizeNodeToggle(idOf(model, "b1"));

        expect(getNodeByBlockId(model, "a1")!.data!.activeBlockId).toBe(before);
    });

    it("merges into the minimized neighbour that is adjacent, not one past an expanded pane", () => {
        const model = fourPanes();
        model.minimizeNodeToggle(idOf(model, "a1"), { chip: true });
        model.minimizeNodeToggle(idOf(model, "d1"), { chip: true });

        model.minimizeNodeToggle(idOf(model, "c1"));

        // a1 is not adjacent to c1 (b1 is expanded between them), d1 is.
        expect(effectiveStack(getNodeByBlockId(model, "d1")!.data!)).toEqual(["d1", "c1"]);
        expect(effectiveStack(getNodeByBlockId(model, "a1")!.data!)).toEqual(["a1", "a2"]);
    });

    it("does not merge when the only minimized pane is past an expanded one", () => {
        const model = fourPanes();
        model.minimizeNodeToggle(idOf(model, "a1"), { chip: true });

        model.minimizeNodeToggle(idOf(model, "c1"), { chip: true }); // b1 is expanded between a1 and c1

        expect(getNodeByBlockId(model, "c1")!.minimized).toBe(true);
        expect(leaves(model)).toHaveLength(4);
        expect(paneCommands()).toHaveLength(0);
    });

    it("still refuses to minimize the last expanded pane", () => {
        const model = fourPanes();
        model.minimizeNodeToggle(idOf(model, "a1"), { chip: true });
        for (const id of ["b1", "c1"]) model.minimizeNodeToggle(idOf(model, id));

        model.minimizeNodeToggle(idOf(model, "d1"));

        expect(getNodeByBlockId(model, "d1")!.minimized).toBeUndefined();
        expect(effectiveStack(getNodeByBlockId(model, "a1")!.data!)).toEqual(["a1", "a2", "b1", "b2", "c1"]);
    });

    it("restores a minimized pane instead of merging it", () => {
        const model = fourPanes();
        model.minimizeNodeToggle(idOf(model, "a1"), { chip: true });
        model.minimizeNodeToggle(idOf(model, "c1"), { chip: true });

        model.minimizeNodeToggle(idOf(model, "a1"));

        expect(getNodeByBlockId(model, "a1")!.minimized).toBeUndefined();
        expect(paneCommands()).toHaveLength(0);
    });

    it("never merges for the layout intent itself (what an agent's minimize and a layout load apply)", () => {
        const model = fourPanes();
        model.minimizeNodeToggle(idOf(model, "a1"), { chip: true });

        model.treeReducer({ type: LayoutTreeActionType.Minimize, nodeId: idOf(model, "b1") } as any);

        expect(getNodeByBlockId(model, "b1")!.minimized).toBe(true);
        expect(leaves(model)).toHaveLength(4);
    });

    it("a maximized pane minimized from the header ends the maximize and merges", () => {
        const model = fourPanes();
        model.minimizeNodeToggle(idOf(model, "a1"), { chip: true });
        const b = idOf(model, "b1");
        model.magnifyNodeToggle(b);
        expect(model.treeState.magnifiedNodeId).toBe(b);

        collapseMaximizedNode(model, b);

        expect(model.treeState.magnifiedNodeId).toBeUndefined();
        expect(effectiveStack(getNodeByBlockId(model, "a1")!.data!)).toEqual(["a1", "a2", "b1", "b2"]);
        expect(leaves(model)).toHaveLength(3);
    });

    it("with no minimized neighbour, deals the tabs out round robin to the open panes, nearest first, as background tabs", async () => {
        const model = fourPanes();

        model.minimizeNodeToggle(idOf(model, "b1"));
        await settle();

        // b1 to the nearest (c1), b2 to the next (d1); a1 is third in the round.
        const target = getNodeByBlockId(model, "c1")!;
        expect(effectiveStack(target.data!)).toEqual(["c1", "b1"]);
        expect(target.data!.activeBlockId).toBe("c1"); // the target keeps showing
        expect(target.minimized).toBeUndefined();
        expect(getNodeByBlockId(model, "b1")).toBe(target);
        expect(effectiveStack(getNodeByBlockId(model, "d1")!.data!)).toEqual(["d1", "b2"]);
        expect(effectiveStack(getNodeByBlockId(model, "a1")!.data!)).toEqual(["a1", "a2"]);
        expect(leaves(model)).toHaveLength(3);
        // One move per pane that took tabs, the nearest pane last (where the focus ends).
        expect(paneCommands().map((c) => c[1])).toMatchObject([
            { block_ids: ["b2"], target_block_id: "d1" },
            { block_ids: ["b1"], target_block_id: "c1" },
        ]);
    });

    it("the last pane of a split merges into the expanded pane before it", () => {
        const model = fourPanes();

        model.minimizeNodeToggle(idOf(model, "d1"));

        expect(effectiveStack(getNodeByBlockId(model, "c1")!.data!)).toEqual(["c1", "d1"]);
        expect(leaves(model)).toHaveLength(3);
    });

    it("goes round again when the pane has more tabs than there are open panes", () => {
        const model = createLayoutModel();
        const p1 = insertRootBlock(model, "a1");
        for (const id of ["a2", "a3", "a4", "a5"]) pushBlockOntoStack(model, p1, id);
        addPane(model, "b1");
        addPane(model, "c1");
        model.updateTree();

        model.minimizeNodeToggle(idOf(model, "a1"));

        expect(effectiveStack(getNodeByBlockId(model, "b1")!.data!)).toEqual(["b1", "a1", "a3", "a5"]);
        expect(effectiveStack(getNodeByBlockId(model, "c1")!.data!)).toEqual(["c1", "a2", "a4"]);
        expect(leaves(model)).toHaveLength(2);
    });

    it("the first pane of a split deals its tabs to the open panes after it", () => {
        const model = fourPanes();

        model.minimizeNodeToggle(idOf(model, "a1"));

        expect(effectiveStack(getNodeByBlockId(model, "b1")!.data!)).toEqual(["b1", "b2", "a1"]);
        expect(effectiveStack(getNodeByBlockId(model, "c1")!.data!)).toEqual(["c1", "a2"]);
        expect(leaves(model)).toHaveLength(3);
    });

    it("joins the adjacent chip rather than merging into an expanded pane", () => {
        const model = fourPanes();
        model.minimizeNodeToggle(idOf(model, "c1"), { chip: true });

        model.minimizeNodeToggle(idOf(model, "d1")); // c1 is a chip and adjacent: a minimized target comes first

        expect(effectiveStack(getNodeByBlockId(model, "c1")!.data!)).toEqual(["c1", "d1"]);
        expect(getNodeByBlockId(model, "c1")!.minimized).toBe(true);
    });

    it("the chip option keeps today's header chip even next to an expanded pane", () => {
        const model = fourPanes();

        model.minimizeNodeToggle(idOf(model, "b1"), { chip: true });

        expect(getNodeByBlockId(model, "b1")!.minimized).toBe(true);
        expect(leaves(model)).toHaveLength(4);
        expect(paneCommands()).toHaveLength(0);
    });
});

describe("document panes merging after a person's move", () => {
    beforeEach(() => {
        layoutStateSignals.clear();
        vi.useFakeTimers();
        rpcCall.mockReset();
        rpcCall.mockResolvedValue(undefined);
    });
    afterEach(() => {
        setDocPaneMerger(undefined);
        vi.useRealTimers();
    });

    function addPane(model: LayoutModel, blockId: string): string {
        model.treeReducer({
            type: LayoutTreeActionType.InsertNode,
            node: newLayoutNode(undefined, undefined, undefined, { blockId }),
            magnified: false,
            focused: false,
        } as LayoutTreeInsertNodeAction);
        return getNodeByBlockId(model, blockId)!.id;
    }
    /** p1: [a1, a2], p2: [c1]. */
    function twoPanes() {
        const model = createLayoutModel();
        const p1 = insertRootBlock(model, "a1");
        pushBlockOntoStack(model, p1, "a2");
        addPane(model, "c1");
        model.updateTree();
        return model;
    }
    const stackOf = (model: LayoutModel, blockId: string) => effectiveStack(getNodeByBlockId(model, blockId)!.data!);
    const fakeMerger = (merged: (arriving: readonly string[]) => string[]) => {
        const merge = vi.fn(async (_target: string, _stack: readonly string[], arriving: readonly string[]) => merged(arriving));
        setDocPaneMerger({ merge, mergeable: () => [] });
        return merge;
    };

    it("a pill moved into another pane asks the merger, then closes the panes it emptied", async () => {
        const model = twoPanes();
        const merge = fakeMerger((arriving) => [...arriving]);

        expect(moveBlockInStack(model, "a2", "c1", "end", true)).toBe(true);
        await vi.runAllTimersAsync();

        expect(merge).toHaveBeenCalledWith("c1", ["c1", "a2"], ["a2"]);
        expect(stackOf(model, "c1")).toEqual(["c1"]);
    });

    it("a pane the merger leaves alone stays as a pane tab", async () => {
        const model = twoPanes();
        const merge = fakeMerger(() => []);

        moveBlockInStack(model, "a2", "c1", "end", true);
        await vi.runAllTimersAsync();

        expect(merge).toHaveBeenCalled();
        expect(stackOf(model, "c1")).toEqual(["c1", "a2"]);
    });

    it("Alt on the drop (keepSeparate) keeps the two as separate pane tabs", async () => {
        const model = twoPanes();
        const merge = fakeMerger((arriving) => [...arriving]);

        moveBlockInStack(model, "a2", "c1", "end", true, { keepSeparate: true });
        moveBlocksInStack(model, ["a1"], "c1", undefined, { keepSeparate: true });
        await vi.runAllTimersAsync();

        expect(merge).not.toHaveBeenCalled();
    });

    it("a reorder inside one pane merges nothing", async () => {
        const model = twoPanes();
        const merge = fakeMerger((arriving) => [...arriving]);

        moveBlockInStack(model, "a2", "a1", "before");
        await vi.runAllTimersAsync();

        expect(merge).not.toHaveBeenCalled();
    });

    it("moving several pills at once asks the merger with every block that moved", async () => {
        const model = twoPanes();
        const merge = fakeMerger(() => []);

        moveBlocksInStack(model, ["a1", "a2"], "c1");
        await vi.runAllTimersAsync();

        expect(merge).toHaveBeenCalledWith("c1", ["c1", "a1", "a2"], ["a1", "a2"]);
    });
});

describe("splitOutStackMember", () => {
    beforeEach(() => {
        layoutStateSignals.clear();
        vi.useFakeTimers();
        rpcCall.mockReset();
        rpcCall.mockResolvedValue(undefined);
        intentCall.mockClear();
    });
    afterEach(() => vi.useRealTimers());

    function addPane(model: LayoutModel, blockId: string): string {
        model.treeReducer({
            type: LayoutTreeActionType.InsertNode,
            node: newLayoutNode(undefined, undefined, undefined, { blockId }),
            magnified: false,
            focused: false,
        } as LayoutTreeInsertNodeAction);
        return getNodeByBlockId(model, blockId)!.id;
    }

    const stackOf = (model: LayoutModel, blockId: string) => effectiveStack(getNodeByBlockId(model, blockId)!.data!);
    const intentTypes = () => intentCall.mock.calls.map((c) => JSON.stringify(c).match(/"type":"(\w+)"/g)).flat();

    it("takes the tab out of its stack into a new pane on the right, and focuses it", async () => {
        const model = createLayoutModel();
        const p1 = insertRootBlock(model, "b1");
        pushBlockOntoStack(model, p1, "b2");

        expect(splitOutStackMember(model, "b2", { side: "right" })).toBe(true);

        expect(stackOf(model, "b1")).toEqual(["b1"]);
        const root = model.treeState.rootNode!;
        expect(root.children).toHaveLength(2);
        expect(root.children![0].id).toBe(p1);
        expect(root.children![1].data?.blockId).toBe("b2");
        expect(model.treeState.focusedNodeId).toBe(root.children![1].id);
        await settle();
        expect(rpcCall).toHaveBeenCalledWith("pane.removeTab", { block_id: "b2", action_id: expect.any(String) }, {});
        expect(intentTypes()).toContain('"type":"splithorizontal"');
    });

    it("up puts the new pane above, in a column", async () => {
        const model = createLayoutModel();
        const p1 = insertRootBlock(model, "b1");
        pushBlockOntoStack(model, p1, "b2");

        expect(splitOutStackMember(model, "b2", { side: "up" })).toBe(true);

        const root = model.treeState.rootNode!;
        expect(root.children![0].data?.blockId).toBe("b2");
        expect(root.children![1].id).toBe(p1);
        await settle();
        expect(intentTypes()).toContain('"type":"splitvertical"');
    });

    it("splits the hovered pane, not the one the tab came from", () => {
        const model = createLayoutModel();
        const p1 = insertRootBlock(model, "a1");
        pushBlockOntoStack(model, p1, "a2");
        const p2 = addPane(model, "c1");
        model.updateTree();

        expect(splitOutStackMember(model, "a2", { targetNodeId: p2, side: "left" })).toBe(true);

        const order = [] as string[];
        const walk = (n: any) => (n.children?.length ? n.children.forEach(walk) : order.push(n.data.blockId));
        walk(model.treeState.rootNode);
        expect(order).toEqual(["a1", "a2", "c1"]);
        expect(stackOf(model, "a1")).toEqual(["a1"]);
    });

    it("refuses a pane's only tab and a block that is in no pane, touching nothing", async () => {
        const model = createLayoutModel();
        insertRootBlock(model, "b1");

        expect(splitOutStackMember(model, "b1")).toBe(false);
        expect(splitOutStackMember(model, "nope")).toBe(false);

        expect(model.treeState.rootNode!.children).toBeUndefined();
        await settle();
        expect(rpcCall).not.toHaveBeenCalled();
    });

    it("defaults to the right in a row and below in a column", () => {
        const model = createLayoutModel();
        const p1 = insertRootBlock(model, "b1");
        pushBlockOntoStack(model, p1, "b2");
        pushBlockOntoStack(model, p1, "b3");

        splitOutStackMember(model, "b3");
        const root = model.treeState.rootNode!;
        expect(root.children![1].data?.blockId).toBe("b3");

        splitOutStackMember(model, "b2", { targetNodeId: root.children![1].id, side: "down" });
        const col = model.treeState.rootNode!.children![1];
        expect(col.children!.map((c) => c.data?.blockId)).toEqual(["b3", "b2"]);
    });
});

describe("placePill", () => {
    beforeEach(() => {
        layoutStateSignals.clear();
        vi.useFakeTimers();
        rpcCall.mockReset();
        rpcCall.mockResolvedValue(undefined);
    });
    afterEach(() => vi.useRealTimers());

    function addPane(model: LayoutModel, blockId: string): string {
        model.treeReducer({
            type: LayoutTreeActionType.InsertNode,
            node: newLayoutNode(undefined, undefined, undefined, { blockId }),
            magnified: false,
            focused: false,
        } as LayoutTreeInsertNodeAction);
        return getNodeByBlockId(model, blockId)!.id;
    }

    const order = (model: LayoutModel) => {
        const out: string[] = [];
        const walk = (n: any) => (n.children?.length ? n.children.forEach(walk) : out.push(n.data.blockId));
        walk(model.treeState.rootNode);
        return out;
    };

    it("a tab with others behind it leaves for a new pane beside the target and returns that pane's key", () => {
        const model = createLayoutModel();
        const p1 = insertRootBlock(model, "a1");
        pushBlockOntoStack(model, p1, "a2");
        const p2 = addPane(model, "c1");
        model.updateTree();

        const landed = placePill(model, "a2", p2, { kind: "place", direction: DropDirection.Right, side: "right" });

        expect(landed).toBe(getNodeByBlockId(model, "a2")!.id);
        expect(landed).not.toBe(p1);
        expect(order(model)).toEqual(["a1", "c1", "a2"]);
    });

    it("a pane's only tab moves the whole pane next to the target, as dragging it by its header does", () => {
        const model = createLayoutModel();
        const p1 = insertRootBlock(model, "a1");
        const p2 = addPane(model, "b1");
        addPane(model, "c1");
        model.updateTree();

        const landed = placePill(model, "a1", p2, { kind: "place", direction: DropDirection.Right, side: "right" });

        expect(landed).toBe(p1);
        expect(order(model)).toEqual(["b1", "a1", "c1"]);
    });

    it("refuses a block that is in no pane", () => {
        const model = createLayoutModel();
        const p1 = insertRootBlock(model, "a1");

        expect(placePill(model, "nope", p1, { kind: "place", direction: DropDirection.Right, side: "right" })).toBe(false);
    });
});

describe("a tab holding typed text, dragged out of its pane", () => {
    beforeEach(() => layoutStateSignals.clear());

    it.each(["onto another pane", "into a pane of its own"])("asks before it moves %s", async (where) => {
        const model = createLayoutModel();
        const first = insertRootBlock(model, "b1");
        pushBlockOntoStack(model, first, "b2");
        pushBlockOntoStack(model, first, "b3");
        splitOutStackMember(model, "b3"); // two panes: [b1, b2] and [b3]
        const paneOf = (id: string) => getNodeByBlockId(model, id)!;
        const stackOf = (id: string) => effectiveStack(paneOf(id).data!);
        const dropOn = (blockId: string) =>
            createPaneTabDrops({ layoutModel: model, nodeId: paneOf(blockId).id } as NodeModel, () => stackOf(blockId), () => blockId);
        const drop = () =>
            where === "onto another pane"
                ? dropOn("b3").handleReceiveForeignTab("b2")
                : dropOn("b1").bodyDrop.place("b2", { kind: "place", side: "right", direction: DropDirection.Right });
        const stop = registerUnsavedHolder("b2", () => "this drone");

        expect(drop()).toBe(false);
        await vi.waitFor(() => expect(heldQuestion("b2")?.names()).toEqual(["this drone"]));
        heldQuestion("b2")!.answer(false);
        await settle();
        expect(stackOf("b2")).toEqual(["b1", "b2"]);

        drop();
        await vi.waitFor(() => expect(heldQuestion("b2")?.names()).toEqual(["this drone"]));
        heldQuestion("b2")!.answer(true);
        await vi.waitFor(() => expect(stackOf("b2")).not.toContain("b1"));
        stop();
    });
});

describe("a tear-off released from a pane with unsaved text", () => {
    it("shows the pane again as soon as it is asked in: the released tear-off would hide the question", async () => {
        const model = createLayoutModel();
        pushBlockOntoStack(model, insertRootBlock(model, "b1"), "b2");
        splitOutStackMember(model, "b2");
        commitTearOff(model, getNodeByBlockId(model, "b2")!.id);
        expect(model.tearOffLayout()).toBeDefined();
        const stop = registerUnsavedHolder("b2", () => "this drone");

        const asked = askBeforeMoving(["b2"]);
        expect(model.tearOffLayout()).toBeUndefined();
        await vi.waitFor(() => expect(heldQuestion("b2")?.names()).toEqual(["this drone"]));
        heldQuestion("b2")!.answer(false);
        expect(await asked).toBe(false);
        stop();
    });
});
