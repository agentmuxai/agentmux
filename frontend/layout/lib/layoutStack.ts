// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * In-pane tabs — the block-stack mechanism. Phase 2 of
 * docs/specs/SPEC_PANE_TAB_STRIP_AGENT_TERMINAL_2026_07_20.md §4.3: a leaf
 * can host a `blockStack` of blockIds with one `activeBlockId`, instead of
 * exactly one `blockId`. No UI in this phase — these are the pure mutation
 * primitives Phase 3 (agent-pane forks) and Phase 5 (terminal-pane shell
 * tabs) both build their tab-switch/add/close actions on top of.
 *
 * Deliberately NOT modeled as a new `LayoutTreeActionType` — a stack
 * mutation changes a leaf's `data` payload, not the tree's shape, so it
 * mutates `treeState` directly, then `updateTree` + `setter`. srv makes the
 * same change from the matching pane-tab command (`sendStackCommand`); no
 * tree is pushed.
 *
 * NONE of these mutators dispose the leaf's cached `NodeModel` on an
 * active-member change anymore, as of `pane-leaf-chrome.tsx`
 * (`SPEC_PANE_TAB_SWITCH_CHROME_STABILITY_2026_09_07.md`). PR #3132 tried
 * shipping that removal ahead of the replacement mechanism and muxreview/Codex
 * correctly caught the resulting regression (switching a stack left the old
 * block displayed, with nothing left to update it) — this time the
 * replacement landed in the SAME PR: `DisplayNodesWrapper`
 * (`tilelayout-shared.tsx`) now keys its outer `<Key>` on `node.id` alone
 * (inline, not via `activeKeyFor` — see that function's own doc comment for
 * why `OverlayNodeWrapper` deliberately keeps using it, unchanged), so the
 * leaf's whole subtree — chrome included — no longer remounts on a switch.
 * `pane-leaf-chrome.tsx` owns a narrower, INNER remount instead, scoped to
 * just the active block's own `<Block>` instance, keyed on
 * `NodeModel.activeBlockId` (types.ts) — that's what now gives a fresh
 * `ViewModel` to the newly-active member, and what `closeBlockInStack`'s
 * comment below used to lean on `disposeNodeModel` for.
 *
 * `cleanupNodeModels` (`layoutNodeModels.ts`) — real leaf deletion, not
 * active-member churn — is unaffected and still disposes normally.
 */

import { ObjectService } from "@/app/store/services";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import { findNode, findNodeByBlockId, findParent, newLayoutNode } from "./layoutNode";
import type { LayoutModel } from "./layoutModel";
import { focusNode } from "./layoutFocus";
import { closeNode, removeLeafEmptiedByMove } from "./layoutMagnify";
import { dropSplitOfSide, splitActionOf } from "./dropSplits";
import { sendStackCommand } from "./layoutPersistence";
import { askBeforeClose, beginClosingBlock, endClosingBlock, isBlockClosing } from "./layoutClosing";
import { afterFrame, closeTraceRing, type CloseTrace } from "./closeTrace";
import { getDocPaneMerger } from "./docPaneMerger";
import { FlexDirection, type LayoutNode } from "./types";
import {
    activateMemberInStack,
    addMemberToStack,
    effectiveStack,
    moveMemberAcrossStacks,
    moveMemberInStack,
    removeMemberFromStack,
} from "./stackMembers";
import { blocksInLayoutOrder } from "./stackOrder";

export { effectiveStack };

function setActive(data: TabLayoutData, blockId: string, stack: string[]): void {
    data.blockStack = stack;
    data.activeBlockId = blockId;
    data.blockId = blockId;
}

/** Attach `blockId` to the leaf's stack and make it the active member. A
 *  no-op re-activation if `blockId` is already the active member. Does NOT
 *  create the block itself — callers spawn/allocate the block first (e.g.
 *  via a `CreateBlock` RPC that skips layout placement, mirroring
 *  `open_pane_floating`) and pass its id in here. */
