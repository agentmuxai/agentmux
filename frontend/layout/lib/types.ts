// Copyright 2025, Command Line Inc.
// Copyright 2025-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// SolidJS migration: Jotai Atom<T> → Accessor<T>, React types → solid-js/csstype equivalents.

import type { Accessor } from "solid-js";
import type { JSX } from "solid-js";
import type { Properties as CSSProperties } from "csstype";
import type { LayoutModel } from "./layoutModel";

export enum NavigateDirection {
    Up = 0,
    Right = 1,
    Down = 2,
    Left = 3,
}

export enum DropDirection {
    Top = 0,
    Right = 1,
    Bottom = 2,
    Left = 3,
    OuterTop = 4,
    OuterRight = 5,
    OuterBottom = 6,
    OuterLeft = 7,
    Center = 8,
    /** A band across the whole layout: at its top, in its middle, at its bottom (the wide guides, dropGuides.ts). */
    WideTop = 9,
    WideCenter = 10,
    WideBottom = 11,
    /** A full-height column across the whole layout: at its left edge, at its right edge (the tall guides, dropGuides.ts). */
    WideLeft = 12,
    WideRight = 13,
}

export enum FlexDirection {
    Row = "row",
    Column = "column",
}

/**
 * Represents an operation to insert a node into a tree.
 */
export type MoveOperation = {
    index: number;
    parentId?: string;
    insertAtRoot?: boolean;
    node: LayoutNode;
};

/**
 * Types of actions that modify the layout tree.
 */
export enum LayoutTreeActionType {
    ComputeMove = "computemove",
    Move = "move",
    /** A pane becomes a band across the whole layout (`moveToEdge`, layoutTree.ts). */
    MoveToEdge = "movetoedge",
    Swap = "swap",
    SetPendingAction = "setpending",
    CommitPendingAction = "commitpending",
    ClearPendingAction = "clearpending",
    /** A drop that leaves the dragged pane where it was. Only ever a pending action: it shows the pane's own place as the drop, and committed it changes nothing. */
    Stay = "stay",
    ResizeNode = "resize",
    InsertNode = "insert",
    InsertNodeAtIndex = "insertatindex",
    DeleteNode = "delete",
    FocusNode = "focus",
    MagnifyNodeToggle = "magnify",
    ClearTree = "clear",
    ReplaceNode = "replace",
    SplitHorizontal = "splithorizontal",
    SplitVertical = "splitvertical",
    // Show a leaf as a header chip, or show it again (display mode; its size
    // is kept). layoutMinimize.ts.
    Minimize = "minimize",
    Restore = "restore",
    // Backend-originated: `blockid` was added (in the reducer) as the visible
    // tab of the pane holding `targetblockid` (`CreateBlockInStack`).
    StackPush = "stackpush",
    // Backend-originated: `blockid` was moved (in the reducer) to `position`
    // relative to `targetblockid` — a same-pane reorder or a cross-pane move
    // (`LayoutStackMove`). SPEC_PANE_TAB_DRAG_AND_DROP_2026_09_19.md §4.1.
    StackMove = "stackmove",
    // Backend-originated: `blockid` became the visible tab of its pane
    // (`LayoutStackActivate`). SPEC_PANE_TABS_REDUCER_COMMANDS_2026_09_18.md §3.3.
    StackActivate = "stackactivate",
}

export interface LayoutTreeAction {
    type: LayoutTreeActionType;
}

/** Where a pane moved to the layout's edge goes: across its top, its bottom, or its middle. */
export type LayoutEdge = "top" | "bottom" | "middle" | "left" | "right";

export interface LayoutTreeMoveToEdgeAction extends LayoutTreeAction {
    type: LayoutTreeActionType.MoveToEdge;
    nodeId: string;
    edge: LayoutEdge;
    /** The share of the layout the band takes, a fraction; without it the default third. */
    size?: number;
}

