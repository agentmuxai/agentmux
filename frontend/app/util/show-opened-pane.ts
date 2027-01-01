// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { showBlockWithoutFocus } from "./reveal-block";

const TRIES = 10;
const TRY_MS = 50;

/** Shows the pane a `pane.open` answered with, without moving focus: beside a magnified pane it would stay hidden,
 *  and the click would seem to do nothing. It is placed a moment after srv answers, so try for a short while. */
export async function showOpenedPane(opened: unknown): Promise<void> {
    const blockId = (opened as { block_id?: string } | undefined)?.block_id;
    if (!blockId) return;
    for (let i = 0; i < TRIES; i++) {
        if (await showBlockWithoutFocus(blockId).catch(() => false)) return;
        await new Promise((r) => setTimeout(r, TRY_MS));
    }
}
