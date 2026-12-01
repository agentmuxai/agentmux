// Copyright 2025, Command Line Inc.
// Copyright 2025-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { gestureSource } from "@/app/drag/gesture";
import { getSettingsKeyAtom } from "@/app/store/block-atom-cache";
import { getMagnifiedSizeAtom } from "./magnified-size";
import { focusManager } from "@/app/store/focusManager";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import { atomWithThrottle, boundNumber, createSignalAtom, SignalAtom } from "@/util/util";
import type { Properties as CSSProperties } from "csstype";
import { createEffect, createMemo, createRoot, getOwner, on, onCleanup, runWithOwner, Owner } from "solid-js";
import { chipDropRect } from "./chipPlaceholder";
import { createPlacementPreview, type FutureLayout } from "./futureLayout";
import { createLiveReflow, type ReflowEntry } from "./liveReflow";
import { createSettlingPass, type SettlingPass } from "./settlingPass";
import { getLayoutStateAtomFromTab } from "./layoutAtom";
import { findNode, withDerivedNodeIds } from "./layoutNode";
import { computeMoveNode } from "./layoutTree";
import { placementRefused } from "./layoutDuplicates";
import { applyLayoutAction, intentForAction, isIntentAction } from "./layoutIntentActions";
import { flushLayoutOutbox, type LayoutOutboxItem } from "./layoutIntents";
import { afterControlPaint } from "./controls/controlPath";
import {
    ContentRenderer,
    FlexDirection,
    LayoutNode,
    LayoutNodeAdditionalProps,
    LayoutTreeAction,
    LayoutTreeActionType,
    LayoutTreeComputeMoveNodeAction,
    LayoutTreeInsertNodeAction,
    LayoutTreeMagnifyNodeToggleAction,
    LayoutTreeMoveNodeAction,
    LayoutTreeSetPendingAction,
    LayoutTreeState,
    LayoutTreeSwapNodeAction,
    BeforeDeleteHooks,
    NavigateDirection,
    NavigationResult,
    NodeModel,
    PreviewRenderer,
    ResizeHandleProps,
    TileLayoutContents,
} from "./types";
import { setTransform } from "./utils";
import {
    DefaultGapSizePx,
    ResizeContext,
    onContainerResize as onContainerResizeImpl,
    createStopContainerResizing,
    onResizeMove as onResizeMoveImpl,
    onResizeEnd as onResizeEndImpl,
} from "./layoutResize";
import {
    validateFocusedNode as validateFocusedNodeImpl,
    switchNodeFocusInDirection as switchNodeFocusInDirectionImpl,
    switchNodeFocusByBlockNum as switchNodeFocusByBlockNumImpl,
    focusNode as focusNodeImpl,
    focusFirstNode as focusFirstNodeImpl,
    getFirstBlockId as getFirstBlockIdImpl,
} from "./layoutFocus";
import {
    getNodeModel as getNodeModelImpl,
    cleanupNodeModels as cleanupNodeModelsImpl,
    getNodeByBlockId as getNodeByBlockIdImpl,
    getNodeAdditionalPropertiesById as getNodeAdditionalPropertiesByIdImpl,
    getNodeTransformById as getNodeTransformByIdImpl,
    getNodeRectById as getNodeRectByIdImpl,
    disposeNodeModel as disposeNodeModelImpl,
} from "./layoutNodeModels";
import {
    magnifyNodeToggle as magnifyNodeToggleImpl,
    closeNode as closeNodeImpl,
    closeFocusedNode as closeFocusedNodeImpl,
    newEphemeralNode as newEphemeralNodeImpl,
    addEphemeralNodeToLayout as addEphemeralNodeToLayoutImpl,
    updateEphemeralNodeProps as updateEphemeralNodePropsImpl,
    validateMagnifiedNode as validateMagnifiedNodeImpl,
} from "./layoutMagnify";
import {
    minimizeNodeToggle as minimizeNodeToggleImpl,
    collapseMaximizedNode as collapseMaximizedNodeImpl,
    restoreMaximizedNode as restoreMaximizedNodeImpl,
    rebuildMinimizedSet as rebuildMinimizedSetImpl,
    isNodeLocked,
} from "./layoutMinimize";
import {
    initializeFromMuxObject as initializeFromMuxObjectImpl,
    onBackendUpdate as onBackendUpdateImpl,
} from "./layoutPersistence";
import {
    updateTree as updateTreeImpl,
    getBoundingRect as getBoundingRectImpl,
    computeSpiralOrder,
} from "./layoutGeometry";

// Duration (seconds) backing the `--animation-time-s` CSS custom property.
// The pane reflow transition it used to drive (the `.tile-node` wrapper +
// `.block-content` size transitions over `.tile-layout.animate`) was removed —
// pane open/close/split is now instant — so the property now only delays the
// resize-line hover reveal (tilelayout.scss). 0.15s matches the file's
// reveal-gate and placeholder timings.
// See docs/specs/SPEC_PANE_REFLOW_ANIMATION_2026_05_29.md.
const DefaultAnimationTimeS = 0.15;

