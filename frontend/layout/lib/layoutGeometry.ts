// Copyright 2025, Command Line Inc.
// Copyright 2025-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { chromeZoomAtom } from "@/app/store/chrome-zoom";
import { batch, untrack } from "solid-js";
import { balanceNode, walkNodes } from "./layoutNode";
import { HeaderHeightPx, MinimizedRowSlotWidthPx } from "./layoutMinimize";
import { isEffectivelyMinimized, reportLayoutViolations } from "./layoutInvariants";
import { resolveRowSlipTargets } from "./layoutSlip";
import { landHeldDrop } from "./heldDrop";
import { settleTreeChange } from "./settlingPass";
import {
    FlexDirection,
    LayoutNode,
    LayoutNodeAdditionalProps,
    LayoutTreeActionType,
    LayoutTreeResizeNodeAction,
    ResizeHandleProps,
} from "./types";
import { setTransform } from "./utils";
import type { LayoutModel } from "./layoutModel";

interface MainAxisAllocation {
    /** Main-axis pixels per child, index-aligned with the children array. */
    px: number[];
    /**
     * Flex-units-per-pixel for the EXPANDED children (minimized chips take
     * fixed pixels off the top first). This is what resize-drag math uses to
     * convert pointer deltas into flex units, so it must describe only the
     * space the flex solver actually distributes.
     */
    pixelToSizeRatio: number;
}

/**
 * Extent (in px) a FULLY-MINIMIZED subtree needs along one axis, once every
 * leaf in it has become a header chip.
 *
 * This must recurse on each branch's own `flexDirection`, not just count
 * leaves: chips only accumulate along the axis their container lays out on,
 * and span (max) across the perpendicular one.
 *
 * - leaf → one chip: a header-height along the vertical axis, a fixed
 *   compact width along the horizontal one.
 * - branch laid out ALONG the measured axis → **sum** of its children
 *   (a stack: N chips take N chip-extents).
 * - branch laid out ACROSS it → **max** of its children
 *   (a strip: N chips side by side still occupy one chip-extent deep).
 *
 * The previous implementation was `countLeafPanes(node) * (Header + gap)` —
 * i.e. sum-always, which silently assumes every branch on the path stacks
 * along the axis being measured. That holds for an all-Column subtree and
 * breaks for any **cross-split** (a branch nested perpendicular to its
 * parent: a Row inside a Column, or the mirror). A fully-minimized Row of
 * 3 panes inside a Column parent was asked for 3 header-heights of height
 * and rendered a single 1-header-high strip of chips, leaving 2
 * header-heights of dead space below it — visible as an empty band between
 * the chip strip and the pane underneath, and reproduced end-to-end in
 * `ANALYSIS_PANE_MINIMIZE_ROW_BRANCH_DISTORTIONS_2026_08_30`
 * §2. The mirrored case UNDER-allocated for the same reason: a
 * fully-minimized Row branch inside a Row parent got one chip's width for
 * N side-by-side chips.
 *
 * `chromeZoom` scales the chip itself (not the gap): the pane header is drawn
 * with `zoom: var(--zoomfactor)`, so it renders `HeaderHeightPx × chromeZoom`
 * px tall. Sizing the chip at the unzoomed 33px let a zoomed-out header leave
 * the pane's content showing beneath it, and clipped a zoomed-in one
 * (REPORT_MINIMIZED_PANE_CHROME_ZOOM_DESYNC_2026_10_10.md).
 *
 * Pure; exported for unit tests.
 */
export function collapsedExtentPx(node: LayoutNode, axisIsVertical: boolean, gapPx: number, chromeZoom = 1): number {
    const kids = node.children;
    if (!kids?.length) {
        return (axisIsVertical ? HeaderHeightPx : MinimizedRowSlotWidthPx) * chromeZoom + gapPx;
    }
    const extents = kids.map((c) => collapsedExtentPx(c, axisIsVertical, gapPx, chromeZoom));
    // A Column lays its children out vertically; a Row, horizontally.
    const laidOutAlongThisAxis = (node.flexDirection === FlexDirection.Column) === axisIsVertical;
    return laidOutAlongThisAxis
        ? extents.reduce((a, b) => a + b, 0)
        : extents.reduce((a, b) => Math.max(a, b), 0);
}

/**
 * Fixed main-axis pixels for a minimized child: a header-height strip per
 * stacked chip in a Column parent, a compact fixed-width chip in a Row parent.
 * Derived fresh every pass — minimize never writes sizes (see layoutMinimize).
 *
 * Delegates to [`collapsedExtentPx`] so a minimized BRANCH is measured by its
 * own internal direction rather than by leaf count — see that function for
 * the cross-split bug this fixes.
 *
 * Gap compensation: each tile's rendered box is inset by `gapSizePx`
 * downstream (`innerRect` computes `calc(size - gapSizePx)` in
 * layoutNodeModels.ts), and the header is --header-height scaled by chrome
 * zoom — so the slot allocation must be zoomed header + gap for the visible
 * box to come out exactly header-sized instead of clipping.
 */
function minimizedFixedPx(node: LayoutNode, parentIsRow: boolean, gapPx: number, chromeZoom: number): number {
    // A Row parent allocates along the horizontal axis; a Column, vertical.
    return collapsedExtentPx(node, !parentIsRow, gapPx, chromeZoom);
}