/**
 * Universal Pane Tabs (SPEC_PANE_TABS_UNIVERSAL_CMUX_REDESIGN_2026_09_17.md
 * §4.5) — create a fresh block for `blockDef` and push it onto `nodeId`'s
 * stack as a new Pane Tab, for any widget type (it replaced the agent pane's
 * own inline "+" handler, #3335) — `pane.open` with `stack_onto_block_id`
 * creates the block AND places it in this pane's stack in one backend step
 * (`CreateBlockInStack`).
 */
export async function addWidgetAsPaneTab(
    model: LayoutModel,
    nodeId: string,
    blockDef: BlockDef,
    /** Extra block META the destination pane contributes — context carried
     *  from the tab you were on into the one being created (today:
     *  terminal's `cmd:cwd`, so a new shell starts where the current one
     *  is). Supplied by the pane's own `PaneChromeModel.newTabMeta`; the
     *  picker itself stays view-agnostic.
     *
     *  META specifically, NOT a top-level `pane.open` param: srv's
     *  `open_pane` does `match cmd.meta { Some(m) => m, None =>
     *  build_pane_meta(&cmd)? }`, and the top-level convenience args
     *  (`cwd`, `url`, …) are only ever consumed INSIDE `build_pane_meta`.
     *  This call always sends `meta`, so that branch never runs and a
     *  top-level arg would be silently dropped server-side — caught by
     *  ReAgent as a P0 on the first version of this (#3351), where the RPC
     *  carried `cwd` and the new shell still opened in the default
     *  directory. Merging into meta is what the old pre-#3335
     *  `handleTermTabAdd` effectively got from `build_pane_meta`'s own
     *  `meta.insert("cmd:cwd", …)`. */
    extraMeta?: Record<string, unknown>
): Promise<void> {
    const view = blockDef.meta?.view;
    // srv takes a supplied meta as-is and never checks `view`, so a blockdef
    // without one would make a block with no view: refuse it here.
    if (typeof view !== "string" || !view) throw new Error("addWidgetAsPaneTab: the blockdef has no view");
    const meta = (extraMeta ? { ...blockDef.meta, ...extraMeta } : blockDef.meta) as MetaType | undefined;
    await openBlockInStack(model, { nodeId }, view, meta);
}

/** The pane `openBlockInStack` adds a tab to: the leaf with this layout node
 *  id, or the leaf holding this block as any member of its stack. */
type PaneTabTarget = { nodeId: string } | { blockId: string };

/**
 * Create a block (`view`, `meta`) as a new tab of `target`'s pane and make it
 * the active tab. Returns the new block's id, or null when the pane is gone.
 * Rejects when `pane.open` does.
 *
 * Created AND placed in one backend step (`stack_onto_block_id` →
 * `CreateBlockInStack`), so the block is never in the tab without a pane —
 * `skip_placement` + a later push could be interrupted in between
 * (SPEC_PANE_TABS_REDUCER_COMMANDS_2026_09_18.md §2.1, §3.3). The local push
 * just shows the tab without waiting for the queued `stackpush`; both add the
 * same member, idempotently.
 *
 * The pane is looked up again after the RPC, not trusted from before it: it
 * can close while the request is in flight, and then the new block is
 * deleted rather than left orphaned and unreachable.
 *
 * With `show`, the tab joins the pane behind the one in front, and `show` says
 * then, with the new block's id, whether it comes to the front: for a tab that
 * must not take the place of one the person chose meanwhile. srv is told not to
 * show it by itself (`focus: false`).
 */
