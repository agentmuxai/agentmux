// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** How a close shows the Editor it asks: its window tab, its pane and its tab of the pane (reveal-block.ts). */

import { registerCommandGuard } from "@/app/keybindings/app-api";
import { getObjectValue, makeORef } from "@/app/store/mos";
import { revealBlock } from "@/app/util/reveal-block";
import { confirmClosingUnsaved, unsavedBlocks } from "./editor-unsaved";

export const revealForQuestion = (blockId: string): Promise<unknown> => revealBlock(blockId, { localOnly: true, quiet: true });

/** Before a move to another window, which builds the Editor again from what is saved: false when the text is kept. */
export const askBeforeMoving = (blockIds: readonly string[]): Promise<boolean> => confirmClosingUnsaved(blockIds, revealForQuestion);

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