/**
 * Cross-axis (height) a minimized child needs when its parent is a Row.
 *
 * A single minimized leaf needs one header height. A fully-minimized BRANCH
 * needs however deep its own chip arrangement actually is: a **Column**
 * branch holding N leaves stacks N chips and needs N header-heights, while a
 * **Row** branch holding N leaves lays them side by side and needs only ONE
 * — giving it less produces overlapping/clipped chips, giving it more
 * produces dead space below them (the bug this function exists to prevent,
 * in both directions).
 *
 * An earlier version of this comment claimed "a stack's required extent
 * doesn't depend on which axis it's being measured for." That is true of a
 * stack and false of a strip, and it is exactly why the Row-inside-Column
 * case over-allocated — see [`collapsedExtentPx`]. Pure; exported for unit
 * tests.
 */
export function minimizedCrossAxisPx(child: LayoutNode, gapPx: number, chromeZoom = 1): number {
    return collapsedExtentPx(child, true, gapPx, chromeZoom);
}

/**
 * Derive each child's main-axis pixels: minimized children get fixed
 * chip-sized allocations (scaled down proportionally if the container is too
 * small to fit them all), and the remaining pixels are split among expanded
 * children proportionally to their stored flex sizes — which are never
 * mutated by minimize. `slipChildIds` (Row direction only — see
 * `resolveRowSlipTargets`) marks children that dock onto a sibling instead
 * of claiming a slot at all: they contribute ZERO pixels here (excluded from
 * both the fixed-chip and flex pools), so their would-be space flows
 * entirely to the remaining flex children — the width-reclaim half of the
 * slip requirement. The height/position half (docking the chip visually
 * onto the target) is a separate pass in `updateTreeHelper`. Pure; exported
 * for unit tests.
 */
export function computeMainAxisAllocation(
    children: LayoutNode[],
    nodeIsRow: boolean,
    nodePixels: number,
    getSize: (n: LayoutNode) => number,
    gapPx = 0,
    slipChildIds?: Set<string>,
    chromeZoom = 1
): MainAxisAllocation {
    const isSlip = (c: LayoutNode) => slipChildIds?.has(c.id) ?? false;
    const fixed = children.map((c) =>
        isSlip(c) ? 0 : isEffectivelyMinimized(c) ? minimizedFixedPx(c, nodeIsRow, gapPx, chromeZoom) : 0
    );
    const fixedTotal = fixed.reduce((a, b) => a + b, 0);
    const flexTotal = children.reduce((s, c, i) => (fixed[i] || isSlip(c) ? s : s + getSize(c)), 0);

    // When every child of a Row is a chip, the chips ARE the row's occupants —
    // share the full width among them rather than each taking a fixed
    // `MinimizedRowSlotWidthPx` and leaving dead space to the right. This is
    // reachable only when no sibling is expanded (an expanded sibling would
    // have absorbed them via `resolveRowSlipTargets` instead), so there is no
    // flex child whose space this could steal.
    //
    // Distributed proportionally to each child's own collapsed extent, not
    // strictly equally: an all-leaf row divides evenly (the common case), while
    // a nested fully-minimized Row branch — which genuinely needs N chip-widths
    // for its N side-by-side chips — keeps its larger share.
    //
    // Row-only, deliberately. The Column equivalent is already correct and must
    // not stretch: a fully-minimized Column is handed exactly its collapsed
    // extent by its parent (see `collapsedExtentPx`), so there is nothing left
    // over, and stretching would render chips TALLER than a header.
    const chipsOwnTheRow = nodeIsRow && flexTotal === 0 && fixedTotal > 0;
    const scale = chipsOwnTheRow
        ? nodePixels / fixedTotal
        : fixedTotal > nodePixels && fixedTotal > 0
          ? nodePixels / fixedTotal
          : 1;
    const remainingPx = Math.max(nodePixels - fixedTotal * scale, 0);
    const pixelToSizeRatio =
        flexTotal > 0 && remainingPx > 0
            ? flexTotal / remainingPx
            : children.reduce((s, c) => s + getSize(c), 0) / Math.max(nodePixels, 1);
    const px = children.map((c, i) =>
        isSlip(c) ? 0 : fixed[i] ? fixed[i] * scale : flexTotal > 0 && remainingPx > 0 ? getSize(c) / pixelToSizeRatio : 0
    );
    return { px, pixelToSizeRatio };
}

export { resolveRowSlipTargets };

/**
 * Recursively walks the tree to find leaf nodes, update the resize handles, and compute additional properties for each node.
 * @param model The LayoutModel instance.
 * @param balanceTree Whether the tree should also be balanced as it is walked. Defaults to true.
 */
