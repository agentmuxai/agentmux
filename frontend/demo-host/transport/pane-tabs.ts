// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The tabs inside a pane, in the page's own copy: add one, switch, close and drag, as the server does. Without
 * this the stored layout would forget a pane's tabs at the next split or window-tab switch.
 */

import type { DemoStore } from "./answer";
import { DEMO } from "./seed";

type Obj = Record<string, unknown>;
type LeafData = { blockId?: string; blockStack?: string[]; activeBlockId?: string };
type Node = { id: string; data?: LeafData; children?: Node[] };
type Found = { layout: Obj; leaf: Node; parent?: Node };

/** The stored layout of each window tab. */
export function layouts(store: DemoStore): Obj[] {
    const workspace = store.get(`workspace:${DEMO.workspace}`) ?? {};
    const ids = [...((workspace.pinnedtabids as string[]) ?? []), ...((workspace.tabids as string[]) ?? [])];
    return ids.flatMap((id) => store.get(`layout:${String(store.get(`tab:${id}`)?.layoutstate)}`) ?? []);
}

function members(data: LeafData): string[] {
    if (data.blockStack?.length) return data.blockStack;
    return data.blockId ? [data.blockId] : [];
}

/** The pane holding `blockId`, as its shown tab or a hidden one. */
export function findPane(store: DemoStore, blockId: string): Found | null {
    for (const layout of layouts(store)) {
        const search = (node?: Node, parent?: Node): Found | null => {
            if (!node) return null;
            if (node.data && members(node.data).includes(blockId)) return { layout, leaf: node, parent };
            for (const child of node.children ?? []) {
                const found = search(child, node);
                if (found) return found;
            }
            return null;
        };
        const found = search(layout.rootnode as Node | undefined);
        if (found) return found;
    }
    return null;
}

function show(data: LeafData, stack: string[], active: string): void {
    data.blockStack = stack;
    data.activeBlockId = active;
    data.blockId = active;
}

function save(store: DemoStore, layout: Obj): number {
    layout.version = (Number(layout.version) || 1) + 1;
    store.put(layout);
    return layout.version as number;
}

/** Takes a tab out of its pane. The tab to its right is shown, else the one to its left. */
function takeOut(found: Found, blockId: string): void {
    const data = found.leaf.data!;
    const stack = members(data);
    const at = stack.indexOf(blockId);
    const rest = stack.filter((id) => id !== blockId);
    const shown = data.activeBlockId ?? data.blockId;
    if (rest.length) return show(data, rest, shown === blockId ? rest[Math.min(at, rest.length - 1)] : shown!);
    // A pane whose last tab left is gone.
    if (found.parent?.children) found.parent.children = found.parent.children.filter((node) => node !== found.leaf);
    else (found.layout.rootnode as Node).data = undefined;
}

/** Adds `blockId` to the pane holding `anchor`, as the shown tab. */
export function addPaneTab(store: DemoStore, anchor: string, blockId: string): void {
    const found = findPane(store, anchor);
    if (!found) return;
    const stack = members(found.leaf.data!);
    show(found.leaf.data!, stack.includes(blockId) ? stack : [...stack, blockId], blockId);
    save(store, found.layout);
}

function move(store: DemoStore, blockId: string, target: string, position: unknown, activate: boolean): number {
    let from = findPane(store, blockId);
    if (!from || !findPane(store, target) || blockId === target) return 0;
    takeOut(from, blockId);
    save(store, from.layout);
    // Looked up again: taking the tab out may have changed the pane it is going to.
    const to = findPane(store, target);
    if (!to) return 0;
    const data = to.leaf.data!;
    const stack = members(data).filter((id) => id !== blockId);
    const at = stack.indexOf(target);
    stack.splice(position === "before" ? at : position === "after" ? at + 1 : stack.length, 0, blockId);
    show(data, stack, activate ? blockId : (data.activeBlockId ?? data.blockId)!);
    return save(store, to.layout);
}

/** The answer to a pane-tab command, or null when the command is something else. */
export function answerPaneTabs(command: string, data: Obj, store: DemoStore): { version: number } | null {
    const blockId = String(data.block_id ?? "");
    if (command === "pane.activateTab") {
        const found = findPane(store, blockId);
        if (!found) return { version: 0 };
        show(found.leaf.data!, members(found.leaf.data!), blockId);
        return { version: save(store, found.layout) };
    }
    if (command === "pane.removeTab") {
        const found = findPane(store, blockId);
        // Closing a pane's only tab closes the pane, which the app asks for as a layout change.
        if (!found || members(found.leaf.data!).length < 2) return { version: 0 };
        takeOut(found, blockId);
        return { version: save(store, found.layout) };
    }
    if (command === "pane.moveTab") {
        return { version: move(store, blockId, String(data.target_block_id ?? ""), data.position, Boolean(data.activate)) };
    }
    if (command === "pane.moveTabs") {
        const target = String(data.target_block_id ?? "");
        let version = 0;
        for (const id of (data.block_ids as string[] | undefined) ?? []) {
            version = Math.max(version, move(store, id, target, "end", false));
        }
        const shown = String(data.activate_block_id ?? "");
        const found = shown ? findPane(store, shown) : null;
        if (found) {
            show(found.leaf.data!, members(found.leaf.data!), shown);
            version = save(store, found.layout);
        }
        return { version };
    }
    return null;
}
