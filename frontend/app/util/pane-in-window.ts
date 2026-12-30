// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** Whether a pane is still this window's: a minimize or a drag within it builds a pane again, a close or a move away does not. */

import { workspace } from "@/app/store/global";
import * as MOS from "@/app/store/mos";

/** Whether a window tab of this window still has the pane of `blockId`; undefined while a tab that may isn't loaded. */
export function paneStillInWindow(blockId: string): boolean | undefined {
    const ws = workspace();
    if (!ws) return undefined;
    let unknown = false;
    for (const tabId of [...(ws.pinnedtabids ?? []), ...(ws.tabids ?? [])]) {
        const tab = MOS.getObjectValue<Tab>(MOS.makeORef("tab", tabId));
        if (tab?.blockids?.includes(blockId)) return true;
        unknown ||= !tab;
    }
    return unknown ? undefined : false;
}