export function updateTree(model: LayoutModel, balanceTree = true) {
    if (model.displayContainerRef.current) {
        const newLeafs: LayoutNode[] = [];
        const newAdditionalProps = {};

        const pendingAction = model.getter(model.pendingTreeAction.currentValueAtom);
        const resizeAction =
            pendingAction?.type === LayoutTreeActionType.ResizeNode
                ? (pendingAction as LayoutTreeResizeNodeAction)
                : null;
        const resizeHandleSizePx = model.getter(model.resizeHandleSizePx);

        const boundingRect = model.getBoundingRect();

        const magnifiedNodeSize = model.getter(model.magnifiedNodeSizeAtom) ?? 0.8;

        const callback = (node: LayoutNode) =>
            updateTreeHelper(
                model,
                node,
                newAdditionalProps,
                newLeafs,
                resizeHandleSizePx,
                magnifiedNodeSize,
                boundingRect,
                resizeAction
            );
        if (balanceTree) {
            // Minimize is a display mode: geometry for minimized panes is
            // derived inside updateTreeHelper each pass, and stored sizes are
            // never touched — so there are no size locks to enforce here
            // anymore (see layoutMinimize.ts header).
            model.treeState.rootNode = balanceNode(model.treeState.rootNode, callback);
            // Layout doctor (issue #2179): observe the post-normalization tree
            // and log loudly if any structural invariant is broken, so a
            // corruption is attributed at the pass that produced it instead of
            // reconstructed later from db_layout archaeology.
            reportLayoutViolations(model.treeState.rootNode, "updateTree");
        } else walkNodes(model.treeState.rootNode, callback);

        // Process ephemeral node, if present.
        const ephemeralNode = model.getter(model.ephemeralNode);
        if (ephemeralNode) {
            model.updateEphemeralNodeProps(
                ephemeralNode,
                newAdditionalProps,
                newLeafs,
                magnifiedNodeSize,
                boundingRect
            );
        }

        // Every rect is final now, including chips docked inside nested Rows.
        extendResizeHandlesThroughChips(newAdditionalProps, model.treeState.rootNode, resizeHandleSizePx);

        model.treeState.leafOrder = getLeafOrder(newLeafs, newAdditionalProps);
        model.validateFocusedNode(model.treeState.leafOrder);
        model.validateMagnifiedNode(model.treeState.leafOrder, newAdditionalProps);
        model.cleanupNodeModels(model.treeState.leafOrder);
        const sortedLeafs = newLeafs.sort((a, b) => a.id.localeCompare(b.id));

        // Rebuild minimizedNodeIds fresh from the actual `minimized` flags on
        // this pass's leaves — the SAME walk `newLeafs` already comes from,
        // so this is free. minimizedNodeIds only exists to drive the
        // minimize/restore BUTTON ICON (isMinimized/canMinimize in
        // layoutNodeModels.ts); it is not read by any geometry code, which
        // reads `isEffectivelyMinimized`/`node.minimized` directly. Deriving
        // it here instead of incrementally maintaining it (the previous
        // design: _finishToggle add/remove by id) makes it structurally
        // impossible for the button to disagree with the tree — the exact
        // failure mode hit when a minimized leaf got promoted to a branch by
        // an unguarded insert (addIntermediateNode moves `data` into a fresh
        // intermediate child that inherits the leaf's id, but nothing moved
        // `minimized` off the outer node) and the OLD incrementally-tracked
        // set kept referencing that inherited id after it was no longer
        // minimized, showing "Restore" on an expanded pane.
        const newMinimizedIds = new Set(newLeafs.filter((l) => l.minimized).map((l) => l.id));
        batch(() => {
            // The pane a released drop was waiting for has come: the drop is committed (heldDrop.ts).
            landHeldDrop(model, sortedLeafs);
            // Before the write: a pane that left starts the others' glide from the rects they show now.
            settleTreeChange(model, sortedLeafs, newAdditionalProps);
            model.setter(model.leafs, sortedLeafs);
            model.setter(model.leafOrder, model.treeState.leafOrder);
            model.setter(model.additionalProps, newAdditionalProps);
            model.minimizedNodeIds._set(newMinimizedIds);
        });
    }
}

/**
 * Where every pane of `rootNode` would sit in `model`'s container: the layout pass of `updateTree`, run on
 * the given tree alone (a copy; it is balanced in place) and returning the rects instead of publishing
 * them. The model's container, gap and chrome zoom are used as they are, so this is the geometry the tree
 * gets once it is the model's tree. Used to show where a drop will leave every pane.
 */
export function computeNodeRects(model: LayoutModel, rootNode: LayoutNode): Record<string, Dimensions> {
    const props: Record<string, LayoutNodeAdditionalProps> = {};
    const leafs: LayoutNode[] = [];
    const boundingRect = model.getBoundingRect();
    // The layout pass reads the tree, the gap and the last magnified/ephemeral ids from the model; nothing it
    // reads is written, so a view over the model with this tree is all it needs.
    const shadow = Object.create(model, {
        treeState: { value: { ...model.treeState, rootNode } },
    }) as LayoutModel;
    const resizeHandleSizePx = model.getter(model.resizeHandleSizePx);
    const magnifiedNodeSize = model.getter(model.magnifiedNodeSizeAtom) ?? 0.8;
    balanceNode(rootNode, (node) =>
        updateTreeHelper(shadow, node, props, leafs, resizeHandleSizePx, magnifiedNodeSize, boundingRect, undefined)
    );
    const rects: Record<string, Dimensions> = {};
    for (const [id, p] of Object.entries(props)) if (p.rect) rects[id] = p.rect;
    return rects;
}

/** Lay out a leaf: record it, and give a lone root leaf the whole container. */
function placeLeaf(
    model: LayoutModel,
    node: LayoutNode,
    additionalPropsMap: Record<string, LayoutNodeAdditionalProps>,
    leafs: LayoutNode[],
    boundingRect: Dimensions
) {
    leafs.push(node);
    let addlProps = additionalPropsMap[node.id];

    // BUG FIX: When a single leaf is the root node, it won't have additionalProps
    // because those are normally set by the parent node processing its children.
    // We need to create additionalProps for the root leaf using the full boundingRect.
    if (!addlProps && node.id === model.treeState.rootNode?.id) {
        const transform = setTransform(boundingRect);
        addlProps = {
            rect: boundingRect,
            transform,
            treeKey: "0",
        };
        additionalPropsMap[node.id] = addlProps;
    }

    if (addlProps) {
        // Magnified pane is now rendered in a separate overlay container (MagnifiedPaneOverlay),
        // so we no longer override its transform/z-index here. The tile-node slot stays at its
        // original position but is hidden via CSS (tile-hidden class).
        if (model.lastMagnifiedNodeId === node.id) {
            addlProps.transform.zIndex = "var(--z-layout-last-magnified)";
        } else if (model.lastEphemeralNodeId === node.id) {
            addlProps.transform.zIndex = "var(--z-layout-last-ephemeral)";
        }
    }
}

