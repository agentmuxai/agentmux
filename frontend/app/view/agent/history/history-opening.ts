// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { getLayoutModelForStaticTab } from "@/layout/index";

let openings = 0;
/** The newest opening of each pane, by its layout node: the tabs of one pane open History in the same place. */
const newest = new Map<string, number>();

/** A click in this block that looks something up before it opens History. Answers whether it is still the newest such click in its pane. */
export function startOpening(currentBlockId: string): () => boolean {
    const pane = getLayoutModelForStaticTab()?.getNodeByBlockId(currentBlockId)?.id ?? currentBlockId;
    const mine = ++openings;
    newest.set(pane, mine);
    return () => newest.get(pane) === mine;
}