export class LayoutModel {
    /**
     * Local signal atom holding the current tree state (source of truth during runtime)
     * @internal
     */
    localTreeStateAtom: SignalAtom<LayoutTreeState>;
    /**
     * The tree state (local cache)
     */
    treeState: LayoutTreeState;
    /**
     * Reference to the tab accessor for accessing MuxObject
     * @internal
     */
    tabAtom: () => Tab;
    /**
     * The tab's stored layout row, read-only (layoutAtom.ts).
     * @internal
     */
    muxObjectAtom: () => LayoutState | undefined;
    /**
     * Set by dispose(). A disposed model must not write its tree again: its
     * tab has left this window or closed, and another model may own it now.
     */
    disposed = false;
    /**
     * Set of action IDs that have been processed (prevents duplicate processing)
     * @internal
     */
    processedActionIds: Set<string>;
    /**
     * Layout intents and pane-tab commands waiting to be sent, in order
     * (layoutIntents.ts).
     * @internal
     */
    layoutOutbox: LayoutOutboxItem[] = [];
    /** True while the outbox is being sent. @internal */
    layoutSending = false;
    /**
     * The layout row version that includes every intent this model has sent:
     * an older row is not compared with the local tree.
     * @internal
     */
    layoutVersionFloor = 0;
    /**
     * The panes srv told this window to delete and it did, by block id, with the version of the row that
     * carried the delete. A stored row no newer than that may still hold the pane (srv queues the delete
     * before its tree row drops it), and must not put it back (`reconcileWithStoredLayout`).
     * @internal
     */
    appliedDeletes = new Map<string, number>();
    /** True while queued backend actions are being applied. @internal */
    processingBackendActions = false;
    /**
     * Read a signal value (signal accessor — call to read, returns current value).
     * Kept for compatibility with modules that call model.getter(signal).
     */
    getter<T>(accessor: () => T): T;
    getter(accessor: any): any;
    getter<T>(accessor: (() => T) | any): T {
        if (typeof accessor === "function") return (accessor as () => T)();
        return undefined;
    }
    /**
     * Write a signal value.
     * Kept for compatibility with modules that call model.setter(signal, value).
     */
    setter<T>(accessor: ((...args: any[]) => any) | any, value: T | ((prev: T) => T)): void {
        if (accessor && typeof (accessor as any)._set === "function") {
            (accessor as any)._set(value);
        } else if (typeof accessor === "function") {
            (accessor as Function)(value);
        }
    }
    /**
     * Callback that is invoked to render the block associated with a leaf node.
     */
    renderContent?: ContentRenderer;
    /**
     * Callback that is invoked to render the drag preview for a leaf node.
     */
    renderPreview?: PreviewRenderer;
    /**
     * Callback that is invoked when a node is closed.
     */
    onNodeDelete?: (data: TabLayoutData) => Promise<void>;
    /**
     * Asked before a pane (or one tab of its stack) is closed. Resolve false
     * to keep it open — the pane-level close confirmation
     * (SPEC_AGENT_PANE_CLOSE_GRACEFUL_SHUTDOWN_2026_09_18.md §4.6). `data`
     * is the closing leaf's data, or `{ blockId }` for one stack member.
     */
    beforeNodeDelete?: (data: TabLayoutData, hooks?: BeforeDeleteHooks) => Promise<boolean>;
    /**
     * The size of the gap between nodes in CSS pixels.
     */
    gapSizePx: SignalAtom<number>;

    /**
     * The time a transition animation takes, in seconds.
     */
    animationTimeS: SignalAtom<number>;

    /**
     * List of nodes that are leafs and should be rendered as a DisplayNode.
     */
    leafs: SignalAtom<LayoutNode[]>;
    /**
     * An ordered list of node ids starting from the top left corner to the bottom right corner.
     */
    leafOrder: SignalAtom<LeafOrderEntry[]>;
    /**
     * Leaf nodes ordered in a clockwise spiral pattern for Tab cycling.
     */
    spiralLeafOrder: () => LeafOrderEntry[];
    /**
     * Accessor representing the number of leaf nodes in a layout.
     */
    numLeafs: () => number;
    /**
     * A map of node models for currently-active leafs.
     * @internal
     */
    nodeModels: Map<string, NodeModel>;
    /**
     * Dispose functions for each cached NodeModel's own reactive root
     * (populated by `getNodeModel`, consumed by `disposeNodeModel`). A
     * NodeModel's memos are created via `runInModelRoot` so they survive
     * component mount/unmount cycles — but that ties their lifetime to this
     * WHOLE model's root, not to the individual map entry. Without an
     * explicit per-nodeid dispose, evicting a NodeModel (every in-pane tab
     * switch, every pane close) only removed the map entry; the memos it
     * created kept running, un-disposed, for the rest of the tab's lifetime.
     * See `disposeNodeModel`'s own comment for the fix.
     * @internal
     */
    nodeModelDisposers: Map<string, () => void>;

    /**
     * Computed list of resize handle props derived from additionalProps.
     * Replaces the jotai splitAtom(resizeHandleListAtom).
     */
    resizeHandles: () => ResizeHandleProps[];
    /**
     * Layout node derived properties that are not persisted to the backend.
     * @see updateTreeHelper for the logic to update these properties.
     */
    additionalProps: SignalAtom<Record<string, LayoutNodeAdditionalProps>>;
    /**
     * Set if there is currently an uncommitted action pending on the layout tree.
     * @see LayoutTreeActionType for the different types of actions.
     */
    pendingTreeAction: AtomWithThrottle<LayoutTreeAction>;
    /**
     * Whether a node is currently being dragged.
     */
    activeDrag: SignalAtom<boolean>;
    /**
     * Whether the overlay container should be shown.
     * @see overlayTransform contains the actual CSS transform that moves the overlay into view.
     */
    showOverlay: SignalAtom<boolean>;
    /**
     * Whether the nodes within the layout should be displaying content.
     */
    ready: SignalAtom<boolean>;

