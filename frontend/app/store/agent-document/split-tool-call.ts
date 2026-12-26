// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * A transcript can be cut between a tool call and its result: a history page boundary, or the seam between history and
 * the live stream. Parsed without its call, a result makes a node with no name and no input, under the call's id. These
 * join the two again, so the row reads as one parse of both halves would make it.
 */

import { toolDetailOf, toolIcon } from "../../agent-model/tool-descriptors";
import type { DocumentNode, ToolNode } from "../../agent-model/types";
import type { AgentDocumentState } from "./types";

/** A call still waiting for its result. */
const UNFINISHED: ReadonlySet<ToolNode["status"]> = new Set(["running", "pending_approval", "awaiting_answer"]);

/** A node made from a result whose call wasn't read. */
function isResultWithoutCall(node: DocumentNode | undefined): node is ToolNode {
    if (node?.type !== "tool" || (node.status !== "success" && node.status !== "failed")) return false;
    return node.toolName === "Unknown" || Object.keys(node.params).length === 0;
}

/** The result's outcome on the call's name and input. */
function joined(call: ToolNode, result: ToolNode): ToolNode {
    // An open question's line says it is waiting; with its result it is the tool's own line.
    const summary =
        call.status === "awaiting_answer"
            ? [toolIcon(call), call.toolName, toolDetailOf(call)].filter(Boolean).join(" ")
            : call.summary;
    return {
        ...result,
        tool: call.tool,
        toolName: call.toolName,
        params: call.params,
        summary,
        timestamp: call.timestamp ?? result.timestamp,
    };
}

/** `update`, an update to `held`, keeping the call's name and input when `update` was made from the result alone. */
export function withItsCall(held: ToolNode, update: ToolNode): ToolNode {
    return isResultWithoutCall(update) && held.toolName !== "Unknown" ? joined(held, update) : update;
}

/**
 * `state` with `calls`, read from lines above what it holds, named on their rows. A row stays where it is until the page
 * with its call loads. `state` itself when no row needs one.
 */
export function nameFoundCalls(state: AgentDocumentState, calls: ToolNode[]): AgentDocumentState {
    let nodes: DocumentNode[] | null = null;
    for (const call of calls) {
        const at = state.nodeIndexById.get(call.id);
        const held = at === undefined ? undefined : state.nodes[at];
        if (at === undefined || held?.type !== "tool") continue;
        const named = withItsCall(call, held);
        if (named === held) continue;
        (nodes ??= state.nodes.slice())[at] = { ...named, callAbove: true };
    }
    return nodes ? { ...state, nodes } : state;
}

/**
 * Before `older` is put above `state`'s nodes: each call in it whose result is already in the document takes that result
 * and the place of the call, and the result's own node is dropped. Both are returned as given when there is none.
 */
export function rejoinSplitToolCalls(
    state: AgentDocumentState,
    older: DocumentNode[]
): { state: AgentDocumentState; older: DocumentNode[] } {
    const taken = new Set<string>();
    const rejoined = older.map((node) => {
        if (node.type !== "tool" || !UNFINISHED.has(node.status)) return node;
        const at = state.nodeIndexById.get(node.id);
        const held = at === undefined ? undefined : state.nodes[at];
        if (held?.type !== "tool" || !(held.callAbove || isResultWithoutCall(held))) return node;
        taken.add(node.id);
        return joined(node, held);
    });
    if (taken.size === 0) return { state, older };
    const nodes = state.nodes.filter((n) => !taken.has(n.id));
    return {
        state: {
            ...state,
            nodes,
            nodeIdSet: new Set([...state.nodeIdSet].filter((id) => !taken.has(id))),
            nodeIndexById: new Map(nodes.map((n, i) => [n.id, i])),
        },
        older: rejoined,
    };
}