/** What the phases of laying out one branch node share. */
interface BranchGeometry {
    node: LayoutNode;
    children: LayoutNode[];
    additionalProps: LayoutNodeAdditionalProps;
    nodeRect: Dimensions;
    nodeIsRow: boolean;
    gapPx: number;
    chromeZoom: number;
    alloc: MainAxisAllocation;
    slipTargets: Map<string, LayoutNode>;
    slipChildIds: Set<string>;
}

/** Phase A of a branch: the base rect of every child. */
function layoutChildRects(g: BranchGeometry, additionalPropsMap: Record<string, LayoutNodeAdditionalProps>) {
    const { children, additionalProps, nodeRect, nodeIsRow, gapPx, chromeZoom, alloc } = g;
    // Phase A — base rect for every child. A slip child gets zero main-axis
    // width here (via `alloc.px[i]` above) — a placeholder Phase B replaces
    // with its docked chip rect. A minimized child renders as a chip: in a
    // Row parent its cross-axis (height) is clamped to its stacked-chip
    // total — one header height per leaf, via the SAME minimizedFixedPx
    // formula the main-axis allocation uses, not just HeaderHeightPx. A
    // fully-minimized BRANCH holding N leaves needs N header-heights of
    // cross-axis space: without this, the branch's own rect stays
    // full-height while its recursive Column layout only fills the top
    // N*(header+gap) px of it, leaving dead space below the chip stack.
    let lastChildRect: Dimensions;
    children.forEach((child, i) => {
        const minimizedChild = isEffectivelyMinimized(child);
        const rect: Dimensions = {
            top: !nodeIsRow && lastChildRect ? lastChildRect.top + lastChildRect.height : nodeRect.top,
            left: nodeIsRow && lastChildRect ? lastChildRect.left + lastChildRect.width : nodeRect.left,
            width: nodeIsRow ? alloc.px[i] : nodeRect.width,
            height: nodeIsRow
                ? minimizedChild
                    ? Math.min(minimizedCrossAxisPx(child, gapPx, chromeZoom), nodeRect.height)
                    : nodeRect.height
                : alloc.px[i],
        };
        additionalPropsMap[child.id] = {
            rect,
            transform: setTransform(rect),
            treeKey: `${additionalProps.treeKey}.${i}`,
        };
        lastChildRect = rect;
    });
}

/** Phase B of a branch (Row only): dock the slip children's chips onto their targets. */
function dockSlipChildren(g: BranchGeometry, additionalPropsMap: Record<string, LayoutNodeAdditionalProps>) {
    const { children, nodeIsRow, gapPx, chromeZoom, slipTargets, slipChildIds } = g;
    // Phase B (Row only) — dock each slip child's header chip(s) onto its
    // target: shrink the target's rect and push it down to make room above
    // it, then stack the slip children's own chips in that reserved space
    // in row order. Grouped by target so multiple simultaneous slips onto
    // the same anchor stack predictably. Mutates additionalPropsMap entries
    // Phase A already wrote — this is why resize-handle generation (Phase C)
    // reads rects back from the map instead of a loop-local variable.
    if (nodeIsRow && slipChildIds.size > 0) {
        const slipsByTargetId = new Map<string, LayoutNode[]>();
        for (const child of children) {
            const target = slipTargets.get(child.id);
            if (!target) continue;
            const list = slipsByTargetId.get(target.id) ?? [];
            list.push(child);
            slipsByTargetId.set(target.id, list);
        }
        for (const [targetId, slipChildren] of slipsByTargetId) {
            const targetProps = additionalPropsMap[targetId];
            if (!targetProps?.rect) continue;
            const originalTop = targetProps.rect.top;
            const totalSlipHeight = slipChildren.reduce((s, c) => s + minimizedCrossAxisPx(c, gapPx, chromeZoom), 0);
            const clampedSlipHeight = Math.min(totalSlipHeight, targetProps.rect.height);
            // Scale EACH chip down proportionally when the group's combined
            // height exceeds the target's available space (several minimized
            // panes converging on one small anchor) — mirrors
            // computeMainAxisAllocation's `scale` factor for its analogous
            // fixed-chip path. Without this, chips were sized at their raw
            // unclamped height and the stack overflowed past
            // originalTop + clampedSlipHeight, outside the row's bounds
            // [reagent P1].
            const scale = totalSlipHeight > clampedSlipHeight && totalSlipHeight > 0 ? clampedSlipHeight / totalSlipHeight : 1;
            const shrunkRect: Dimensions = {
                ...targetProps.rect,
                top: originalTop + clampedSlipHeight,
                height: targetProps.rect.height - clampedSlipHeight,
            };
            additionalPropsMap[targetId] = {
                ...targetProps,
                rect: shrunkRect,
                transform: setTransform(shrunkRect),
            };
            let chipTop = originalTop;
            for (const slipChild of slipChildren) {
                const chipHeight = minimizedCrossAxisPx(slipChild, gapPx, chromeZoom) * scale;
                const chipRect: Dimensions = {
                    top: chipTop,
                    left: shrunkRect.left,
                    width: shrunkRect.width,
                    height: chipHeight,
                };
                additionalPropsMap[slipChild.id] = {
                    ...additionalPropsMap[slipChild.id],
                    rect: chipRect,
                    transform: setTransform(chipRect),
                };
                chipTop += chipHeight;
            }
        }
    }
}

/**
 * The resize handle on the boundary between the children at `beforeIdx` and `afterIdx`, or null
 * when their final rects share no edge to drag.
 */