    /**
     * Plain ref object for the display container, that holds the display nodes.
     * This is used to get the size of the whole layout.
     */
    displayContainerRef: { current: HTMLDivElement | null };
    /**
     * CSS properties for the placeholder element.
     */
    placeholderTransform: () => CSSProperties;
    /** The layout the pending drag action leaves: the ghost is its moved pane's rect (futureLayout.ts). */
    futureLayout: () => FutureLayout | undefined;
    /** The layout a tear-off of the dragged pane leaves, while the drag shows one (tearOffPreview.ts). */
    tearOffLayout: () => FutureLayout | undefined;
    /** Whether a release where the drag stands is all the drag has offered so far: the dragged pane's place says TEAR OFF (futureLayout.ts). */
    tearOffOffered: () => boolean;
    /** Whether the dragged pane's own place is a drop like any other now, where a release puts the pane back (futureLayout.ts). */
    ownPlaceDrops: () => boolean;
    /** Outlines of every other pane's rect in that layout, while a drop is previewed. */
    placementWireframe: () => { id: string; style: CSSProperties }[];
    /** The live reflow of a pane drag (liveReflow.ts): how a tile stands in for its future rect, or nothing. */
    reflowFor: (nodeId: string) => ReflowEntry | undefined;
    /** Whether the live reflow is showing a drop now. */
    liveReflowActive: () => boolean;
    /** Whether the live reflow is how the drag that is on shows its drops: the panes are the outline, so no wireframe and no dim. */
    liveReflowExpected: () => boolean;
    /** The dragged pane's landing rect once the panes stand in the drop being shown (liveReflow.ts). */
    landingSettled: () => Dimensions | undefined;
    /** The glide of the panes after one left outside a drag, while it runs (settlingPass.ts). */
    settlingPass: () => SettlingPass | undefined;
    /**
     * CSS properties for the overlay container.
     */
    overlayTransform: () => CSSProperties;

    /**
     * The currently focused node.
     * @internal
     */
    focusedNodeIdStack: string[];
    /**
     * Accessor pointing to the currently focused node.
     */
    focusedNode: () => LayoutNode;

    // TODO: Nodes that need to be placed at higher z-indices should probably be handled by an ordered list, rather than individual properties.
    /**
     * The currently magnified node.
     */
    magnifiedNodeId: string;
    /**
     * Accessor for the magnified node ID (derived from local tree state)
     */
    magnifiedNodeIdAtom: () => string;
    /**
     * The last node to be magnified, other than the current magnified node, if set.
     */
    lastMagnifiedNodeId: string;
    /**
     * Signal atom holding an ephemeral node that is not part of the layout tree.
     */
    ephemeralNode: SignalAtom<LayoutNode>;
    /**
     * The last node to be an ephemeral node.
     */
    lastEphemeralNodeId: string;
    magnifiedNodeSizeAtom: () => number;
    /**
     * Mount element of the magnify overlay's pane slot. `MagnifiedPaneOverlay`
     * publishes it while a node is magnified; `DisplayNode` reparents its
     * single `.tile-leaf` into it instead of the overlay rendering a second
     * copy of the pane. See SPEC_MAGNIFY_ZOOM_IMPLEMENTATION_2026-05-21.md.
     */
    magnifyMount: SignalAtom<HTMLElement | null>;

    /**
     * Set of node IDs that are currently minimized (collapsed to header bar).
     * Kept in sync with the `node.minimized` display-mode flag on each leaf.
     */
    minimizedNodeIds: SignalAtom<Set<string>>;

    /**
     * The size of the resize handles, in CSS pixels.
     * @internal
     */
    resizeHandleSizePx: () => number;
    /**
     * A context used by the resize handles to keep track of precomputed values for the current resize operation.
     * @internal
     */
    resizeContext?: ResizeContext;
    /**
     * True if a resize handle is currently being dragged or the whole TileLayout container is being resized.
     */
    isResizing: () => boolean;
    /**
     * True ONLY when a resize handle (splitter) is currently being dragged.
     * Unlike `isResizing`, this does NOT flip on window/container resize.
     * Use this when surfacing UI tied to splitter drags specifically
     * (e.g. the pane WxH badge — codex P2 on PR #1057).
     */
    isSplitterDragging: () => boolean;
    /**
     * The panes (leaf node ids) whose size the splitter being dragged changes, or null when none is dragged.
     * Only these hold their body (pane-body-hold.ts); the others keep their size and have nothing to lay out.
     */
    splitterHeldNodeIds: SignalAtom<ReadonlySet<string> | null> = createSignalAtom<ReadonlySet<string> | null>(null);
    /**
     * True if the whole TileLayout container is being resized.
     * @internal
     */
    isContainerResizing: SignalAtom<boolean>;

    /**
     * Dispose function for the model's reactive root.
     * @internal
     */
    private _disposeRoot: () => void;
    /**
     * The reactive owner for this model's long-lived memos.
     * Memos created under this owner survive component mount/unmount cycles.
     * @internal
     */
    private _modelOwner: Owner;

    /**
     * Run a function inside this model's reactive root.
     * Use this for creating memos that must survive tab switches.
     */
    runInModelRoot<T>(fn: () => T): T {
        return runWithOwner(this._modelOwner, fn);
    }