export async function openBlockInStack(
    model: LayoutModel,
    target: PaneTabTarget,
    view: string,
    meta: MetaType | undefined,
    show?: (blockId: string) => boolean
): Promise<string | null> {
    const findPane = () =>
        "nodeId" in target ? findNode(model.treeState.rootNode, target.nodeId) : model.getNodeByBlockId(target.blockId);
    const anchor = "nodeId" in target ? findPane()?.data?.blockId : target.blockId;
    if (!anchor) return null;
    const paneOpenResult = await RpcApi.PaneOpenCommand(TabRpcClient, { view, stack_onto_block_id: anchor, meta, ...(show && { focus: false }) }, {});
    await raiseVersionFloor(model);
    const node = findPane();
    if (!node) {
        await ObjectService.DeleteBlock(paneOpenResult.block_id).catch(() => {});
        return null;
    }
    if (show) addTabBehind(model, node, paneOpenResult.block_id);
    if (!show) pushBlockOntoStack(model, node.id, paneOpenResult.block_id);
    else if (show(paneOpenResult.block_id)) setActiveBlockInStack(model, node.id, paneOpenResult.block_id);
    return paneOpenResult.block_id;
}

/** The block, placed by srv already, becomes a tab of the pane; the tab in front stays. */
function addTabBehind(model: LayoutModel, node: LayoutNode, blockId: string): void {
    if (!node.data) return;
    addMemberToStack(node.data, blockId, false);
    model.updateTree(false);
    model.setter(model.localTreeStateAtom, { ...model.treeState });
}

/** srv already placed the block: the window compares its tree with srv's only
 *  once its row shows that. */
async function raiseVersionFloor(model: LayoutModel): Promise<void> {
    const oid = model.tabAtom?.()?.layoutstate;
    if (!oid) return;
    const row = (await ObjectService.GetObject(`layout:${oid}`).catch(() => null)) as LayoutState | null;
    if (row?.version) model.layoutVersionFloor = Math.max(model.layoutVersionFloor, row.version);
}

export function pushBlockOntoStack(model: LayoutModel, nodeId: string, blockId: string): void {
    const node = findNode(model.treeState.rootNode, nodeId);
    if (!node?.data) {
        console.error("pushBlockOntoStack: node not found or has no data", nodeId);
        return;
    }
    if (node.data.activeBlockId === blockId || (!node.data.blockStack?.length && node.data.blockId === blockId)) {
        return; // already the active member
    }
    const stack = effectiveStack(node.data);
    const nextStack = stack.includes(blockId) ? stack : [...stack, blockId];
    setActive(node.data, blockId, nextStack);
    model.updateTree(false);
    model.setter(model.localTreeStateAtom, { ...model.treeState });
    // srv placed it already (`pane.open` with `stack_onto_block_id`).
}

/** Switch the leaf's active member to an EXISTING stack member. No-op if
 *  `blockId` isn't already in the stack — use `pushBlockOntoStack` to add a
 *  new one. */
export function setActiveBlockInStack(model: LayoutModel, nodeId: string, blockId: string): void {
    const node = findNode(model.treeState.rootNode, nodeId);
    if (!node?.data) {
        console.error("setActiveBlockInStack: node not found or has no data", nodeId);
        return;
    }
    const stack = effectiveStack(node.data);
    if (!stack.includes(blockId)) {
        console.error("setActiveBlockInStack: blockId is not a member of this node's stack", nodeId, blockId);
        return;
    }
    if (node.data.activeBlockId === blockId || (!node.data.blockStack?.length && node.data.blockId === blockId)) {
        return; // already active
    }
    setActive(node.data, blockId, stack);
    model.updateTree(false);
    model.setter(model.localTreeStateAtom, { ...model.treeState });
    void sendStackCommand(model, "pane.activateTab", (action_id) =>
        RpcApi.PaneActivateTabCommand(TabRpcClient, { block_id: blockId, action_id }, {})
    );
}

/** Close one tab in a pane's stack. If `blockId` is the leaf's only/last
 *  stack member (or the leaf has no stack at all), this IS closing the
 *  pane — delegates to the ordinary `closeNode` (tree-shape change, block
 *  deletion, the works). Otherwise: pop `blockId` out of the stack, pick a
 *  neighbor to activate if it was the active member, and delete just that
 *  one block — the leaf itself is untouched, no tree mutation.
 *
 *  `opts.confirmed`: the caller already asked `model.beforeNodeDelete` and
 *  the user said yes — skip asking again (see closeNode). */