export interface LayoutTreeComputeMoveNodeAction extends LayoutTreeAction {
    type: LayoutTreeActionType.ComputeMove;
    nodeId: string;
    nodeToMoveId: string;
    direction: DropDirection;
    /**
     * The node being moved, when it does NOT live in this tree — i.e. a
     * cross-tab pane drag (SPEC_PANE_DRAG_TO_TAB_2026_07_10.md). Without
     * this, computeMoveNode's findNode(rootNode, nodeToMoveId) lookup
     * fails for a foreign node and no pending action (ghost placeholder)
     * is produced. The computed Move is only ever used as a PREVIEW for
     * cross-tab drags — the actual move commits via RedockFloatingPane,
     * never via a local moveNode of the foreign node.
     */
    nodeToMove?: LayoutNode;
}

export interface LayoutTreeMoveNodeAction extends LayoutTreeAction, MoveOperation {
    type: LayoutTreeActionType.Move;
}

export interface LayoutTreeSwapNodeAction extends LayoutTreeAction {
    type: LayoutTreeActionType.Swap;
    node1Id: string;
    node2Id: string;
}

interface InsertNodeOperation {
    node: LayoutNode;
    magnified?: boolean;
    focused?: boolean;
}

export interface LayoutTreeInsertNodeAction extends LayoutTreeAction, InsertNodeOperation {
    type: LayoutTreeActionType.InsertNode;
}

export interface LayoutTreeInsertNodeAtIndexAction extends LayoutTreeAction, InsertNodeOperation {
    type: LayoutTreeActionType.InsertNodeAtIndex;
    indexArr: number[];
}

export interface LayoutTreeDeleteNodeAction extends LayoutTreeAction {
    type: LayoutTreeActionType.DeleteNode;
    nodeId: string;
}

export interface LayoutTreeStayAction extends LayoutTreeAction {
    type: LayoutTreeActionType.Stay;
    /** The dragged pane. */
    nodeId: string;
}

export interface LayoutTreeSetPendingAction extends LayoutTreeAction {
    type: LayoutTreeActionType.SetPendingAction;
    action: LayoutTreeAction;
}

export interface LayoutTreeCommitPendingAction extends LayoutTreeAction {
    type: LayoutTreeActionType.CommitPendingAction;
}

export interface LayoutTreeClearPendingAction extends LayoutTreeAction {
    type: LayoutTreeActionType.ClearPendingAction;
}

export interface LayoutTreeReplaceNodeAction extends LayoutTreeAction {
    type: LayoutTreeActionType.ReplaceNode;
    targetNodeId: string;
    newNode: LayoutNode;
    focused?: boolean;
}

export interface LayoutTreeSplitHorizontalAction extends LayoutTreeAction {
    type: LayoutTreeActionType.SplitHorizontal;
    targetNodeId: string;
    newNode: LayoutNode;
    position: "before" | "after";
    focused?: boolean;
    // The new node's size as a fraction (0-1) of the target node's CURRENT
    // size at split time. When present, both the new node's size and the
    // target's remaining size are derived from this fraction (instead of
    // `newNode.size` as an absolute value), so the split carves the new
    // node out of the target rather than diluting the shared flex pool of
    // any other siblings. See ANALYSIS_FLOATING_PANE_GHOST_LANDING_DISCONNECT_2026_07_04.md.
    sizeFraction?: number;
    // Keep `newNode.size` as given when there is no `sizeFraction` (a size srv sent), instead of weighing it like the target.
    keepSize?: boolean;
}

export interface LayoutTreeSplitVerticalAction extends LayoutTreeAction {
    type: LayoutTreeActionType.SplitVertical;
    targetNodeId: string;
    newNode: LayoutNode;
    position: "before" | "after";
    focused?: boolean;
    sizeFraction?: number;
    keepSize?: boolean;
}

export interface ResizeNodeOperation {
    nodeId: string;
    size: number;
}