    /**
     * Dispose the model's reactive root and all memos created under it.
     */
    dispose() {
        // Stop every pending write first: a delayed persist or prune from a
        // model whose tab has left could overwrite the tab's new owner.
        this.disposed = true;
        // Queued pane-tab commands still go (their callers wait on them).
        this.layoutOutbox = this.layoutOutbox.filter((item) => item.kind === "command");
        void flushLayoutOutbox(this);
        if (this._disposeRoot) {
            // reagent P1 on #3091: `createRoot` is DELIBERATELY detached
            // from whatever owner is ambient when it's called — that's the
            // entire point of the primitive (it's what lets `render()` be
            // called from inside another reactive scope without being torn
            // down by it). Confirmed empirically while fixing this, not
            // assumed: nesting `createRoot` inside `runWithOwner(_modelOwner,
            // ...)` (exactly what `getNodeModel`'s per-node root does) does
            // NOT make the new root a child of `_modelOwner` for cascade-
            // disposal purposes. So `this._disposeRoot()` below — which
            // only tears down `_modelOwner` itself — never reaches any
            // NodeModel's nested root. Before this PR, every NodeModel's
            // memos were created directly under `_modelOwner` (no nested
            // `createRoot`), so this correctly cascaded to all of them.
            // Without this loop now, every leaf whose NodeModel was never
            // explicitly evicted before the WHOLE TAB closes — the common
            // case; eviction otherwise only fires for in-pane stack
            // switches/closes and individual leaf removal, not for closing
            // an entire tab — leaks its ~10-memo root forever: the same
            // class of bug this PR exists to fix, just moved to the far
            // more common "close a tab" path instead of in-pane switches.
            for (const nodeid of [...this.nodeModelDisposers.keys()]) {
                disposeNodeModelImpl(this, nodeid);
            }
            this._disposeRoot();
            this._disposeRoot = null;
            this._modelOwner = null;
        }
    }

    constructor(
        tabAtom: () => Tab,
        renderContent?: ContentRenderer,
        renderPreview?: PreviewRenderer,
        onNodeDelete?: (data: TabLayoutData) => Promise<void>,
        gapSizePx?: number,
        animationTimeS?: number
    ) {
        // Create a long-lived reactive root for this model.
        // All signals and memos must be created inside this root so they
        // survive component mount/unmount cycles during tab switches.
        createRoot((dispose) => {
            this._disposeRoot = dispose;
            this._modelOwner = getOwner();

            this.tabAtom = tabAtom;
            this.renderContent = renderContent;
            this.renderPreview = renderPreview;
            this.onNodeDelete = onNodeDelete;
            this.gapSizePx = createSignalAtom(gapSizePx ?? DefaultGapSizePx);
            this.resizeHandleSizePx = createMemo(() => {
                const gap = this.gapSizePx();
                return 2 * (gap > 5 ? gap : DefaultGapSizePx);
            });
            this.animationTimeS = createSignalAtom(animationTimeS ?? DefaultAnimationTimeS);
            this.processedActionIds = new Set();

            this.muxObjectAtom = getLayoutStateAtomFromTab(tabAtom);

            this.localTreeStateAtom = createSignalAtom<LayoutTreeState>({
                rootNode: undefined,
                focusedNodeId: undefined,
                magnifiedNodeId: undefined,
                leafOrder: undefined,
                pendingBackendActions: undefined,
            });

            this.treeState = {
                rootNode: undefined,
                focusedNodeId: undefined,
                magnifiedNodeId: undefined,
                leafOrder: undefined,
                pendingBackendActions: undefined,
            };

            this.leafs = createSignalAtom<LayoutNode[]>([]);
            this.leafOrder = createSignalAtom<LeafOrderEntry[]>([]);
            this.numLeafs = createMemo(() => this.leafOrder().length);

            this.nodeModels = new Map();
            this.nodeModelDisposers = new Map();
            this.additionalProps = createSignalAtom<Record<string, LayoutNodeAdditionalProps>>({});

            this.spiralLeafOrder = createMemo(() => {
                const leafOrd = this.leafOrder();
                const addlProps = this.additionalProps();
                return computeSpiralOrder(leafOrd, addlProps);
            });

            this.resizeHandles = createMemo(() => {
                const addlProps = this.additionalProps();
                return Object.values(addlProps)
                    .flatMap((props) => props.resizeHandles)
                    .filter((v) => v);
            });

            this.pendingTreeAction = atomWithThrottle<LayoutTreeAction>(null, 10);

            this.isContainerResizing = createSignalAtom(false);
            this.isSplitterDragging = createMemo(() => this.pendingTreeAction.throttledValueAtom()?.type === LayoutTreeActionType.ResizeNode);
            this.isResizing = createMemo(() => this.isContainerResizing() || this.isSplitterDragging());

            this.displayContainerRef = { current: null };
            this.activeDrag = createSignalAtom(false);
            // This layout's gestures, as the window asks about them (gesture.ts); gone with the layout.
            onCleanup(gestureSource("splitter", this.isSplitterDragging));
            onCleanup(gestureSource("pane-drag", this.activeDrag));
            this.showOverlay = createSignalAtom(false);
            this.ready = createSignalAtom(false);
            this.overlayTransform = createMemo<CSSProperties>(() => {
                const activeDrag = this.activeDrag();
                const showOverlay = this.showOverlay();
                if (this.displayContainerRef.current) {
                    const displayBoundingRect = this.heldContainerRect ?? this.displayContainerRef.current.getBoundingClientRect();
                    // Park with a LARGE constant floor, never purely
                    // height-derived: when this memo recomputes while the tab
                    // is hidden (display:none — e.g. a spring-switched
                    // cross-tab drag ending in another tab), the rect is all
                    // zeros and a height-derived offset of 0 parks the
                    // placeholder-container exactly ON TOP of the tab, where
                    // it eats every click until the next activeDrag toggle —
                    // the "dead source tab" of the 2026-07-11 field sessions
                    // (SPEC_DRAG_SESSION_ARCHITECTURE_REFACTOR).
                    const newOverlayOffset = Math.max(
                        100000,
                        displayBoundingRect.top + 2 * displayBoundingRect.height
                    );
                    const newTransform = setTransform(
                        {
                            top: activeDrag || showOverlay ? 0 : newOverlayOffset,
                            left: 0,
                            width: displayBoundingRect.width,
                            height: displayBoundingRect.height,
                        },
                        false
                    );
                    return newTransform;
                }
                return undefined;
            });

            this.ephemeralNode = createSignalAtom<LayoutNode>(undefined);
            this.magnifiedNodeSizeAtom = getMagnifiedSizeAtom() as () => number;
            this.magnifyMount = createSignalAtom<HTMLElement | null>(null);
            this.minimizedNodeIds = createSignalAtom<Set<string>>(new Set());

            this.magnifiedNodeIdAtom = createMemo(() => {
                const treeState = this.localTreeStateAtom();
                return treeState.magnifiedNodeId;
            });

            this.focusedNode = createMemo(() => {
                const ephemeralNode = this.ephemeralNode();
                const treeState = this.localTreeStateAtom();
                if (ephemeralNode) {
                    return ephemeralNode;
                }
                if (treeState.focusedNodeId == null) {
                    return null;
                }
                return findNode(treeState.rootNode, treeState.focusedNodeId);
            });
            this.focusedNodeIdStack = [];

            // The caret follows the selection: whenever this tab's selected
            // pane, or the active tab inside it, changes for any reason (a pane
            // or pane tab closing, a view swap, a backend batch), hand it the
            // caret. A frame later, so a click that put the caret in an input
            // has landed (the "already in the pane" guard sees it) and a view
            // that mounted fresh has rendered. focusManager ignores a
            // background tab's model. SPEC_FOCUS_FOLLOWS_SELECTION_2026_10_08.md R1.
            const selectionKey = createMemo(() => {
                // A pane-tab switch mutates the node in place, so focusedNode()
                // can return the same object; the tree state is a new object
                // on every commit.
                this.localTreeStateAtom();
                const node = this.focusedNode();
                return node?.data?.blockId ? `${node.id}|${node.data.blockId}` : null;
            });
            createEffect(
                on(
                    selectionKey,
                    (key) => {
                        if (key == null || typeof requestAnimationFrame !== "function") return;
                        requestAnimationFrame(() => {
                            if (!this.disposed) focusManager.ensureSelectionFocused("selection", this);
                        });
                    },
                    { defer: true }
                )
            );

            this.createDropPreview();

            this.initializeFromMuxObject();
        });
    }