export async function closeBlockInStack(
    model: LayoutModel,
    nodeId: string,
    blockId: string,
    opts?: { confirmed?: boolean }
): Promise<void> {
    const node = findNode(model.treeState.rootNode, nodeId);
    if (!node?.data) {
        console.error("closeBlockInStack: node not found or has no data", nodeId);
        return;
    }
    const stack = effectiveStack(node.data);
    const idx = stack.indexOf(blockId);
    if (idx < 0) return; // not a member — nothing to do, matches the >1 branch below

    if (stack.length <= 1) {
        // The only/last member — this IS closing the pane. Only reachable
        // once `idx >= 0` has confirmed `blockId` actually matches the
        // leaf's block, so a stale/wrong id from a caller can't
        // accidentally close a pane it doesn't belong to.
        await closeNode(model, nodeId, opts);
        return;
    }

    // One tab closes once at a time, and its pill says so from this frame on.
    if (isBlockClosing(model, blockId)) return;
    beginClosingBlock(model, blockId);
    const trace = closeTraceRing.start(`tab ${blockId.slice(0, 4)} of ${stack.length}`);
    try {
        await closeTabOfStack(model, nodeId, node.data, blockId, opts, trace);
    } catch (err) {
        trace.end("failed");
        throw err;
    } finally {
        trace.end("kept");
        endClosingBlock(model, blockId);
    }
}

async function closeTabOfStack(
    model: LayoutModel,
    nodeId: string,
    nodeData: TabLayoutData,
    blockId: string,
    opts: { confirmed?: boolean } | undefined,
    trace: CloseTrace
): Promise<void> {
    // Same confirmation as closing the whole pane, scoped to this one tab.
    let leafData = nodeData;
    if (model.beforeNodeDelete && !opts?.confirmed) {
        const proceed = await askBeforeClose(model, { blockId } as TabLayoutData, trace, {
            pause: () => endClosingBlock(model, blockId),
            resume: () => beginClosingBlock(model, blockId),
        });
        if (!proceed) return;
        // The tree may have changed while the prompt was open. Re-find by node
        // id, not object identity (`balanceNode` can swap the object when an
        // unrelated pane closes — reagent P1 on #3422), and act on the
        // current data. Nothing to do unless the tab is still one of several.
        const current = findNode(model.treeState.rootNode, nodeId);
        if (!current?.data) return;
        const members = effectiveStack(current.data);
        if (!members.includes(blockId) || members.length <= 1) return;
        leafData = current.data;
    }

    // Right-hand neighbour becomes visible if `blockId` was (stackMembers.ts).
    // No dispose here anymore — the leaf's NodeModel survives active-member
    // churn regardless of whether the closed member was active or
    // background; pane-leaf-chrome.tsx's own inner <Key> (keyed on
    // activeBlockId) is what remounts the actual block content now, scoped
    // to just that, not the whole leaf. See this file's header comment.
    removeMemberFromStack(leafData, blockId);
    model.updateTree(false);
    model.setter(model.localTreeStateAtom, { ...model.treeState });
    trace.mark("reducer");
    afterFrame(() => trace.mark("gone"));
    // Out of the stored pane before ClosePane deletes the block.
    await sendStackCommand(model, "pane.removeTab", (action_id) =>
        RpcApi.PaneRemoveTabCommand(TabRpcClient, { block_id: blockId, action_id }, {})
    );

    try {
        await model.onNodeDelete?.({ blockId } as TabLayoutData);
        trace.mark("closePane");
    } catch (err) {
        trace.mark("failed");
        throw err;
    }
}

export { setDocPaneMerger } from "./docPaneMerger";

/** What a person's move takes besides where it goes. */
interface PersonMoveOpts {
    /** Keep two document panes as two pane tabs (Alt held on the drop). */
    keepSeparate?: boolean;
}

