// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * A transcript cut between a tool call and its result: a history page boundary, or the seam between history and the
 * live stream. The joined pane must read as one parse of both halves does.
 */

import { describe, expect, it } from "vitest";
import type { DocumentNode, ToolNode } from "../../agent-model/types";
import { parseHistoryLines } from "../../view/agent/parseHistoryLines";
import { update } from "./reducer";
import { AgentDocumentState, initialState } from "./types";

const call = (id: string, name: string, input: Record<string, unknown>) =>
    JSON.stringify({ type: "assistant", message: { role: "assistant", content: [{ type: "tool_use", id, name, input }] } });
const result = (id: string, content = "ok") =>
    JSON.stringify({ type: "user", message: { role: "user", content: [{ type: "tool_result", tool_use_id: id, content }] } });

const parse = (lines: string[]) => parseHistoryLines(lines, "claude-stream-json").nodes;
const tools = (nodes: DocumentNode[]) => nodes.filter((n): n is ToolNode => n.type === "tool");
/** What the row shows. */
const shown = (nodes: DocumentNode[]) =>
    tools(nodes).map(({ id, tool, toolName, params, status, summary, result: r }) => ({ id, tool, toolName, params, status, summary, result: r }));

const load = (state: AgentDocumentState, lines: string[]) => update(state, { type: "HistoryLoaded", nodes: parse(lines) });

const read = [call("t1", "Read", { file_path: "/a/one.ts" }), result("t1", "one")];

describe("a tool call split from its result", () => {
    it("is named when the older page brings the call", () => {
        const newer = load(initialState(), [read[1]]).state;
        const r = load(newer, [read[0]]);

        expect(shown(r.state.nodes)).toEqual(shown(parse(read)));
        expect(r.state.nodeIdSet).toEqual(new Set(["t1"]));
        expect(r.state.nodeIndexById).toEqual(new Map([["t1", 0]]));
        // It has its result: nothing was canceled on the way.
        expect(r.events.map((e) => e.type)).toEqual(["history-loaded"]);
    });

    it("keeps every row in place when the cut falls among parallel calls", () => {
        const lines = [
            call("a", "Read", { file_path: "/a/one.ts" }),
            call("b", "Bash", { command: "ls" }),
            result("a"),
            result("b"),
            call("c", "Grep", { pattern: "x" }),
            result("c"),
        ];
        for (let cut = 1; cut < lines.length; cut++) {
            const r = load(load(initialState(), lines.slice(cut)).state, lines.slice(0, cut));

            expect(shown(r.state.nodes), `cut at ${cut}`).toEqual(shown(parse(lines)));
            expect(r.state.nodeIndexById).toEqual(new Map([["a", 0], ["b", 1], ["c", 2]]));
        }
    });

    it("reads as answered when it was a question", () => {
        const lines = [call("q", "AskUserQuestion", { questions: [{ question: "Which?", header: "H", options: [] }] }), result("q", "that one")];
        const r = load(load(initialState(), [lines[1]]).state, [lines[0]]);

        expect(shown(r.state.nodes)).toEqual(shown(parse(lines)));
        expect(tools(r.state.nodes)[0].question).toBeUndefined();
    });

    it("is named when history is restored above a result already on screen", () => {
        const live = load(initialState(), [read[1]]).state;
        const r = update(live, { type: "HistoryRestored", fromSnapshot: true, nodes: parse([read[0]]) });

        expect(shown(r.state.nodes)).toEqual(shown(parse(read)));
        expect(r.state.nodeIndexById).toEqual(new Map([["t1", 0]]));
    });

    it("is named from a call found above, and takes the call's place when that page loads", () => {
        const lines = [call("a", "Read", { file_path: "/a/one.ts" }), call("b", "Bash", { command: "ls" }), result("b"), result("a")];
        const newest = load(initialState(), [lines[3]]).state;
        const named = update(newest, { type: "ToolCallsFound", calls: tools(parse([lines[0]])) }).state;

        expect(shown(named.nodes)).toEqual(shown(parse([lines[0], lines[3]])));
        // Nothing to name: the same document.
        expect(update(named, { type: "ToolCallsFound", calls: tools(parse([lines[1]])) }).state).toBe(named);

        const all = load(named, lines.slice(0, 3)).state;
        expect(shown(all.nodes)).toEqual(shown(parse(lines)));
    });

    it("keeps its name when the result arrives on the live stream after history", () => {
        const history = load(initialState(), [read[0]]).state;
        const [nameless] = parse([read[1]]);
        const r = update(history, { type: "StreamFlush", newNodes: [], updatedNodes: [nameless] });

        expect(shown(r.state.nodes)).toEqual(shown(parse(read)));
    });
});