    private initializeFromMuxObject() {
        initializeFromMuxObjectImpl(this);
    }

    onBackendUpdate() {
        onBackendUpdateImpl(this);
    }

    /**
     * Register TileLayout callbacks that should be called on various state changes.
     * @param contents Contains callbacks provided by the TileLayout component.
     */
    registerTileLayout(contents: TileLayoutContents) {
        this.renderContent = contents.renderContent;
        this.renderPreview = contents.renderPreview;
        this.onNodeDelete = contents.onNodeDelete;
        this.beforeNodeDelete = contents.beforeNodeDelete;
        if (contents.gapSizePx !== undefined) {
            this.gapSizePx._set(contents.gapSizePx);
        }
    }

    /**
     * Perform an action against the layout tree state.
     * @param action The action to perform.
     * @param opts.actionId Name the nodes the action creates from this id (a
     * mirrored backend action passes the id srv used).
     * @param opts.local Apply it here only: srv already did (a mirrored
     * backend action, or the local half of a pane-tab command).
     */
    treeReducer(action: LayoutTreeAction, setState = true, opts?: { actionId?: string; local?: boolean }) {
        // ReAgent P0 on PR #3519: focusManager.requestNodeFocus() used to be
        // called INLINE inside the switch below, before localTreeStateAtom
        // ever committed (that happens later, at the bottom of this
        // function). requestNodeFocus() -> refocusNode() reads the focused
        // node via a memo keyed off localTreeStateAtom(), so calling it
        // synchronously mid-switch resolved to the PREVIOUSLY-focused node —
        // stale by exactly one selection — and focusNode() no-op'd for the
        // same reason (focusedNodeIdStack hadn't been updated yet either).
        // Every pane click/arrow-key-nav/Cmd+1..9 would have re-focused the
        // OLD pane instead of the newly selected one. Deferred to after
        // state actually commits (below) instead of firing per-case.
        let shouldRequestFocus = false;
        // A tree edit is applied here as the prediction of srv's result and
        // sent as an intent; srv's stored tree has the last word
        // (layoutIntents.ts). Branches the edit creates are named from its
        // action id, as srv names them.
        if (isIntentAction(action.type)) {
            const actionId = opts?.actionId ?? crypto.randomUUID();
            // A placement of a block the layout holds adds nothing, so srv is told nothing either (layoutDuplicates.ts).
            const intent = placementRefused(this.treeState, action as { type: string; node?: LayoutNode }) ? null : intentForAction(action);
            withDerivedNodeIds(actionId, () => applyLayoutAction(this.treeState, action));
            // A queued backend action being mirrored is srv's own edit.
            const local = opts?.local || this.processingBackendActions;
            if (intent && !local) this.layoutOutbox.push({ kind: "intent", actionId, intent });
            if (action.type === LayoutTreeActionType.FocusNode) shouldRequestFocus = true;
            if (action.type === LayoutTreeActionType.MagnifyNodeToggle) {
                shouldRequestFocus = (action as LayoutTreeMagnifyNodeToggleAction).focused !== false;
            }
            if (
                (action.type === LayoutTreeActionType.InsertNode ||
                    action.type === LayoutTreeActionType.InsertNodeAtIndex) &&
                (action as LayoutTreeInsertNodeAction).focused
            ) {
                shouldRequestFocus = true;
            }
        } else switch (action.type) {
            case LayoutTreeActionType.ComputeMove:
                this.pendingTreeAction.throttledValueAtom._set(
                    computeMoveNode(this.treeState, action as LayoutTreeComputeMoveNodeAction)
                );
                break;
            case LayoutTreeActionType.SetPendingAction: {
                const pendingAction = (action as LayoutTreeSetPendingAction).action;
                if (pendingAction) {
                    this.pendingTreeAction.throttledValueAtom._set(pendingAction);
                } else {
                    console.warn("No new pending action provided");
                }
                break;
            }
            case LayoutTreeActionType.ClearPendingAction:
                this.pendingTreeAction.throttledValueAtom._set(undefined);
                break;
            // The drop that leaves the pane where it was, committed (placementPreview.ts `showStay`): nothing to do.
            case LayoutTreeActionType.Stay:
                break;
            case LayoutTreeActionType.CommitPendingAction: {
                const pendingAction = this.pendingTreeAction.currentValueAtom();
                if (!pendingAction) {
                    console.error("unable to commit pending action, does not exist");
                    break;
                }
                this.treeReducer(pendingAction);
                this.pendingTreeAction.throttledValueAtom._set(undefined);
                break;
            }
            default:
                console.error("Invalid reducer action", this.treeState, action);
        }
        if (this.magnifiedNodeId !== this.treeState.magnifiedNodeId) {
            this.lastMagnifiedNodeId = this.magnifiedNodeId;
            this.lastEphemeralNodeId = undefined;
            this.magnifiedNodeId = this.treeState.magnifiedNodeId;
        }
        if (setState) {
            if (action.type !== LayoutTreeActionType.FocusNode) {
                this.updateTree();
            } else if (this.treeState.focusedNodeId) {
                // FocusNode skips updateTree() (topology/transforms unchanged),
                // but validateFocusedNode — which syncs focusedNodeIdStack with
                // treeState.focusedNodeId — lives inside updateTree. Inline the
                // stack update here so the guard in focusNode() doesn't fire
                // stale on the next click.
                const newId = this.treeState.focusedNodeId;
                this.focusedNodeIdStack = [newId, ...this.focusedNodeIdStack.filter((id) => id !== newId)];
            }
            this.commitTreeState();
        }
        // Fires only once state has actually committed above — see this
        // function's leading comment. Gated on setState too: with
        // setState=false, treeState was mutated in-place but never
        // committed to localTreeStateAtom at all, so there is nothing
        // fresh for refocusNode() to read yet.
        if (shouldRequestFocus && setState) {
            // The model is passed so a selection in the pin band's layout moves the caret there, not to the showing tab.
            afterControlPaint(this, "focus", () => focusManager.requestNodeFocus(this));
        }
    }

