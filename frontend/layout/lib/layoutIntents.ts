// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Layout intents: how a layout edit reaches srv. A tree action is applied to
 * the local tree at once (so the edit shows with no round trip) and sent to
 * srv as an intent, never as the tree it produced. srv's reducer applies the
 * same action to its own tree, and what srv stores is the layout: whenever
 * nothing of this window's is in flight, the local tree is compared with the
 * stored one and replaced by it if they differ.
 * SPEC_STRONG_REDUCER_AUTHORITY_LAYOUT_2026_06_30.md §4.
 *
 * Intents and pane-tab commands leave in one queue, in order, one at a time.
 */

import { batch } from "solid-js";
import { afterControlPaint } from "./controls/controlPath";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import type { LayoutIntent } from "@/types/rpc/LayoutIntent";
import { dropHeldIn } from "./heldDrop";
import { healDuplicateBlocks } from "./layoutDuplicates";
import { balanceNode, findNode, findNodeByBlockId } from "./layoutNode";
import { rebuildMinimizedSet } from "./layoutMinimize";
import { copyLayoutNode, sameLayoutTree } from "./layoutIntentActions";
import type { LayoutNode } from "./types";
import type { LayoutModel } from "./layoutModel";

/** One item of a model's outbox: an intent, or a pane-tab command (sent by
 *  `run`). */
export type LayoutOutboxItem =
    | { kind: "intent"; actionId: string; intent: LayoutIntent }
    | { kind: "command"; run: () => Promise<void> };

// ── The outbox ──────────────────────────────────────────────────────────────

/** Queue an intent with no tree change: the focused and magnified pane only. */
export function sendViewIntent(model: LayoutModel): void {
    model.layoutOutbox.push({ kind: "intent", actionId: crypto.randomUUID(), intent: { type: "view" } });
    afterControlPaint(model, "flush", () => void flushLayoutOutbox(model));
}

/** Queue a pane-tab command behind everything already queued. */
export function queueLayoutCommand(model: LayoutModel, run: () => Promise<void>): void {
    model.layoutOutbox.push({ kind: "command", run });
    afterControlPaint(model, "flush", () => void flushLayoutOutbox(model));
}

const SEND_ATTEMPTS = 3;

/** Send the outbox in order, one item at a time. A disposed model (its tab
 *  left this window or closed) sends nothing more of its own tree, but its
 *  pane-tab commands still go: their callers wait for them. */
export async function flushLayoutOutbox(model: LayoutModel): Promise<void> {
    if (model.layoutSending) return;
    model.layoutSending = true;
    try {
        while (model.layoutOutbox.length) {
            if (model.disposed) model.layoutOutbox = model.layoutOutbox.filter((i) => i.kind === "command");
            const item = model.layoutOutbox.shift();
            if (!item) break;
            if (item.kind === "command") {
                await item.run();
            } else {
                await sendIntent(model, item.actionId, item.intent);
            }
        }
    } finally {
        model.layoutSending = false;
    }
    reconcileWithStoredLayout(model);
}

async function sendIntent(model: LayoutModel, actionId: string, intent: LayoutIntent): Promise<void> {
    const tabId = model.tabAtom?.()?.oid;
    if (!tabId) return;
    for (let attempt = 1; attempt <= SEND_ATTEMPTS; attempt++) {
        try {
            // The view as it is when this one leaves: srv keeps the latest.
            const res = await RpcApi.LayoutApplyIntentCommand(TabRpcClient, {
                tab_id: tabId,
                action_id: actionId,
                intent,
                focused_node_id: model.treeState.focusedNodeId ?? "",
                magnified_node_id: model.treeState.magnifiedNodeId ?? "",
            });
            if (!res.applied) console.warn(`[layout] srv refused the ${intent.type} intent; showing srv's layout`, res.error);
            model.layoutVersionFloor = Math.max(model.layoutVersionFloor, res.version ?? 0);
            return;
        } catch (e) {
            // A resend of the same action id is a no-op on srv.
            if (attempt === SEND_ATTEMPTS) {
                console.warn(`[layout] sending the ${intent.type} intent failed; showing srv's layout`, e);
                return;
            }
            await new Promise((r) => setTimeout(r, 150 * attempt));
        }
    }
}

