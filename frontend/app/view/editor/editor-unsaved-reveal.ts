// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** How a close shows the Editor it asks: its window tab, its pane and its tab of the pane (reveal-block.ts). */

import { setPaneTabMoveGuard } from "@/app/element/pane-tab-move-guard";
import { registerCommandGuard } from "@/app/keybindings/app-api";
import { getObjectValue, makeORef } from "@/app/store/mos";
import { setActiveTab } from "@/app/store/tab-actions";
import { revealBlock } from "@/app/util/reveal-block";
import { showReleasedPane } from "@/layout/lib/tearOffPreview";
import { atoms } from "@/store/global";
import { confirmClosingUnsaved, losesWithView, unsavedBlocks } from "./editor-unsaved";

export const revealForQuestion = (blockId: string): Promise<unknown> => revealBlock(blockId, { localOnly: true, quiet: true });

const revealForMove = (blockId: string): Promise<unknown> => {
    // A drag released to tear the pane off has hidden it already.
    showReleasedPane();
    return revealForQuestion(blockId);
};

/** Before a move to another window or a replaced pane, which lose what is not saved: false when the text is kept. */
export const askBeforeMoving = (blockIds: readonly string[]): Promise<boolean> => confirmClosingUnsaved(blockIds, revealForMove);

// A tab dragged to another pane is built again there. An Editor's text goes with it; text kept only in a view does not.
setPaneTabMoveGuard((blockIds) => {
    const typed = blockIds.filter(losesWithView);
    if (typed.length === 0) return null;
    // The question shows the pane's own window tab: after a yes, back to the one the person was on.
    const was = atoms.activeTabId();
    return askBeforeMoving(typed).then(async (go) => {
        if (go && atoms.activeTabId() !== was) await setActiveTab(was);
        return go;
    });
});

/** The blocks of a window tab, for a move of the whole tab. */
export const blocksOfTab = (tabId: string): string[] => getObjectValue<Tab>(makeORef("tab", tabId))?.blockids ?? [];

/** `tab:close` closes the window's showing tab, and its Editors' unsaved text with it: an agent is refused, as srv
 *  refuses its other closes and moves of such a pane (`unsaved_editor.rs`). The person's own close still asks them. */
export const keepUnsavedFromAgents = (activeTabId: () => string): (() => void) =>
    registerCommandGuard((command) => {
        if (command !== "tab:close") return undefined;
        const [held] = unsavedBlocks(blocksOfTab(activeTabId()));
        return held && `UNSAVED: ${held} holds text that is not saved, and closing it would drop that text. Ask the person to save it, then try again`;
    });