export interface LayoutTreeResizeNodeAction extends LayoutTreeAction {
    type: LayoutTreeActionType.ResizeNode;
    resizeOperations: ResizeNodeOperation[];
}

export interface LayoutTreeMinimizeNodeAction extends LayoutTreeAction {
    type: LayoutTreeActionType.Minimize | LayoutTreeActionType.Restore;
    nodeId: string;
}

export interface LayoutTreeFocusNodeAction extends LayoutTreeAction {
    type: LayoutTreeActionType.FocusNode;
    nodeId: string;
}

export interface LayoutTreeMagnifyNodeToggleAction extends LayoutTreeAction {
    type: LayoutTreeActionType.MagnifyNodeToggle;
    nodeId: string;
    /** false: commit without requesting node focus (a programmatic un-magnify
     *  that must not move the user's focus). Default true. */
    focused?: boolean;
}

export interface LayoutTreeClearTreeAction extends LayoutTreeAction {
    type: LayoutTreeActionType.ClearTree;
}

export interface LayoutNode {
    id: string;
    data?: TabLayoutData;
    children?: LayoutNode[];
    flexDirection: FlexDirection;
    size: number;
    /**
     * Display-mode flag: the pane renders as a header chip; geometry is derived
     * at render time (`updateTreeHelper`) and this node's stored `size` is NEVER
     * touched by minimize — restore is just clearing the flag. The i3 pattern,
     * per `RESEARCH_PANE_MINIMIZE_BEST_PRACTICES_2026_07_16.md` §7. Leaf-only.
     */
    minimized?: true;
    /**
     * LEGACY (pre display-mode model) — original size before minimization;
     * presence indicated the node was minimized via size-squeezing. Migrated to
     * the `minimized` flag by srv when it loads the tree; no new writes.
     */
    minimizedSize?: number;
    /**
     * LEGACY (pre display-mode model) — the flex-unit size a node was locked to
     * while minimized under the size-squeeze model. No new writes, and nothing
     * sizes by it any more: srv's `migrate_legacy_minimize` drops it when it
     * loads the tree, and only the invariant checks (I6/I7) still look for it.
     */
    minimizedLockedSize?: number;
    /**
     * Set when a pane was minimized from a solo Row slot (parent flex-direction = Row).
     * Instead of shrinking horizontally, the pane slips its header into the adjacent
     * column. Stores restore context so the operation is fully reversible.
     * Never coexists with `minimizedSize`.
     */
    slipMinimize?: {
        /** Node ID of the Column the pane slipped into. */
        targetColumnId: string;
        /** Original width (row-slot size) before the slip. */
        originalRowSize: number;
        /** Original index in the Row's children array. */
        originalRowIndex: number;
        /** True when the target was a leaf converted to a Column during slip — restore must unwrap it. */
        targetWasLeaf: boolean;
    };
    /**
     * Set when this Column branch was dissolved because all its leaf children became
     * minimized. The column is removed from its Row slot and re-inserted at the top of
     * an adjacent column. Individual leaf children retain their `minimizedSize` values.
     * Clicking any child's minimize button undissolves this column first, then restores
     * the child. Never coexists with `minimizedSize` or `slipMinimize` (those are
     * leaf-only fields).
     */
    columnDissolve?: {
        /** ID of the Column this branch was inserted into. */
        targetColumnId: string;
        /** Original width (Row-slot size) before dissolve. */
        originalRowSize: number;
        /** Original index in the Row's children array. */
        originalRowIndex: number;
        /** True when the target was a plain leaf converted to a Column during dissolve — restore must unwrap it. */
        targetWasLeaf: boolean;
    };
    /**
     * Prevents `balanceNode` from hoisting this branch's single grandchild when the
     * branch has exactly one child that is itself a branch. Set on the Row parent of a
     * slipped pane so the Row(→Column) direction-alternation is preserved even though
     * the Row only has one child during the minimized state.
     * Cleared on restore.
     */
    _slipAnchor?: true;
}