/** Nothing of this model's is on its way to srv, and no drag or resize is
 *  holding a preview over the tree. A drop that is held for the pane srv
 *  brings (heldDrop.ts) is no such preview: the stored tree is what ends it. */
export function isLayoutQuiet(model: LayoutModel): boolean {
    return (
        !model.layoutOutbox.length &&
        !model.layoutSending &&
        !model.processingBackendActions &&
        !model.getter(model.activeDrag) &&
        (!model.pendingTreeAction?.currentValueAtom?.() || dropHeldIn(model))
    );
}

/**
 * A drag on `model` ended. The comparison with srv's stored tree is skipped
 * while a drag is active, and some repairs ask for it mid-drag (a cross-tab
 * redock that srv refused before `dragend`), so run it now. One task later:
 * the drag's own teardown must finish before the tree can change under it.
 */
export function layoutDragEnded(model: LayoutModel): void {
    setTimeout(() => reconcileWithStoredLayout(model), 0);
}

/**
 * Whether `stored` (srv's tree in the row of version `rowVersion`) still holds a pane this window deleted
 * when srv told it to, from a row no newer than that delete: a stale row, not an edit to show. A row that
 * no longer holds the pane settles it; a newer row that holds it again (the block was attached back) is
 * srv's word and is shown.
 */
function holdsAppliedDelete(model: LayoutModel, stored: LayoutNode | undefined, rowVersion: number): boolean {
    let stale = false;
    for (const [blockId, version] of model.appliedDeletes) {
        const held = !!stored && !!findNodeByBlockId(stored, blockId);
        if (held && rowVersion <= version) stale = true;
        else if (rowVersion >= version) model.appliedDeletes.delete(blockId);
    }
    return stale;
}

/**
 * Show what srv stores. When the model is quiet and its row includes every
 * intent it sent (`layoutVersionFloor`), a stored tree that differs from the
 * local one replaces it: srv refused an edit, or computed it differently.
 * Focus stays the frontend's while its pane exists.
 */
export function reconcileWithStoredLayout(model: LayoutModel): void {
    if (model.disposed || !isLayoutQuiet(model)) return;
    const row = model.getter(model.muxObjectAtom);
    if (!row || (row.version ?? 0) < model.layoutVersionFloor) return;
    // Normalized as the frontend shows any tree (a tree srv seeded itself may
    // not be), so only a real difference counts.
    let stored = row.rootnode ? copyLayoutNode(row.rootnode as LayoutNode) : undefined;
    try {
        // A row that holds one block twice shows its first holder only.
        const healed = healDuplicateBlocks(stored);
        if (healed.length) console.warn("[layout] srv's stored layout held a block twice; showing it once", healed);
        if (stored) stored = balanceNode(stored);
    } catch (e) {
        console.warn("[layout] srv's stored layout doesn't normalize; keeping the local one", e);
        return;
    }
    if (holdsAppliedDelete(model, stored, row.version ?? 0)) return;
    if (sameLayoutTree(stored, model.treeState.rootNode)) return;
    console.info("[layout] the local layout differs from srv's stored one; showing srv's");
    const local = model.treeState;
    local.rootNode = stored;
    const resolves = (id: string | undefined) => !!id && !!local.rootNode && !!findNode(local.rootNode, id);
    const keepOrStored = (mine: string | undefined, theirs: string | undefined) =>
        resolves(mine) ? mine : resolves(theirs) ? theirs : undefined;
    local.focusedNodeId = keepOrStored(local.focusedNodeId, row.focusednodeid);
    local.magnifiedNodeId = keepOrStored(local.magnifiedNodeId, row.magnifiednodeid);
    model.magnifiedNodeId = local.magnifiedNodeId;
    rebuildMinimizedSet(model);
    batch(() => {
        model.updateTree();
        model.setter(model.localTreeStateAtom, { ...model.treeState });
    });
}
