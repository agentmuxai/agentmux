// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** Whether a pane is still this window's: a minimize or a drag within it builds a pane again, a close or a move away does not. */

import { workspace } from "@/app/store/global";
import * as MOS from "@/app/store/mos";

/** How long after a pane's view goes the window has heard from srv whether the pane went too. */
export const PANE_GONE_AFTER_MS = 5000;

/** Whether a window tab of this window still has the pane of `blockId`. */
export function paneStillInWindow(blockId: string): boolean {
    const ws = workspace();
    const tabIds = [...(ws?.pinnedtabids ?? []), ...(ws?.tabids ?? [])];
    return tabIds.some((tabId) => MOS.getObjectValue<Tab>(MOS.makeORef("tab", tabId))?.blockids?.includes(blockId));
}
