// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { MOS, workspace } from "@/app/store/global";

/** Whether `blockId` is in a tab of this window's workspace: undefined while a tab is not loaded to say. Reactive. */
export function paneIsHere(blockId: string): boolean | undefined {
    const ws = workspace();
    if (!ws) return undefined;
    let unknown = false;
    for (const tabId of [...(ws.pinnedtabids ?? []), ...(ws.tabids ?? [])]) {
        const tab = MOS.getObjectValue<Tab>(MOS.makeORef("tab", tabId));
        if (!tab) unknown = true;
        else if (tab.blockids?.includes(blockId)) return true;
    }
    return unknown ? undefined : false;
}