function resizeHandleBetween(
    g: BranchGeometry,
    additionalPropsMap: Record<string, LayoutNodeAdditionalProps>,
    resizeHandleSizePx: number,
    beforeIdx: number,
    afterIdx: number
): ResizeHandleProps | null {
    const { node, children, nodeIsRow } = g;
    const i = afterIdx;
    const child = children[i];
    const prevChild = children[beforeIdx];
    const prevRect = additionalPropsMap[prevChild.id].rect;
    const afterRect = additionalPropsMap[child.id].rect;

    // Perpendicular span = the INTERSECTION of both flanking panes' FINAL
    // rects, not just the before-pane's.
    //
    // It matters whenever this handle spans a slipped chip. In the
    // right-preferred `A | B(minimized) | C` case, Phase B docks B onto C
    // and pushes C's top DOWN by a chip height while A keeps its full
    // height — so A and C only share an edge over the shorter overlap.
    // Deriving the span from A alone put the handle's upper segment
    // alongside B's locked chip, where it intercepted pointer events and
    // offered to resize A against C from an edge those two panes do not
    // actually share (codex P2 on PR #2855).
    //
    // For two ordinary siblings the rects span the perpendicular axis
    // identically, so the intersection is exactly the old value and
    // nothing changes.
    const perpStart = nodeIsRow
        ? Math.max(prevRect.top, afterRect.top)
        : Math.max(prevRect.left, afterRect.left);
    const perpEnd = nodeIsRow
        ? Math.min(prevRect.top + prevRect.height, afterRect.top + afterRect.height)
        : Math.min(prevRect.left + prevRect.width, afterRect.left + afterRect.width);
    const perpExtent = perpEnd - perpStart;
    // No overlap at all — e.g. a saturated slip group consumed the whole
    // host (see layoutModel.test.ts's zero-height-anchor case). There is no
    // shared edge to drag, so emit nothing, but the after-pane still
    // becomes the next pair's before-side.
    if (perpExtent <= 0) {
        return null;
    }
    const halfResizeHandleSizePx = resizeHandleSizePx / 2;
    const resizeHandleDimensions: Dimensions = {
        top: nodeIsRow ? perpStart : prevRect.top + prevRect.height - halfResizeHandleSizePx,
        left: nodeIsRow ? prevRect.left + prevRect.width - halfResizeHandleSizePx : perpStart,
        width: nodeIsRow ? resizeHandleSizePx : perpExtent,
        height: nodeIsRow ? perpExtent : resizeHandleSizePx,
    };
    return {
        // Keyed on the BEFORE index — still unique, since each pane is
        // the before-side of at most one boundary.
        id: `${node.id}-${beforeIdx}`,
        parentNodeId: node.id,
        parentIndex: beforeIdx,
        afterIndex: i,
        transform: setTransform(resizeHandleDimensions, true, false),
        flexDirection: node.flexDirection,
        centerPx: (nodeIsRow ? resizeHandleDimensions.left : resizeHandleDimensions.top) + halfResizeHandleSizePx,
        perpMinPx: nodeIsRow ? resizeHandleDimensions.top : resizeHandleDimensions.left,
        perpMaxPx: nodeIsRow
            ? resizeHandleDimensions.top + resizeHandleDimensions.height
            : resizeHandleDimensions.left + resizeHandleDimensions.width,
    };
}

/** Phase C of a branch: the resize handles between consecutive rendered children. */
function buildResizeHandles(
    g: BranchGeometry,
    additionalPropsMap: Record<string, LayoutNodeAdditionalProps>,
    resizeHandleSizePx: number
): ResizeHandleProps[] {
    const { children, nodeIsRow, slipChildIds } = g;
    // Phase C — resize handles between consecutive REAL (non-minimized,
    // non-slip) slots only; a minimized/slip edge gets no handle at all —
    // chip geometry is derived, there is nothing to resize. Reads FINAL
    // rects from additionalPropsMap (not a loop-local value) since Phase B
    // may have adjusted a target's rect after Phase A first computed it.
    // parentIndex is the child-array index (i - 1), not resizeHandles.length
    // — onResizeMove uses it to look up flanking children by that index, and
    // Phase B never removes entries from children, only adjusts rects.
    const resizeHandles: ResizeHandleProps[] = [];
    // Walk the children and pair up consecutive RENDERED slots.
    //
    // A slip child is skipped over rather than breaking the chain: it
    // contributes zero main-axis extent (Phase B docks its chip onto a
    // sibling), so the expanded panes either side of it render FLUSH and
    // share one real boundary. Pairing only on adjacent array indices left
    // that boundary with no handle at all — `A | B(minimized) | C` produced
    // ZERO handles while A and C sat edge-to-edge with nothing to drag.
    //
    // An ordinary minimized child — one with its own chip slot — occupies
    // real extent, so its neighbours are not adjacent and one handle
    // spanning it would float on top of the chip.
    //
    // In a Column the chain is NOT reset: the expanded panes above and below
    // a run of chip slots still get a handle, placed at the upper pane's
    // bottom edge, and `extendResizeHandlesThroughChips` (run once the whole
    // tree is laid out) adds one at every chip edge below it, each resizing
    // the same two panes (SPEC_RESIZE_THROUGH_COLLAPSED_PANES_2026_10_03.md).
    // In a Row (where a chip slot means every child is minimized) the chain
    // still resets.
    let beforeIdx = -1;
    for (let i = 0; i < children.length; i++) {
        const child = children[i];
        if (slipChildIds.has(child.id)) continue; // zero extent — span it
        if (isEffectivelyMinimized(child)) {
            if (nodeIsRow) beforeIdx = -1; // real chip slot — neighbours aren't adjacent
            continue;
        }
        if (beforeIdx < 0) {
            beforeIdx = i;
            continue;
        }
        const handle = resizeHandleBetween(g, additionalPropsMap, resizeHandleSizePx, beforeIdx, i);
        if (handle) resizeHandles.push(handle);
        beforeIdx = i;
    }
    return resizeHandles;
}