/** Close, as a move, the pane tabs whose documents are in another pane now: nothing in them to ask about. */
async function closeEmptiedDocumentPanes(model: LayoutModel, blockIds: readonly string[]): Promise<void> {
    for (const id of blockIds) {
        const node = model.treeState.rootNode && findNodeByBlockId(model.treeState.rootNode, id);
        if (node?.data) await closeBlockInStack(model, node.id, id, { confirmed: true });
    }
}

/** After a person's move of `moved` into the pane holding `targetBlockId`: merge document panes. */
function mergeDocumentPanesAfterMove(
    model: LayoutModel,
    targetBlockId: string,
    moved: readonly string[],
    opts?: PersonMoveOpts
): void {
    const merger = getDocPaneMerger();
    if (!merger || opts?.keepSeparate || moved.length === 0) return;
    const node = model.treeState.rootNode && findNodeByBlockId(model.treeState.rootNode, targetBlockId);
    if (!node?.data) return;
    void merger
        .merge(targetBlockId, effectiveStack(node.data), moved)
        .then((done) => closeEmptiedDocumentPanes(model, done))
        .catch((err) => console.error("document pane merge failed", err));
}

/** The members of `nodeId`'s stack the pane-tab menu's "Merge document tabs" would merge (empty: none). */
export function mergeableDocumentPanes(model: LayoutModel, nodeId: string): string[] {
    const node = findNode(model.treeState.rootNode, nodeId);
    const merger = getDocPaneMerger();
    return node?.data && merger ? merger.mergeable(effectiveStack(node.data)) : [];
}

/** Merge the document panes of `nodeId`'s stack by hand (the pane-tab menu), for the stacks no move reached. */
export async function mergeDocumentPanesInStack(model: LayoutModel, nodeId: string): Promise<void> {
    const group = mergeableDocumentPanes(model, nodeId);
    const node = findNode(model.treeState.rootNode, nodeId);
    const merger = getDocPaneMerger();
    if (!merger || group.length < 2 || !node?.data) return;
    const [into, ...others] = group;
    const done = await merger.merge(into, effectiveStack(node.data), others);
    await closeEmptiedDocumentPanes(model, done);
}

/**
 * Reorder `blockId` within its own pane's stack (when `targetBlockId` is a
 * member of that same pane), OR move it into `targetBlockId`'s pane (when
 * that's a different one) — Phase 3 and Phase 4 of
 * SPEC_PANE_TAB_DRAG_AND_DROP_2026_09_19.md §4.1/§3.4, sharing one entry
 * point since the caller (a drop handler) doesn't need to know in advance
 * which case applies: it passes the two block ids and this function
 * resolves both panes itself, exactly as the backend's `move_stack_member`
 * does. Applies the local optimistic
 * edit immediately (so the tab strip reacts instantly to a drag) — same
 * "local mutation is this client's own source of truth" pattern every
 * mutator in this file uses. Also sends the matching `pane.moveTab`
 * (`sendStackCommand`, not awaited), so srv's tree has the move at once and
 * OTHER views of this layout get the queued `stackmove`; this client skips
 * its own copy by action id.
 *
 * Returns whether the move was applied, so a drop handler can tell a real
 * landing from a refused one (e.g. to play the landing bounce only when the
 * tab actually moved).
 */