    /**
     * Publishes the tree to every computation that reads it, then sends what the edit queued. A computation that
     * throws makes the publish throw after the tree has changed: the edit's intent is already queued, so it is
     * still sent, or srv's stored layout would keep the old tree until the next edit.
     */
    private commitTreeState() {
        try {
            this.localTreeStateAtom._set({ ...this.treeState });
        } finally {
            afterControlPaint(this, "flush", () => void flushLayoutOutbox(this));
        }
    }

    /**
     * Callback that is invoked when the upstream tree state has been updated. This ensures the model is updated if the signal is not fully loaded when the model is first instantiated.
     * @param force Whether to force the local tree state to update, regardless of whether the state is already up to date.
     */
    async onTreeStateAtomUpdated(force = false) {
        if (force) {
            this.updateTree();
            this.localTreeStateAtom._set({ ...this.treeState });
        }
    }

    updateTree(balanceTree = true) {
        updateTreeImpl(this, balanceTree);
    }

    /**
     * The container's size as its ResizeObserver reported it, while
     * `onContainerResize` runs. `getBoundingRect` returns it instead of calling
     * `getBoundingClientRect()`, which after another window tab's layout writes
     * in the same callback batch forced a full-document layout per tab per
     * frame (ANALYSIS_WINDOW_RESIZE_REPAINT_LAG_2026_10_06.md §3.2).
     */
    private observedContainerSize: Dimensions | undefined = undefined;

    getBoundingRect: () => Dimensions = () => {
        const held = this.heldContainerRect;
        return (
            this.observedContainerSize ??
            this.splitterDragContainerSize() ??
            (held ? { top: 0, left: 0, width: held.width, height: held.height } : undefined) ??
            getBoundingRectImpl(this)
        );
    };

    /**
     * The container's rect as measured when a pane drag began or first reached this layout. A drag does not change the
     * container, and the drop's own writes (the ghost and the guides coming down, the dragged pane's frame) made each later
     * measure lay the whole page out again inside the drop's listener (22 to 143 ms in the field). Held until the drop's
     * handlers are done (`releaseContainerRect`), or the container resizes.
     */
    private heldContainerRect: { top: number; left: number; width: number; height: number } | undefined = undefined;

    /** Measure the container once and use that for every read until `releaseContainerRect`. Not while one is already held. */
    holdContainerRect(): void {
        if (this.heldContainerRect) return;
        const rect = this.displayContainerRef.current?.getBoundingClientRect();
        if (rect) this.heldContainerRect = { top: rect.top, left: rect.left, width: rect.width, height: rect.height };
    }

    releaseContainerRect(): void {
        this.heldContainerRect = undefined;
    }

    /** The rect held for the drag in progress, where the container was when the hold began; undefined when nothing is held (containerRect.ts). */
    heldContainerClientRect(): { top: number; left: number; width: number; height: number } | undefined {
        return this.heldContainerRect;
    }

    /**
     * The container's size as measured when the splitter drag in progress began. A drag does not
     * change the container, and measuring it again after each move's layout writes laid the whole
     * page out on every pointer move (about 25 ms a move in a window of many panes).
     */
    private splitterDragContainerSize(): Dimensions | undefined {
        const rect = this.resizeContext?.displayContainerRect;
        return rect ? { top: 0, left: 0, width: rect.width, height: rect.height } : undefined;
    }

    /**
     * The id of the focused node in the layout.
     */
    get focusedNodeId(): string {
        return this.focusedNodeIdStack[0];
    }

