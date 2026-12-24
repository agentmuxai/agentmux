// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * A history read can start at a tool's result: a restore's byte budget, or a page of so many lines, cuts wherever it
 * falls, and a turn longer than the budget has no turn start to cut at. The row then has no name. Its call is on a line
 * above, which the pane may never load (a full live feed stops paging), so it is looked for here: read back and take
 * the call's name and input. No rows are added.
 */

import type { DocumentNode, ToolNode } from "../../../agent-model/types";

/** The first read back: a call is usually a few lines above its result. */
const FIRST_LOOK_LINES = 200;
/** Each read after that. */
const LOOK_LINES = 2_000;
/** How far above the read's first line a call is looked for. */
const MAX_LOOK_LINES = 10_000;

export interface EarlierLines {
    lines: string[];
    /** The line number of `lines[0]`. */
    from: number;
}

/** The calls, found above line `readStart`, of the rows in `nodes` that have no name. */
export async function findEarlierCalls(
    nodes: readonly DocumentNode[],
    readStart: number,
    read: (before: number, max: number) => Promise<EarlierLines | null>,
    parse: (lines: string[]) => DocumentNode[]
): Promise<ToolNode[]> {
    const missing = new Set(nodes.filter((n) => n.type === "tool" && n.toolName === "Unknown").map((n) => n.id));
    const found: ToolNode[] = [];
    let before = readStart;
    let max = FIRST_LOOK_LINES;
    while (missing.size > 0 && before > 0 && readStart - before < MAX_LOOK_LINES) {
        const earlier = await read(before, Math.min(max, before, MAX_LOOK_LINES - (readStart - before)));
        if (!earlier || earlier.lines.length === 0 || earlier.from >= before) break;
        for (const node of parse(earlier.lines)) {
            if (node.type === "tool" && node.toolName !== "Unknown" && missing.delete(node.id)) found.push(node);
        }
        before = earlier.from;
        max = LOOK_LINES;
    }
    return found;
}
