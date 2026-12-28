// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * A window tab let go over another AgentMux window. On macOS and Windows the host's mouse hook asks that window
 * (`tabdrag:merge-direct`), which takes the tab when the point is on its tab strip and says so either way. The window
 * the tab comes from hears of the same release, and tears the tab off only when no other window takes it. The host
 * keeps the two in step (`tear_off_hook/handover.rs`): only one of them gets the tab. Linux has a claim for this
 * instead (foreign-drop.ts).
 */

import { getApi } from "@/store/global";
import { Logger } from "@/util/logger";
import { isMacOS, isWindows } from "@/util/platformutil";
import type { WindowTabDragData } from "./foreign-drop";
import { askForTab, type Leaving } from "./tab-leaving";

/** Whether the host's mouse hook sees where a window tab is let go. */
const hookSees = (): boolean => isMacOS() || isWindows();

/** A window tab let go over this window. `drag`, from the host's hook, tells the drag from an earlier one of the tab. */
export type TabOverHere = WindowTabDragData & { drag?: number };

/** Tells the host whether this window takes the tab. False when that no longer counts: the source has the tab. */
async function answer({ tabId, drag }: TabOverHere, taken: boolean): Promise<boolean> {
    try {
        return (await getApi().answerTabDrop?.(drag ?? 0, taken)) ?? false;
    } catch (err) {
        Logger.warn("dnd:cross", "answer_tab_drop failed", { tabId, drag, taken, error: String(err) });
        return false;
    }
}

/** This window leaves the tab that was let go over it to its source. */
export function declineTab(dropped: TabOverHere): void {
    if (hookSees()) void answer(dropped, false);
}

/**
 * This window wants the tab that was let go over its strip. Resolves with how it leaves its window once it may be
 * moved, or null when it must be left alone: the answer came too late, or the person keeps it for its unsaved text.
 */
export async function takeTab(dropped: TabOverHere): Promise<Leaving | null> {
    const { tabId, sourceWindowLabel } = dropped;
    if (hookSees() && !(await answer(dropped, true))) {
        Logger.info("dnd:cross", "too late to take the tab; leaving it to its window", { tabId });
        return null;
    }
    const leaving = await askForTab(tabId, sourceWindowLabel);
    if (!leaving) Logger.info("dnd:cross", "the tab stays in its window", { tabId });
    return leaving;
}

/** Whether another window takes the tab that was just let go. Answers at once when it was over none. */
export async function takenByAnotherWindow(tabId: string): Promise<boolean> {
    if (!hookSees()) return false;
    let taken = false;
    try {
        taken = (await getApi().tabDropTaken?.(tabId)) ?? false;
    } catch (err) {
        Logger.warn("dnd:cross", "tab_drop_taken failed; tearing the tab off", { tabId, error: String(err) });
    }
    if (taken) Logger.info("dnd:cross", "another window takes the tab; not tearing it off", { tabId });
    return taken;
}