export type LayoutTreeStateSetter = (value: LayoutState) => void;

export type LayoutTreeState = {
    rootNode: LayoutNode;
    focusedNodeId?: string;
    magnifiedNodeId?: string;
    leafOrder?: LeafOrderEntry[];
    pendingBackendActions: LayoutActionData[];
};

// SolidJS: ContentRenderer returns a JSX.Element (SolidJS component output)
export type ContentRenderer = (nodeModel: NodeModel) => JSX.Element;
export type PreviewRenderer = (nodeModel: NodeModel) => JSX.Element;

export const DefaultNodeSize = 10;

export interface TileLayoutContents {
    tabId?: string;
    className?: string;
    gapSizePx?: number;
    renderContent: ContentRenderer;
    renderPreview?: PreviewRenderer;
    onNodeDelete?: (data: TabLayoutData) => Promise<void>;
    /** See `LayoutModel.beforeNodeDelete`. */
    beforeNodeDelete?: (data: TabLayoutData, hooks?: BeforeDeleteHooks) => Promise<boolean>;
    getCursorPoint?: () => Point;
}

export interface ResizeHandleProps {
    id: string;
    parentNodeId: string;
    /** Child-array index of the pane on the BEFORE side of this handle. */
    parentIndex: number;
    /**
     * Child-array index of the pane on the AFTER side.
     *
     * Usually `parentIndex + 1`, but NOT always: a slip child (a minimized
     * pane docked onto a sibling — see `resolveRowSlipTargets`) contributes
     * zero main-axis extent, so the two expanded panes on either side of it
     * render flush and share a single real boundary. The handle for that
     * boundary spans the slip child, making the two indices non-adjacent.
     *
     * `onResizeMove` must read this rather than assuming `parentIndex + 1`
     * — assuming it resolved the *minimized* pane as the after-node, whose
     * own locked-edge guard then rejected the drag, which is why such a
     * boundary previously got no working handle at all.
     */
    afterIndex: number;
    centerPx: number;
    /** Start of the handle's span on the perpendicular axis (container-local px).
     *  Row handle → top edge; Column handle → left edge. */
    perpMinPx: number;
    /** End of the handle's span on the perpendicular axis (container-local px).
     *  Row handle → bottom edge; Column handle → right edge. */
    perpMaxPx: number;
    transform: CSSProperties;
    flexDirection: FlexDirection;
    /** Half the handle's thickness on the main axis, when it is not the
     *  usual `resizeHandleSizePx / 2`: a handle on a collapsed chip's edge is
     *  clamped to a third of the chip (extendResizeHandlesThroughChips), and
     *  anything hit-testing a handle by `centerPx` must use the same extent. */
    halfSizePx?: number;
}

export interface LayoutNodeAdditionalProps {
    treeKey: string;
    transform?: CSSProperties;
    rect?: Dimensions;
    pixelToSizeRatio?: number;
    resizeHandles?: ResizeHandleProps[];
}

/**
 * NodeModel — reactive accessors replace Jotai atoms.
 * All Atom<T> fields become Accessor<T> (SolidJS signal getters — call them as functions).
 */
/** What the close gives `beforeNodeDelete` to tell the pane what it is waiting for. */
export interface BeforeDeleteHooks {
    /** A person's answer to a prompt is awaited: the prompt is the indicator, so the pane shows its
     *  normal look meanwhile and goes back to closing if the answer is yes. */
    asking(answer: Promise<boolean>): Promise<boolean>;
}

