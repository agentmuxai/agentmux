// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Window tabs in the page's own copy: make, switch, close, rename and reorder them, and file each pane under its
 * tab, as the server does. Every changed object goes back with a higher version, or the app keeps the one it has.
 */

import type { DemoStore, ServiceAnswer, ServiceCall } from "./answer";
import { AGENT_BLOCK_IDS, DEMO } from "./seed";

type Obj = Record<string, unknown>;

const WORKSPACE = `workspace:${DEMO.workspace}`;
/** Said when a visitor closes the only tab: the app then puts the tab back. */
export const LAST_TAB_STAYS = "The demo keeps one tab open.";

function update(obj: Obj): Obj {
    return { updatetype: "update", otype: obj.otype, oid: obj.oid, obj };
}

/** Saves `patch` over the object at `oref` and answers the update the app applies; null when there is none. */
function change(store: DemoStore, oref: string, patch: Obj): Obj | null {
    const current = store.get(oref);
    if (!current) return null;
    const next = { ...current, ...patch, version: Number(current.version ?? 1) + 1 };
    store.put(next);
    return update(next);
}

function answered(data: unknown, updates: (Obj | null)[], target: string): ServiceAnswer {
    return { body: { data, updates: updates.filter((u): u is Obj => u !== null) }, answer: "copy", target };
}

function tabIds(store: DemoStore): { tabids: string[]; pinned: string[]; active: string } {
    const ws = store.get(WORKSPACE) ?? {};
    return {
        tabids: (ws.tabids as string[] | undefined) ?? [],
        pinned: (ws.pinnedtabids as string[] | undefined) ?? [],
        active: String(ws.activetabid ?? ""),
    };
}

/** The tab a new pane belongs to: the one the call names, else the one on screen. */
export function tabFor(store: DemoStore, named: unknown): string {
    if (typeof named === "string" && store.get(`tab:${named}`)) return named;
    return tabIds(store).active || DEMO.tab;
}

/** Adds a pane to its tab's list. */
export function addToTab(store: DemoStore, tabId: string, blockId: string): Obj | null {
    const blocks = (store.get(`tab:${tabId}`)?.blockids as string[] | undefined) ?? [];
    return blocks.includes(blockId) ? null : change(store, `tab:${tabId}`, { blockids: [...blocks, blockId] });
}

function createTab(store: DemoStore, name: string, activate: boolean, pinned: boolean): ServiceAnswer {
    const { tabids, pinned: pinnedIds, active } = tabIds(store);
    const id = `tab-${store.nextBlockId()}`;
    const layout: Obj = { otype: "layout", oid: `layout-${id}`, version: 1, meta: {}, focusednodeid: "", magnifiednodeid: "" };
    const label = name || `Tab ${tabids.length + pinnedIds.length + 1}`;
    const tab: Obj = { otype: "tab", oid: id, version: 1, meta: {}, name: label, layoutstate: layout.oid, blockids: [] };
    store.put(layout);
    store.put(tab);
    const workspace = change(store, WORKSPACE, {
        ...(pinned ? { pinnedtabids: [...pinnedIds, id] } : { tabids: [...tabids, id] }),
        activetabid: activate || !active ? id : active,
    });
    return answered(id, [update(layout), update(tab), workspace], `tab:${id}`);
}

function closeTab(store: DemoStore, tabId: string): ServiceAnswer {
    const { tabids, pinned, active } = tabIds(store);
    const all = [...pinned, ...tabids];
    const at = all.indexOf(tabId);
    if (at < 0) return answered({ newactivetabid: active }, [], `tab:${tabId}`);
    if (all.length === 1) return { body: { error: LAST_TAB_STAYS }, answer: "copy", target: `tab:${tabId}` };
    const rest = all.filter((id) => id !== tabId);
    const next = active === tabId ? rest[Math.max(0, at - 1)] : active;
    const workspace = change(store, WORKSPACE, {
        tabids: tabids.filter((id) => id !== tabId),
        pinnedtabids: pinned.filter((id) => id !== tabId),
        activetabid: next,
    });
    return answered({ newactivetabid: next }, [workspace], `tab:${tabId}`);
}

function reorderTab(store: DemoStore, tabId: string, to: number): ServiceAnswer {
    const { tabids } = tabIds(store);
    if (!tabids.includes(tabId)) return answered(null, [], `tab:${tabId}`);
    const order = tabids.filter((id) => id !== tabId);
    order.splice(Math.max(0, Math.min(to, order.length)), 0, tabId);
    return answered(null, [change(store, WORKSPACE, { tabids: order })], `tab:${tabId}`);
}

/** A closed pane leaves its tab's list, so the app does not bring it back as a stray. */
function dropBlock(store: DemoStore, blockId: string): (Obj | null)[] {
    const tabId = String(store.get(`block:${blockId}`)?.parentoref ?? "").replace(/^tab:/, "");
    const blocks = (store.get(`tab:${tabId}`)?.blockids as string[] | undefined) ?? [];
    const tab = blocks.includes(blockId) ? change(store, `tab:${tabId}`, { blockids: blocks.filter((id) => id !== blockId) }) : null;
    // srv keeps an agent running when its pane closes, and marks its block; the app then offers Open and Shutdown.
    const meta = store.get(`block:${blockId}`)?.meta as Obj | undefined;
    const parked = AGENT_BLOCK_IDS.includes(blockId) ? change(store, `block:${blockId}`, { meta: { ...meta, "agent:parked": true } }) : null;
    return [tab, parked];
}

/** The answer to a tab or pane-list call, or null when the call is something else. */
export function answerTabs(call: ServiceCall, store: DemoStore): ServiceAnswer | null {
    const { service, method, args } = call;
    const text = (at: number) => String(args[at] ?? "");
    if (service === "object") {
        if (method === "DeleteBlock") return answered(null, dropBlock(store, text(0)), `block:${text(0)}`);
        // The app closes a pane with all its tabs at once.
        if (method === "ClosePane") {
            const ids = Array.isArray(args[0]) ? (args[0] as string[]) : [];
            return answered(null, ids.flatMap((id) => dropBlock(store, id)), `block:${ids.join(",")}`);
        }
        if (method === "UpdateTabName") return answered(null, [change(store, `tab:${text(0)}`, { name: text(1) })], `tab:${text(0)}`);
        return null;
    }
    if (service !== "workspace") return null;
    if (method === "CreateTab") return createTab(store, text(1), Boolean(args[2]), Boolean(args[3]));
    if (method === "CloseTab") return closeTab(store, text(1));
    if (method === "ReorderTab") return reorderTab(store, text(1), Number(args[2] ?? 0));
    if (method === "UpdateTabIds") {
        const workspace = change(store, WORKSPACE, { tabids: args[1] ?? [], pinnedtabids: args[2] ?? [] });
        return answered(null, [workspace], WORKSPACE);
    }
    if (method === "SetActiveTab") {
        const { tabids, pinned } = tabIds(store);
        const known = [...pinned, ...tabids].includes(text(1));
        return answered(null, known ? [change(store, WORKSPACE, { activetabid: text(1) })] : [], `tab:${text(1)}`);
    }
    return null;
}