    /** @internal */
    validateFocusedNode(leafOrder: LeafOrderEntry[]) {
        validateFocusedNodeImpl(this, leafOrder);
    }

    /** @internal */
    validateMagnifiedNode(leafOrder: LeafOrderEntry[], addlProps: Record<string, LayoutNodeAdditionalProps>) {
        validateMagnifiedNodeImpl(this, leafOrder, addlProps);
    }

    /**
     * The drag's drop preview, in the constructor's reactive owner: the layout the pending action leaves, the
     * ghost, the wireframe (futureLayout.ts), the live reflow (liveReflow.ts) and its second source, the
     * settling pass (settlingPass.ts).
     */
    private createDropPreview(): void {
        const preview = createPlacementPreview(this);
        ({
            futureLayout: this.futureLayout,
            placementWireframe: this.placementWireframe,
            tearOffLayout: this.tearOffLayout,
            tearOffOffered: this.tearOffOffered,
            ownPlaceDrops: this.ownPlaceDrops,
        } = preview);
        // From the action as long as the layout is the one it was armed on, never from one the drop has just
        // committed (futureLayout.ts `placementAction`).
        this.placeholderTransform = createMemo<CSSProperties>(() => this.getPlaceholderTransform(preview.placementAction()));
        this.settlingPass = createSettlingPass(this);
        ({
            reflowFor: this.reflowFor,
            liveReflowActive: this.liveReflowActive,
            liveReflowExpected: this.liveReflowExpected,
            landingSettled: this.landingSettled,
        } = createLiveReflow(this));
    }

    /**
     * Helper function for the placeholderTransform memo, which computes the new transform value when the pending action changes.
     */
    private getPlaceholderTransform(pendingAction: LayoutTreeAction): CSSProperties {
        // Where the drop leaves the moved pane: the pending action run by the drop's own reducer on a copy
        // (futureLayout.ts). The half-of-the-target math below stays only for an action that cannot be run.
        const future = this.futureLayout();
        const moved = future?.rects[future.movedId];
        return moved ? setTransform(moved) : this.staticGhostTransform(pendingAction);
    }

    /** The ghost for an action that cannot be run on a copy: half of the target's rect, as it stands now. */
    private staticGhostTransform(pendingAction: LayoutTreeAction): CSSProperties {
        if (pendingAction) {
            switch (pendingAction.type) {
                case LayoutTreeActionType.Move: {
                    const action = pendingAction as LayoutTreeMoveNodeAction;
                    let parentId: string;
                    if (action.insertAtRoot) {
                        parentId = this.treeState.rootNode.id;
                    } else {
                        parentId = action.parentId;
                    }

                    const parentNode = findNode(this.treeState.rootNode, parentId);
                    if (action.index !== undefined && parentNode) {
                        const targetIndex = boundNumber(
                            action.index - 1,
                            0,
                            parentNode.children ? parentNode.children.length - 1 : 0
                        );
                        const targetNode = parentNode?.children?.at(targetIndex) ?? parentNode;
                        if (targetNode) {
                            const targetBoundingRect = this.getNodeRect(targetNode);

                            // Placeholder should be either half the height or half the width of the targetNode, depending on the flex direction of the targetNode's parent.
                            const placeholderDimensions: Dimensions = {
                                height:
                                    parentNode.flexDirection === FlexDirection.Column
                                        ? targetBoundingRect.height / 2
                                        : targetBoundingRect.height,
                                width:
                                    parentNode.flexDirection === FlexDirection.Row
                                        ? targetBoundingRect.width / 2
                                        : targetBoundingRect.width,
                                top: targetBoundingRect.top,
                                left: targetBoundingRect.left,
                            };

                            if (action.index > targetIndex) {
                                if (action.index >= (parentNode.children?.length ?? 1)) {
                                    placeholderDimensions.top +=
                                        parentNode.flexDirection === FlexDirection.Column &&
                                        targetBoundingRect.height / 2;
                                    placeholderDimensions.left +=
                                        parentNode.flexDirection === FlexDirection.Row && targetBoundingRect.width / 2;
                                } else {
                                    placeholderDimensions.top +=
                                        parentNode.flexDirection === FlexDirection.Column &&
                                        (3 * targetBoundingRect.height) / 4;
                                    placeholderDimensions.left +=
                                        parentNode.flexDirection === FlexDirection.Row &&
                                        (3 * targetBoundingRect.width) / 4;
                                }
                            }

                            // A minimized pane lands as a chip: show its own size where it goes, not a
                            // half-pane slot (SPEC_CHIP_DROP_PLACEHOLDER_ON_THE_SEAM_2026_10_21.md).
                            const chip = this.draggedChipSize(action.node?.id);
                            if (chip) {
                                return setTransform(
                                    chipDropRect(
                                        parentNode,
                                        findNode(this.treeState.rootNode, action.node.id) ?? action.node,
                                        targetNode,
                                        targetIndex,
                                        action.index,
                                        (n) => this.getNodeRect(n),
                                        chip
                                    )
                                );
                            }

                            return setTransform(placeholderDimensions);
                        }
                    }
                    break;
                }
                case LayoutTreeActionType.Swap: {
                    const action = pendingAction as LayoutTreeSwapNodeAction;
                    const targetNodeId = action.node1Id;
                    const targetBoundingRect = this.getNodeRectById(targetNodeId);
                    // A dragged chip takes the target's slot as a chip: its own height at the slot's top.
                    const chip = this.draggedChipSize(action.node2Id);
                    const placeholderDimensions: Dimensions = {
                        top: targetBoundingRect.top,
                        left: targetBoundingRect.left,
                        height: chip ? Math.min(chip.height, targetBoundingRect.height) : targetBoundingRect.height,
                        width: targetBoundingRect.width,
                    };

                    return setTransform(placeholderDimensions);
                }
                default:
                    // No-op
                    break;
            }
        }
        return;
    }