export interface NodeModel {
    additionalProps: Accessor<LayoutNodeAdditionalProps>;
    innerRect: Accessor<CSSProperties>;
    blockNum: Accessor<number>;
    numLeafs: Accessor<number>;
    nodeId: string;
    /**
     * The `LayoutModel` that owns this leaf's own tab — i.e. the tab this
     * pane actually lives in, NOT necessarily "whichever tab is globally
     * active right now". Deliberately a plain field, captured once at
     * construction from `getNodeModel`'s own `model` parameter (which IS
     * the correct, tab-scoped model for this node by construction — no
     * lookup, no timing dependency).
     *
     * Exists because `getLayoutModelForStaticTab()` (a non-reactive read of
     * `atoms.activeTabId()`) is WRONG for a pane's own persistent chrome
     * actions (`renderPaneChromeShell`'s "+"/close/switch handlers,
     * `buildAgentPaneChromeModel`/`buildTermPaneChromeModel`'s own
     * tab-switch/close, `PaneLeafChrome`'s stack lookup) whenever this
     * leaf's tab isn't the one that happened to be globally active at the
     * single moment chrome first constructed. That is not a rare race:
     * `createTab()` (`tab-actions.ts`) builds a new tab's entire
     * default-preset layout (`applyTabPreset`, including its default agent
     * pane) while the tab is still `activate: false` — deliberately, per
     * SPEC_TAB_CREATION_REVEAL_ARCHITECTURE_2026_09_16.md — and only calls
     * `setActiveTab` afterward. Any hoisted chrome that constructs during
     * that window (which it always does, for the default agent pane) used
     * to permanently latch the PREVIOUS tab's `LayoutModel`: every
     * subsequent "+"/close/switch on that exact pane silently targeted the
     * wrong tab's tree forever (a `findNode` miss with no error surfaced to
     * the user — see docs/specs/SPEC_PANE_CHROME_LAYOUT_MODEL_TAB_BINDING_2026_09_18.md).
     * This field removes the dependency on timing entirely: it is correct
     * by construction, regardless of which tab was active when chrome
     * mounted.
     */
    layoutModel: LayoutModel;
    /**
     * Deliberately a PLAIN, non-reactive field — captured once when this
     * NodeModel is created (see `layoutNodeModels.ts`'s `getNodeModel`), not
     * re-derived if the leaf's active stack member changes later. Every
     * existing consumer (`block.tsx`, `blockframe.tsx`, every `ViewModel`)
     * depends on this staying frozen for the component's mount lifetime —
     * that IS the "one instance, one immutable blockId" contract
     * (`frontend/app/block/block.tsx`'s own header comment).
     *
     * For a leaf-level component that needs to track the CURRENTLY ACTIVE
     * stack member across a switch (without itself remounting), use
     * `activeBlockId` below instead — do not make this field reactive.
     * `docs/specs/SPEC_PANE_TAB_SWITCH_CHROME_STABILITY_2026_09_07.md` §2.2
     * explains why converting this field wholesale would touch every pane
     * type for no benefit; the additive field is the deliberate fix.
     */
    blockId: string;
    /**
     * The leaf's currently active stack member, reactive. `undefined` on a
     * `NodeModel` predating this field (defensive fallback for any caller
     * constructing one outside `getNodeModel`, e.g. in a test) — callers
     * should fall back to the plain `blockId` field above in that case.
     *
     * Added by `SPEC_PANE_TAB_SWITCH_CHROME_STABILITY_2026_09_07.md`'s
     * agent-pane implementation so leaf-level chrome (a pane header, a
     * hoisted tab strip) can stay mounted across an in-pane tab switch and
     * still know which stack member is active, without requiring `blockId`
     * itself to become reactive. Backed by the same `localTreeStateAtom()` +
     * live tree lookup pattern already proven safe in
     * `agent-view.tsx`'s own (now-superseded-by-this) `activeBlockId` memo —
     * re-derives from current tree state on every read, never a cached
     * field, so it stays correct regardless of whether this NodeModel
     * itself is ever evicted.
     */
    activeBlockId?: Accessor<string>;
    /**
     * The tab whose content the pane shows in front, where that is not `activeBlockId`: while the active tab
     * is dragged out of the pane and has left it, the tab that takes its place (app/tab/pane-leaf-state.ts
     * `useShownBlockId`). Set on the node model the pane's chrome gets; the strip marks this tab in front.
     */
    shownBlockId?: Accessor<string>;
    /**
     * The `ViewModel` instance the leaf's currently-mounted `Block` owns, or
     * `null` in the brief window between an old stack member's `Block`
     * unmounting and the new one's mounting. Pushed by `block.tsx` itself
     * (`setActiveViewModel`, below) — deliberately NOT read from the global
     * block-component registry (`frontend/app/store/block-component-registry.ts`),
     * which is a plain `Map` (not reactive) and, more fundamentally, does
     * not survive `Block`'s own dispose-on-unmount: the inner per-block
     * remount this feature introduces (`pane-leaf-chrome.tsx`) unmounts
     * `Block` on every switch, including a repeat one, so by the time a
     * user switches back to a previously-seen member its old registry entry
     * is already gone. This is the one live pointer hoisted chrome has to a
     * callable `ViewModel` for `renderPaneChrome`/`setProgressBarMount`.
     */
    activeViewModel?: Accessor<ViewModel | null>;
    /**
     * Owner-checked the same way `unregisterBlockComponentModel` already is:
     * `block.tsx` passes the exact registration object it owns, so a
     * stale/delayed cleanup from an older mount can never clobber a newer
     * mount's live registration (the identical race that pattern already
     * guards against).
     */
    setActiveViewModel?: (vm: ViewModel | null, owner: object) => void;
    addEphemeralNodeToLayout: () => void;
    animationTimeS: Accessor<number>;
    isResizing: Accessor<boolean>;
    /**
     * True ONLY when a resize handle (splitter) is being dragged.
     * Unlike `isResizing`, does NOT flip on window/container resize.
     * Codex P2 on PR #1057.
     */
    isSplitterDragging: Accessor<boolean>;
    /** True when the splitter being dragged changes this pane's size, so its body holds (pane-body-hold.ts). */
    isSplitterHeld?: Accessor<boolean>;
    isFocused: Accessor<boolean>;
    isMagnified: Accessor<boolean>;
    isMinimized: Accessor<boolean>;
    /** The pane's close was clicked and has not finished (`layoutClosing.ts`). */
    isClosing?: Accessor<boolean>;
    /** The pane's close has passed its guards and its own exit (a fade) is under way (`layoutClosing.ts` `beginLeaving`). */
    isLeaving?: Accessor<boolean>;
    /** A Minimize or Maximize was clicked and its layout change has not been made: the tile is dimmed (`layoutControlMark.ts`). */
    isMarked?: Accessor<boolean>;
    /** How many tabs the closing pane holds (0 when it is not closing); the header says "Closing 5 tabs…". */
    closingTabs?: Accessor<number>;
    /**
     * False when this pane is the LAST expanded (non-minimized) pane in the
     * layout — the window must always keep at least one expanded pane, so the
     * minimize button is hidden and `minimizeNodeToggle` no-ops. Restore is
     * always allowed (true whenever the pane is currently minimized).
     */
    canMinimize: Accessor<boolean>;
    isEphemeral: Accessor<boolean>;
    ready: Accessor<boolean>;
    disablePointerEvents: Accessor<boolean>;
    toggleMagnify: () => void;
    /** `chip`: keep today's header chip instead of merging into a neighbour (Shift on the button). */
    toggleMinimize: (opts?: { chip?: boolean }) => void;
    focusNode: () => void;
    onClose: () => void;
    // DOM refs in SolidJS are plain { current: T | null } objects
    dragHandleRef?: { current: HTMLDivElement | null };
    displayContainerRef: { current: HTMLDivElement | null };
}

export interface NavigationResult {
    success: boolean;
    atLeft?: boolean;
    atTop?: boolean;
    atBottom?: boolean;
    atRight?: boolean;
}
