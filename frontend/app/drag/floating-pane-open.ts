// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Opening the floating window a torn-off pane or pane tab moves into, with the one retry policy every tear-off
 * uses (the whole pane, `tear-off-pane.ts`; one tab of it, `pane-tab-tearoff.ts`):
 * - a pane that is still closing makes the host refuse for a moment ("currently closing"): wait 350 ms and try
 *   once more;
 * - the pane's picture is best-effort: a failure with one is tried again without it, and that attempt gets the
 *   same wait for a closing pane;
 * - anything else is a failure. Never throws.
 */

import { getApi } from "@/store/global";
import { Logger } from "@/util/logger";
import { sleep } from "@/util/util";

export async function openFloatingPaneWindow(args: Record<string, unknown>): Promise<boolean> {
    try {
        await getApi().windows.openFloatingPane(args);
        return true;
    } catch (e) {
        if (!String(e).includes("currently closing")) {
            if (args.snapshot) {
                // The picture is best-effort: never let it fail the tear-off.
                Logger.warn("dnd:cross", "open_floating_pane_window failed with a snapshot — retrying without it", {
                    error: String(e),
                    paneId: args.pane_id,
                });
                return openFloatingPaneWindow({ ...args, snapshot: undefined });
            }
            Logger.error("dnd:cross", "open_floating_pane_window failed", { error: String(e), paneId: args.pane_id });
            return false;
        }
    }
    await sleep(350);
    try {
        await getApi().windows.openFloatingPane(args);
        return true;
    } catch (e) {
        Logger.error("dnd:cross", "open_floating_pane_window failed after retry", { error: String(e), paneId: args.pane_id });
        return false;
    }
}
