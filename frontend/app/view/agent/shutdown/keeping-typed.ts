// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The one way this window asks srv to end an agent in a pane (the menu's Shut down and `/shutdown`), so neither loses
 * what the person typed.
 */

import { flushAgentDraft } from "../agent-input-history";
import { putBackUnsent, saveUnsent, takeUnsentForShutdown, type ReturnedTyped } from "./return-unsent";

/**
 * Run `shutDown` for the agent of `blockId`. What the pane holds is taken now and added to the message box afterwards,
 * behind what srv adds from its queue; a draft still waiting to be written goes first, so it can't replace that. When
 * the shutdown fails the pane gets its messages back and the failure is thrown on. The answer counts both.
 */
export async function shutDownKeepingTyped<S extends Partial<ReturnedTyped>>(
    blockId: string,
    shutDown: () => Promise<S>
): Promise<S & ReturnedTyped> {
    const unsent = takeUnsentForShutdown(blockId);
    let summary: S;
    try {
        if (unsent.agentId) await flushAgentDraft(unsent.agentId);
        summary = await shutDown();
    } catch (e) {
        await putBackUnsent(blockId, unsent);
        throw e;
    }
    const mine = await saveUnsent(unsent);
    return {
        ...summary,
        returned_typed: (summary?.returned_typed ?? 0) + mine.returned_typed,
        unsaved_typed: (summary?.unsaved_typed ?? 0) + mine.unsaved_typed,
        returned_files: !!summary?.returned_files || mine.returned_files,
    };
}