/**
 * Per-node callback that is invoked recursively to find leaf nodes, update the resize handles, and compute additional properties.
 * @param model The LayoutModel instance.
 * @param node The node for which to update the resize handles and additional properties.
 * @param additionalPropsMap The new map that will contain the updated additional properties for all nodes in the tree.
 * @param leafs The new list that will contain all the leaf nodes in the tree.
 * @param resizeHandleSizePx The resize handle size in CSS pixels.
 * @param magnifiedNodeSizePct The magnified node size as a percentage.
 * @param boundingRect The bounding rect of the layout container.
 * @param resizeAction The pending resize action, if any.
 */
function updateTreeHelper(
    model: LayoutModel,
    node: LayoutNode,
    additionalPropsMap: Record<string, LayoutNodeAdditionalProps>,
    leafs: LayoutNode[],
    resizeHandleSizePx: number,
    magnifiedNodeSizePct: number,
    boundingRect: Dimensions,
    resizeAction?: LayoutTreeResizeNodeAction
) {
    if (!node.children?.length) {
        placeLeaf(model, node, additionalPropsMap, leafs, boundingRect);
        return;
    }

    function getNodeSize(node: LayoutNode) {
        return resizeAction?.resizeOperations.find((op) => op.nodeId === node.id)?.size ?? node.size;
    }

    const additionalProps: LayoutNodeAdditionalProps = additionalPropsMap.hasOwnProperty(node.id)
        ? additionalPropsMap[node.id]
        : { treeKey: "0" };

    const nodeRect: Dimensions = node.id === model.treeState.rootNode.id ? boundingRect : additionalProps.rect;
    const nodeIsRow = node.flexDirection === FlexDirection.Row;
    const nodePixels = nodeIsRow ? nodeRect.width : nodeRect.height;
    const gapPx = model.gapSizePx();
    // Minimized chips are header-sized, and the header scales with chrome
    // zoom. Untracked: an effect that happens to call updateTree must not
    // start re-running on zoom; useTileLayout re-runs layout on zoom itself.
    const chromeZoom = untrack(chromeZoomAtom);

    // Row-only: resolve which children dock onto a sibling instead of
    // claiming their own row-slot. Column direction never slips — a
    // minimized Column child already renders correctly in place (header
    // height, stacked with its siblings, no dead space). Restored per
    // docs/retro/retro-minimize-display-mode-lost-slip-requirement-2026-07-17.md
    // — SPEC_PANE_MINIMIZE_REFINEMENTS_2026_06_24.md /
    // SPEC_PANE_MINIMIZE_COLUMN_DISSOLVE_2026_06_27.md's original requirement,
    // reimplemented as derived geometry instead of tree surgery.
    const slipTargets = nodeIsRow ? resolveRowSlipTargets(node.children) : new Map<string, LayoutNode>();
    const slipChildIds = new Set(slipTargets.keys());

    const alloc = computeMainAxisAllocation(
        node.children,
        nodeIsRow,
        nodePixels,
        getNodeSize,
        gapPx,
        slipChildIds,
        chromeZoom
    );
    const pixelToSizeRatio = alloc.pixelToSizeRatio;

    const g: BranchGeometry = {
        node,
        children: node.children,
        additionalProps,
        nodeRect,
        nodeIsRow,
        gapPx,
        chromeZoom,
        alloc,
        slipTargets,
        slipChildIds,
    };
    layoutChildRects(g, additionalPropsMap);
    dockSlipChildren(g, additionalPropsMap);
    const resizeHandles = buildResizeHandles(g, additionalPropsMap, resizeHandleSizePx);

    additionalPropsMap[node.id] = {
        ...additionalProps,
        ...(node.data?.blockId ? { rect: nodeRect } : {}),
        pixelToSizeRatio,
        resizeHandles,
    };
}

/** How close two edges must be, in CSS px, to count as the same edge. */
const EDGE_EPSILON_PX = 0.5;

/** One stretch of a horizontal edge: where it is and the span it covers. */
interface EdgeSegment {
    edge: number;
    min: number;
    max: number;
}

/** Merge segments on the same edge whose spans overlap or touch. */
function mergeSegments(segments: EdgeSegment[]): EdgeSegment[] {
    const sorted = [...segments].sort((a, b) => a.edge - b.edge || a.min - b.min);
    const out: EdgeSegment[] = [];
    for (const s of sorted) {
        const last = out[out.length - 1];
        if (last && Math.abs(last.edge - s.edge) < EDGE_EPSILON_PX && s.min <= last.max + EDGE_EPSILON_PX) {
            last.max = Math.max(last.max, s.max);
        } else {
            out.push({ ...s });
        }
    }
    return out;
}

/** The parts of `seg` not already covered by `covered` segments on the same edge. */
function uncoveredParts(seg: EdgeSegment, covered: EdgeSegment[]): EdgeSegment[] {
    let parts: EdgeSegment[] = [seg];
    for (const c of covered) {
        if (Math.abs(c.edge - seg.edge) >= EDGE_EPSILON_PX) continue;
        parts = parts.flatMap((p) => {
            if (c.max <= p.min || c.min >= p.max) return [p];
            const left = c.min > p.min ? [{ ...p, max: c.min }] : [];
            const right = c.max < p.max ? [{ ...p, min: c.max }] : [];
            return [...left, ...right];
        });
    }
    return parts.filter((p) => p.max - p.min > EDGE_EPSILON_PX);
}

