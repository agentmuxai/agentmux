// Copyright 2025-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Window-identity signals — split out of global.ts's "Global signals"
// section. Lives in its own module (rather than inline in global.ts) so
// tab-actions.ts can read `workspace`/`activeTabId` without creating an
// import cycle with global.ts (global.ts re-exports tab-actions.ts's
// createTab/setActiveTab, and tab-actions.ts needs workspace/activeTabId —
// routing both global.ts and tab-actions.ts through this shared base module
// avoids the cycle). Re-exported from global.ts for backward-compat (97
// files import from that module).

import { createMemo, createSignal } from "solid-js";
import * as MOS from "./mos";

// Window identity — set once at init, never change.
export const [windowId, setWindowId] = createSignal("");
export const [clientId, setClientId] = createSignal("");
export const [staticTabId, setStaticTabId] = createSignal("");

/**
 * The object at `oref`, kept in the cache for as long as the memo reading it depends on it. `getObjectValue` alone
 * leaves it to be dropped after an idle spell; the next update then goes to a new entry no memo listens to, and the
 * window stops following it (#52121). Startup pins only what the window starts with, not the workspace it switches to.
 */
function followed<T extends MuxObj>(oref: string): T {
    const [value] = MOS.useMuxObjectValue<T>(oref);
    return value();
}

// Derived objects from MOS
export const client = createMemo<Client>(() => {
    const cid = clientId();
    if (!cid) return null;
    return followed<Client>(MOS.makeORef("client", cid));
});

export const muxWindow = createMemo<MuxWindow>(() => {
    const wid = windowId();
    if (!wid) return null;
    return followed<MuxWindow>(MOS.makeORef("window", wid));
});

export const workspace = createMemo<Workspace>(() => {
    const win = muxWindow();
    if (!win) return null;
    return followed<Workspace>(MOS.makeORef("workspace", win.workspaceid));
});

export const tabAtom = createMemo<Tab>(() => {
    return MOS.getObjectValue(MOS.makeORef("tab", staticTabId()));
});

export const activeTabId = createMemo<string>(() => {
    const ws = workspace();
    const tabId = staticTabId();
    if (!ws) return tabId;
    return ws.activetabid || ws.pinnedtabids?.[0] || ws.tabids?.[0] || tabId;
});

// NOTE: uiContext must use activeTabId (derived from workspace), NOT staticTabId.
// staticTabId is set once at init and never changes. activeTabId tracks the
// workspace's current active tab so backend service calls get the correct tab.
export const uiContext = createMemo<UIContext>(() => ({
    windowid: windowId(),
    activetabid: activeTabId(),
}));
