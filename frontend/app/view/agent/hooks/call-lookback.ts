// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * A history read can start at a tool's result: a restore's byte budget, or a page of so many lines, cuts wherever it
 * falls, and a turn longer than the budget has no turn start to cut at. The row then has no name. Its call is on a line
 * above, which the pane may never load (a full live feed stops paging), so it is looked for here: read back and take
 * the call's name and input. No rows are added.
 *
 * This runs on the window's thread, so only the lines that can hold a missing call are parsed.
 */

import type { DocumentNode, ToolNode } from "../../../agent-model/types";

/** The first read back: a call is usually a few lines above its result. */
const FIRST_LOOK_LINES = 200;
/** Each read after that. */
const LOOK_LINES = 2_000;
/** How far above the read's first line a call is looked for. */
const MAX_LOOK_LINES = 10_000;

/**
 * A row id its translator builds, so no raw line holds it: agy's, from the conversation and step number. It is looked
 * for in the first read only, parsed whole.
 */
const isBuiltId = (id: string) => id.startsWith("agy-");

const PARENT_ID = /"parent_tool_use_id"\s*:\s*"[^"]*"/g;

/** Whether `line` can hold the call `id`. A subagent's lines name their parent call's id and hold none of it. */
function mayHoldCall(line: string, id: string): boolean {
    if (!line.includes(id)) return false;
    return !line.includes('"parent_tool_use_id"') || line.replace(PARENT_ID, "").includes(id);
}

/** A row made from a result whose call wasn't read: the translators call its tool "Unknown", or "unknown". */
export const isUnnamedRow = (node: DocumentNode): boolean =>
    node.type === "tool" && (node.toolName === "Unknown" || node.toolName === "unknown");

export interface EarlierLines {
    lines: string[];
    /** The line number of `lines[0]`. */
    from: number;
}

/** The calls of the rows `ids`, found above line `readStart`. */
export async function findEarlierCalls(
    ids: readonly string[],
    readStart: number,
    read: (before: number, max: number) => Promise<EarlierLines | null>,
    parse: (lines: string[]) => DocumentNode[]
): Promise<ToolNode[]> {
    const missing = new Set(ids);
    const found: ToolNode[] = [];
    let before = readStart;
    let max = FIRST_LOOK_LINES;
    while (missing.size > 0 && before > 0 && readStart - before < MAX_LOOK_LINES) {
        const earlier = await read(before, Math.min(max, before, MAX_LOOK_LINES - (readStart - before)));
        if (!earlier || earlier.lines.length === 0 || earlier.from >= before) break;
        const wanted = [...missing];
        const built = before === readStart ? wanted.filter(isBuiltId) : [];
        const lines = built.length > 0 ? earlier.lines : earlier.lines.filter((line) => wanted.some((id) => mayHoldCall(line, id)));
        for (const node of lines.length > 0 ? parse(lines) : []) {
            if (node.type === "tool" && !isUnnamedRow(node) && missing.delete(node.id)) found.push(node);
        }
        for (const id of built) missing.delete(id);
        before = earlier.from;
        max = LOOK_LINES;
    }
    return found;
}