    getNodeModel(node: LayoutNode): NodeModel {
        return getNodeModelImpl(this, node);
    }

    /** @internal */
    cleanupNodeModels(leafOrder: LeafOrderEntry[]) {
        cleanupNodeModelsImpl(this, leafOrder);
    }

    switchNodeFocusInDirection(direction: NavigateDirection): NavigationResult {
        return switchNodeFocusInDirectionImpl(this, direction);
    }

    switchNodeFocusByBlockNum(newBlockNum: number) {
        switchNodeFocusByBlockNumImpl(this, newBlockNum);
    }

    focusNode(nodeId: string) {
        focusNodeImpl(this, nodeId);
    }

    focusFirstNode() {
        focusFirstNodeImpl(this);
    }

    getFirstBlockId(): string | undefined {
        return getFirstBlockIdImpl(this);
    }

    magnifyNodeToggle(nodeId: string, setState = true, focused = true) {
        magnifyNodeToggleImpl(this, nodeId, setState, focused);
    }

    collapseMaximizedNode(nodeId: string, opts?: { chip?: boolean }) {
        collapseMaximizedNodeImpl(this, nodeId, opts);
    }

    restoreMaximizedNode(nodeId: string) {
        restoreMaximizedNodeImpl(this, nodeId);
    }

    minimizeNodeToggle(nodeId: string, opts?: { chip?: boolean }) {
        minimizeNodeToggleImpl(this, nodeId, opts);
    }

    rebuildMinimizedSet() {
        rebuildMinimizedSetImpl(this);
    }

    async closeNode(nodeId: string, opts?: { paintFirst?: boolean }) {
        await closeNodeImpl(this, nodeId, opts);
    }

    async closeFocusedNode() {
        await closeFocusedNodeImpl(this);
    }

    newEphemeralNode(blockId: string) {
        newEphemeralNodeImpl(this, blockId);
    }

    addEphemeralNodeToLayout() {
        addEphemeralNodeToLayoutImpl(this);
    }

    updateEphemeralNodeProps(
        node: LayoutNode,
        addlPropsMap: Record<string, LayoutNodeAdditionalProps>,
        leafs: LayoutNode[],
        magnifiedNodeSizePct: number,
        boundingRect: Dimensions
    ) {
        updateEphemeralNodePropsImpl(this, node, addlPropsMap, leafs, magnifiedNodeSizePct, boundingRect);
    }

    /**
     * Callback that is invoked when a drag operation completes and the pending action should be committed.
     */
    onDrop() {
        if (this.pendingTreeAction.currentValueAtom()) {
            this.treeReducer({
                type: LayoutTreeActionType.CommitPendingAction,
            });
        }
    }

    /**
     * Callback that is invoked when the TileLayout container is being resized.
     */
    onContainerResize = (_rect?: DOMRectReadOnly, entry?: ResizeObserverEntry) => {
        // The container changed: what a drag held of it is out of date.
        this.heldContainerRect = undefined;
        const box = entry?.borderBoxSize?.[0];
        this.observedContainerSize = box ? { top: 0, left: 0, width: box.inlineSize, height: box.blockSize } : undefined;
        // The container changed size in the middle of a splitter drag: the drag goes on from the new measure.
        if (this.resizeContext && this.displayContainerRef.current) {
            this.resizeContext.displayContainerRect = this.displayContainerRef.current.getBoundingClientRect();
        }
        try {
            onContainerResizeImpl(this);
        } finally {
            this.observedContainerSize = undefined;
        }
    };

    /**
     * Deferred action to restore animations once the TileLayout container is no longer being resized.
     */
    stopContainerResizing = createStopContainerResizing(this);

    /**
     * Callback to update pending node sizes when a resize handle is dragged.
     */
    onResizeMove(resizeHandle: ResizeHandleProps, x: number, y: number, groupResize: boolean = false) {
        onResizeMoveImpl(this, resizeHandle, x, y, groupResize);
    }

    /**
     * Callback to end the current resize operation and commit its pending action.
     */
    onResizeEnd() {
        onResizeEndImpl(this);
    }

    getNodeByBlockId(blockId: string): LayoutNode {
        return getNodeByBlockIdImpl(this, blockId);
    }

    getNodeAdditionalPropertiesById(nodeId: string): LayoutNodeAdditionalProps {
        return getNodeAdditionalPropertiesByIdImpl(this, nodeId);
    }

    getNodeAdditionalProperties(node: LayoutNode): LayoutNodeAdditionalProps {
        return getNodeAdditionalPropertiesByIdImpl(this, node.id);
    }

    getNodeTransformById(nodeId: string): CSSProperties {
        return getNodeTransformByIdImpl(this, nodeId);
    }

    getNodeTransform(node: LayoutNode): CSSProperties {
        return getNodeTransformByIdImpl(this, node.id);
    }

    /** The on-screen size of the pane being dragged, when it is a minimized pane in this tab. */
    private draggedChipSize(nodeId: string | undefined): { width: number; height: number } | undefined {
        if (!nodeId) return undefined;
        const node = findNode(this.treeState.rootNode, nodeId);
        if (!node || node.children?.length || !isNodeLocked(node)) return undefined;
        const rect = this.getNodeRectById(nodeId);
        return rect?.height > 0 && rect?.width > 0 ? { width: rect.width, height: rect.height } : undefined;
    }

    getNodeRectById(nodeId: string): Dimensions {
        return getNodeRectByIdImpl(this, nodeId);
    }

    getNodeRect(node: LayoutNode): Dimensions {
        return getNodeRectByIdImpl(this, node.id);
    }
}