export function moveBlockInStack(
    model: LayoutModel,
    blockId: string,
    targetBlockId: string,
    position: "before" | "after" | "end",
    activate = false,
    opts?: PersonMoveOpts
): boolean {
    const root = model.treeState.rootNode;
    // BOTH sides are resolved from their block ids, exactly as the backend's
    // `move_stack_member` does — deliberately NOT from a caller-supplied
    // node id. An earlier version took the source pane's `nodeId`, which
    // made the caller responsible for knowing which pane the DRAGGED block
    // lives in; the cross-pane drop handler naturally knows its own
    // (destination) pane instead and passed that, so every drop silently
    // took the same-pane branch and bailed — the whole cross-pane feature
    // was a no-op in the UI while its unit tests passed in isolation
    // (ReAgent P0 on PR #3447). Both lookups are stack-aware, so a dragged
    // pill that is a DORMANT member of its pane resolves correctly too.
    const sourceNode = root && findNodeByBlockId(root, blockId);
    const targetNode = root && findNodeByBlockId(root, targetBlockId);
    if (!sourceNode?.data || !targetNode?.data) {
        console.error("moveBlockInStack: source or target block is in no pane", blockId, targetBlockId);
        return false;
    }
    const crossPane = sourceNode.id !== targetNode.id;
    const result = crossPane
        ? moveMemberAcrossStacks(sourceNode.data, targetNode.data, blockId, activate)
        : moveMemberInStack(sourceNode.data, blockId, targetBlockId, position, activate);
    if (!result) {
        console.error(
            "moveBlockInStack: could not apply — blockId is not a member of its resolved pane",
            blockId,
            targetBlockId
        );
        return false;
    }
    // Moving a pane's only tab out empties that pane, so the pane goes —
    // as a move, never a close (removeLeafEmptiedByMove's own comment).
    // SPEC_PANE_TAB_DRAG_LANDING_FLASH_AND_LAST_TAB_CLOSE_2026_09_24.md §4.
    if (result === "emptied") {
        removeLeafEmptiedByMove(model, sourceNode.id);
    }
    // A removed pane is a structural change: normalize as srv does.
    model.updateTree(result === "emptied");
    model.setter(model.localTreeStateAtom, { ...model.treeState });

    // A tab dragged into another pane is where the user's attention now is:
    // focus that pane. Re-resolved by block id AFTER the edit, not the
    // `targetNode` reference from before it — removing the source leaf can
    // collapse a single-child parent and re-home the destination's id/data
    // (the same hazard closeBlockInStack's comment cites, reagent P1 on #3422).
    if (crossPane) {
        const landedIn = model.treeState.rootNode && findNodeByBlockId(model.treeState.rootNode, blockId);
        if (landedIn) focusNode(model, landedIn.id);
    }

    void sendStackCommand(model, "pane.moveTab", (action_id) =>
        RpcApi.PaneMoveTabCommand(
            TabRpcClient,
            { block_id: blockId, target_block_id: targetBlockId, position, activate, action_id },
            {}
        )
    );
    // Only a move into another pane brings a second document pane in.
    if (crossPane) mergeDocumentPanesAfterMove(model, targetBlockId, [blockId], opts);
    return true;
}

/**
 * Move several tabs into ONE pane in a single edit: every block in `blockIds` that is
 * not already in the pane holding `targetBlockId` is appended to it, in layout order
 * (panes in tree order, tabs in strip order, so the result does not depend on the order
 * they were picked), and `activateBlockId` becomes that pane's visible tab (it may be
 * a tab that was already there). A pane emptied by the move is removed as a move, never
 * a close, as for one tab. One local edit and one `pane.moveTabs` command, so the
 * layout is never half moved; if any block is in no pane nothing is touched. Returns
 * the blocks that moved (in the order they landed), or `false` when nothing could be
 * done, so a drop handler can bounce exactly those pills.
 * SPEC_PANE_TAB_MULTI_SELECT_MOVE_AND_COLLAPSED_EXPAND_2026_10_24.md §4.3, §5.
 */
