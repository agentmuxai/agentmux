// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * macOS: a window tab let go over another AgentMux window. The host's mouse hook asks that window
 * (`tabdrag:merge-direct`), which takes the tab when the point is on its tab strip and says so either way. The window
 * the tab comes from hears of the same release, and tears the tab off only when no other window takes it. The host
 * keeps the two in step (`tear_off_hook/handover.rs`). Linux has a claim for this instead (foreign-drop.ts).
 */

import { getApi } from "@/store/global";
import { Logger } from "@/util/logger";
import { isMacOS } from "@/util/platformutil";

/** Tells the tab's source whether this window takes the tab that was let go over it. */
export function answerTabDrop(tabId: string, taken: boolean): void {
    if (!isMacOS()) return;
    getApi()
        .answerTabDrop?.(tabId, taken)
        .catch((err) => Logger.warn("dnd:cross", "answer_tab_drop failed", { tabId, taken, error: String(err) }));
}

/** Whether another window takes the tab that was just let go. Answers at once when it was over none. */
export async function takenByAnotherWindow(tabId: string): Promise<boolean> {
    if (!isMacOS()) return false;
    try {
        const taken = (await getApi().tabDropTaken?.(tabId)) ?? false;
        if (taken) Logger.info("dnd:cross", "another window takes the tab; not tearing it off", { tabId });
        return taken;
    } catch (err) {
        Logger.warn("dnd:cross", "tab_drop_taken failed; tearing the tab off", { tabId, error: String(err) });
        return false;
    }
}