/**
 * Make every edge of a run of collapsed panes a resize handle for the expanded
 * panes either side (SPEC_RESIZE_THROUGH_COLLAPSED_PANES_2026_10_03.md).
 *
 * Runs once per layout pass, after every node's rect is final. For each
 * handle between vertically stacked panes it walks down from the handle's
 * edge through the collapsed nodes that start there, and adds a handle at
 * each edge they end on. A collapsed node is a minimized leaf or a fully
 * minimized branch: a Column's own chip slots, chips side by side in a
 * collapsed Row, or chips docked onto the top of the lower pane inside a
 * nested Row (Phase B, which lays out only after the Column's own handles
 * exist, hence a separate pass). Every chip starting at an edge is followed,
 * and chips ending on the same edge share one handle spanning all of them.
 * Every added handle copies the original's pair (`parentIndex`/`afterIndex`),
 * so dragging it resizes the same two expanded panes and never a chip.
 *
 * A grab zone reaches at most a third into a chip on either side, so a
 * chip's middle stays a click target whatever the tile gap (spec R6); the
 * handle's `halfSizePx` records the clamped extent.
 */
export function extendResizeHandlesThroughChips(
    additionalPropsMap: Record<string, LayoutNodeAdditionalProps>,
    rootNode: LayoutNode | undefined,
    resizeHandleSizePx: number
): void {
    const chips: Dimensions[] = [];
    const collect = (node: LayoutNode) => {
        if (isEffectivelyMinimized(node)) {
            const rect = additionalPropsMap[node.id]?.rect;
            if (rect && rect.height > 0) chips.push(rect);
        }
        node.children?.forEach(collect);
    };
    if (rootNode) collect(rootNode);
    if (chips.length === 0) return;

    const overlaps = (r: Dimensions, s: EdgeSegment) => r.left < s.max && r.left + r.width > s.min;
    const startingAt = (s: EdgeSegment) => chips.filter((r) => Math.abs(r.top - s.edge) < EDGE_EPSILON_PX && overlaps(r, s));
    const endingAt = (s: EdgeSegment) =>
        chips.filter((r) => Math.abs(r.top + r.height - s.edge) < EDGE_EPSILON_PX && overlaps(r, s));

    for (const props of Object.values(additionalPropsMap)) {
        const handles = props.resizeHandles;
        if (!handles?.length) continue;
        const added: ResizeHandleProps[] = [];
        for (const handle of handles) {
            if (handle.flexDirection !== FlexDirection.Column) continue;
            let frontier: EdgeSegment[] = [{ edge: handle.centerPx, min: handle.perpMinPx, max: handle.perpMaxPx }];
            // Edges already given a handle. A collapsed branch and its own
            // chips can reach the same edge in different steps; only the
            // part not yet covered gets a handle, and only it is walked on.
            const emitted: EdgeSegment[] = [...frontier];
            let n = 0;
            // Every step moves strictly down (chips have height), so this ends.
            for (let step = 0; frontier.length > 0 && step < 64; step++) {
                const next: EdgeSegment[] = [];
                for (const seg of frontier) {
                    for (const chip of startingAt(seg)) {
                        next.push({
                            edge: chip.top + chip.height,
                            min: Math.max(seg.min, chip.left),
                            max: Math.min(seg.max, chip.left + chip.width),
                        });
                    }
                }
                frontier = mergeSegments(next).flatMap((seg) => uncoveredParts(seg, emitted));
                emitted.push(...frontier);
                for (const seg of frontier) {
                    const neighbours = [...endingAt(seg), ...startingAt(seg)];
                    const thinnest = Math.min(...neighbours.map((r) => r.height));
                    const half = Math.min(resizeHandleSizePx / 2, thinnest / 3);
                    const dims: Dimensions = { top: seg.edge - half, left: seg.min, width: seg.max - seg.min, height: 2 * half };
                    added.push({
                        ...handle,
                        id: `${handle.id}-${++n}`,
                        transform: setTransform(dims, true, false),
                        centerPx: seg.edge,
                        perpMinPx: seg.min,
                        perpMaxPx: seg.max,
                        halfSizePx: half,
                    });
                }
            }
        }
        if (added.length) props.resizeHandles = [...handles, ...added];
    }
}

/**
 * Whether a container-local point lies in a resize handle's zone, by each
 * handle's own extent: `halfSizePx` when set (a clamped chip-edge handle),
 * else `defaultHalfSizePx`. Used to refuse a pane drag that starts on a
 * handle, so it must match what is rendered (#4260).
 */
export function isInResizeHandleZone(
    handles: readonly ResizeHandleProps[],
    defaultHalfSizePx: number,
    localX: number,
    localY: number
): boolean {
    for (const rh of handles) {
        const half = rh.halfSizePx ?? defaultHalfSizePx;
        if (
            rh.flexDirection === FlexDirection.Row &&
            Math.abs(localX - rh.centerPx) <= half &&
            localY >= rh.perpMinPx &&
            localY <= rh.perpMaxPx
        )
            return true;
        if (
            rh.flexDirection === FlexDirection.Column &&
            Math.abs(localY - rh.centerPx) <= half &&
            localX >= rh.perpMinPx &&
            localX <= rh.perpMaxPx
        )
            return true;
    }
    return false;
}

/**
 * Gets normalized dimensions for the TileLayout container.
 * @param model The LayoutModel instance.
 * @returns The normalized dimensions for the TileLayout container.
 */
export function getBoundingRect(model: LayoutModel): Dimensions {
    const boundingRect = model.displayContainerRef.current.getBoundingClientRect();
    return { top: 0, left: 0, width: boundingRect.width, height: boundingRect.height };
}