export function moveBlocksInStack(
    model: LayoutModel,
    blockIds: readonly string[],
    targetBlockId: string,
    activateBlockId?: string,
    opts?: PersonMoveOpts
): string[] | false {
    const root = model.treeState.rootNode;
    const targetNode = root && findNodeByBlockId(root, targetBlockId);
    if (!root || !targetNode?.data) {
        console.error("moveBlocksInStack: target block is in no pane", targetBlockId);
        return false;
    }
    const inTarget = new Set(effectiveStack(targetNode.data));
    const moving = blocksInLayoutOrder(root, blockIds).filter((id) => !inTarget.has(id));
    // A block the caller named that is in no pane is a stale selection: do nothing at all.
    if (new Set(blockIds).size !== blocksInLayoutOrder(root, blockIds).length) {
        console.error("moveBlocksInStack: a block is in no pane", blockIds);
        return false;
    }
    const activate = activateBlockId && (moving.includes(activateBlockId) || inTarget.has(activateBlockId));
    if (moving.length === 0 && !activate) return false;

    let emptied = false;
    for (const id of moving) {
        // Re-resolved every time: removing an emptied pane can collapse a parent and
        // re-home the destination (the hazard closeBlockInStack guards against (#3422)).
        const cur = model.treeState.rootNode;
        const src = cur && findNodeByBlockId(cur, id);
        const dst = cur && findNodeByBlockId(cur, targetBlockId);
        if (!src?.data || !dst?.data) {
            console.error("moveBlocksInStack: lost a pane mid-move", id, targetBlockId);
            break;
        }
        const result = moveMemberAcrossStacks(src.data, dst.data, id, false);
        if (result === "emptied") {
            removeLeafEmptiedByMove(model, src.id);
            // Normalize before the next removal, as separate single moves would: two
            // removals in a row on one tree left a hole in a parent's children.
            model.updateTree(true);
            emptied = true;
        }
    }
    if (activate) {
        const dst = model.treeState.rootNode && findNodeByBlockId(model.treeState.rootNode, targetBlockId);
        if (dst?.data) activateMemberInStack(dst.data, activateBlockId!);
    }
    model.updateTree(emptied);
    model.setter(model.localTreeStateAtom, { ...model.treeState });

    // The pane that took the tabs is where the user's attention is now.
    const landedIn = model.treeState.rootNode && findNodeByBlockId(model.treeState.rootNode, targetBlockId);
    if (landedIn) focusNode(model, landedIn.id);

    void sendStackCommand(
        model,
        "pane.moveTabs",
        (action_id) =>
            RpcApi.PaneMoveTabsCommand(
                TabRpcClient,
                {
                    block_ids: moving,
                    target_block_id: targetBlockId,
                    activate_block_id: activate ? activateBlockId : undefined,
                    action_id,
                },
                {}
            ),
        moving.length
    );
    mergeDocumentPanesAfterMove(model, targetBlockId, moving, opts);
    return moving;
}

/**
 * Take `blockId` out of its pane's stack into a new pane of its own, split off the hovered pane
 * (`opts.targetNodeId`, default the member's own pane) on `opts.side` (default right in a Row,
 * below in a Column), half and half. The member leaves the stack with the same `pane.removeTab`
 * a close sends, then a split intent places the block in a new leaf, both through the layout
 * outbox so srv applies them in that order. Returns false, touching nothing, when the member is
 * its pane's only tab (there is nothing to split out of) or is in no pane.
 * SPEC_PANE_TAB_DRAG_BODY_PLACEMENT_AND_EDGE_GLOW_2026_10_29.md §3.3.
 */
export function splitOutStackMember(
    model: LayoutModel,
    blockId: string,
    opts?: { targetNodeId?: string; side?: "left" | "right" | "up" | "down" }
): boolean {
    const root = model.treeState.rootNode;
    const source = root && findNodeByBlockId(root, blockId);
    if (!root || !source?.data || effectiveStack(source.data).length <= 1) return false;
    const targetNodeId = opts?.targetNodeId ?? source.id;
    if (!findNode(root, targetNodeId)) return false;
    const parent = findParent(root, targetNodeId);
    const side = opts?.side ?? (parent?.flexDirection === FlexDirection.Column ? "down" : "right");

    removeMemberFromStack(source.data, blockId);
    model.updateTree(false);
    model.setter(model.localTreeStateAtom, { ...model.treeState });
    void sendStackCommand(model, "pane.removeTab", (action_id) =>
        RpcApi.PaneRemoveTabCommand(TabRpcClient, { block_id: blockId, action_id }, {})
    );

    // The target is re-resolved by id after the edit: nothing above changes the tree's shape, but
    // the split reads the live tree.
    model.treeReducer(splitActionOf(dropSplitOfSide(side)!, targetNodeId, newLayoutNode(undefined, undefined, undefined, { blockId } as TabLayoutData), true));
    return true;
}