/**
 * Compute a clockwise spiral ordering of leaf nodes based on their screen positions.
 * Peels the outer ring clockwise (top row L→R, right col T→B, bottom row R→L,
 * left col B→T), then recurses into the remaining interior panes.
 *
 * Tab = spiral inward (forward through this order).
 * Ctrl+Tab = spiral outward (backward through this order).
 *
 * Example for a 5-column, 3-row grid (15 panes):
 *   ┌───┬───┬───┬───┬───┐
 *   │ 1 │ 2 │ 3 │ 4 │ 5 │   top row L→R
 *   ├───┼───┼───┼───┼───┤
 *   │12 │13 │14 │15 │ 6 │   right col T→B (6), left col B→T (12), inner (13-15)
 *   ├───┼───┼───┼───┼───┤
 *   │11 │10 │ 9 │ 8 │ 7 │   bottom row R→L
 *   └───┴───┴───┴───┴───┘
 *   Outer ring: 1→2→3→4→5→6→7→8→9→10→11→12, Inner: 13→14→15
 */
export function computeSpiralOrder(
    leafOrder: LeafOrderEntry[],
    additionalProps: Record<string, LayoutNodeAdditionalProps>
): LeafOrderEntry[] {
    if (leafOrder.length <= 1) return [...leafOrder];

    type EntryWithRect = LeafOrderEntry & { rect: Dimensions };
    const entries: EntryWithRect[] = leafOrder
        .map((entry) => ({
            ...entry,
            rect: additionalProps[entry.nodeid]?.rect,
        }))
        .filter((e): e is EntryWithRect => e.rect != null);

    if (entries.length <= 1) return entries.map(({ nodeid, blockid }) => ({ nodeid, blockid }));

    const result: LeafOrderEntry[] = [];
    const remaining = [...entries];
    const epsilon = 2;

    while (remaining.length > 0) {
        if (remaining.length === 1) {
            result.push({ nodeid: remaining[0].nodeid, blockid: remaining[0].blockid });
            break;
        }

        const minLeft = Math.min(...remaining.map((e) => e.rect.left));
        const maxRight = Math.max(...remaining.map((e) => e.rect.left + e.rect.width));
        const minTop = Math.min(...remaining.map((e) => e.rect.top));
        const maxBottom = Math.max(...remaining.map((e) => e.rect.top + e.rect.height));

        // Classify panes by which edge(s) of the bounding box they touch
        const onTop = remaining.filter((e) => e.rect.top <= minTop + epsilon);
        const onRight = remaining.filter((e) => e.rect.left + e.rect.width >= maxRight - epsilon);
        const onBottom = remaining.filter((e) => e.rect.top + e.rect.height >= maxBottom - epsilon);
        const onLeft = remaining.filter((e) => e.rect.left <= minLeft + epsilon);

        // Build the outer ring in clockwise order, deduplicating
        const seen = new Set<string>();
        const ring: EntryWithRect[] = [];
        const addToRing = (entries: EntryWithRect[]) => {
            for (const e of entries) {
                if (!seen.has(e.nodeid)) {
                    seen.add(e.nodeid);
                    ring.push(e);
                }
            }
        };

        // Top edge: left to right
        onTop.sort((a, b) => a.rect.left - b.rect.left);
        addToRing(onTop);

        // Right edge: top to bottom (skip corner already added)
        onRight.sort((a, b) => a.rect.top - b.rect.top);
        addToRing(onRight);

        // Bottom edge: right to left (skip corner already added)
        onBottom.sort((a, b) => b.rect.left - a.rect.left);
        addToRing(onBottom);

        // Left edge: bottom to top (skip corners already added)
        onLeft.sort((a, b) => b.rect.top - a.rect.top);
        addToRing(onLeft);

        if (ring.length === 0) {
            // Shouldn't happen, but safety: dump everything and stop
            result.push(...remaining.map(({ nodeid, blockid }) => ({ nodeid, blockid })));
            break;
        }

        result.push(...ring.map(({ nodeid, blockid }) => ({ nodeid, blockid })));

        if (ring.length === remaining.length) {
            // All panes were in the outer ring — we're done
            break;
        }

        // Remove outer ring, continue with interior panes
        remaining.splice(0, remaining.length, ...remaining.filter((e) => !seen.has(e.nodeid)));
    }

    return result;
}

/**
 * Compute sorted leaf order from leaf nodes and their additional properties.
 * @param leafs The leaf nodes.
 * @param additionalProps The additional properties for all nodes.
 * @returns Sorted leaf order entries.
 */
function getLeafOrder(
    leafs: LayoutNode[],
    additionalProps: Record<string, LayoutNodeAdditionalProps>
): LeafOrderEntry[] {
    return leafs
        .map((node) => ({ nodeid: node.id, blockid: node.data.blockId }) as LeafOrderEntry)
        .sort((a, b) => {
            const treeKeyA = additionalProps[a.nodeid]?.treeKey;
            const treeKeyB = additionalProps[b.nodeid]?.treeKey;
            if (!treeKeyA && !treeKeyB) return 0;
            if (!treeKeyA) return 1;
            if (!treeKeyB) return -1;

            const partsA = treeKeyA.split(".");
            const partsB = treeKeyB.split(".");
            const len = Math.min(partsA.length, partsB.length);
            for (let i = 0; i < len; i++) {
                const pA = partsA[i];
                const pB = partsB[i];
                const numA = Number(pA);
                const numB = Number(pB);
                if (Number.isInteger(numA) && Number.isInteger(numB)) {
                    if (numA !== numB) return numA - numB;
                } else {
                    const cmp = pA.localeCompare(pB);
                    if (cmp !== 0) return cmp;
                }
            }
            return partsA.length - partsB.length;
        });
}
