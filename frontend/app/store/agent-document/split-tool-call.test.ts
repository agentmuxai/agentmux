// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * A transcript cut between a tool call and its result: a history page boundary, or the seam between history and the
 * live stream. The joined pane must read as one parse of both halves does.
 */

import { describe, expect, it } from "vitest";
import type { DocumentNode, ToolNode, UserMessageNode } from "../../agent-model/types";
import { parseHistoryLines } from "../../view/agent/parseHistoryLines";
import { update } from "./reducer";
import { nameFoundCalls, rejoinSplitToolCalls, withItsCall } from "./split-tool-call";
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

function makeToolNode(partial: Partial<ToolNode> & { id: string }): ToolNode {
    return {
        type: "tool",
        tool: "Read",
        toolName: "Read",
        params: { path: "/test" },
        status: "running",
        summary: "Read /test",
        timestamp: 1000,
        collapsed: false,
        ...partial,
    };
}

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

describe("withItsCall unit tests", () => {
    it("joins call name and params onto a result without call with success status", () => {
        const heldCall = makeToolNode({
            id: "call-1",
            tool: "Bash",
            toolName: "Bash",
            params: { command: "echo hello" },
            status: "running",
            summary: "Run echo hello",
            timestamp: 1000,
        });
        const resultWithoutCall = makeToolNode({
            id: "call-1",
            toolName: "Unknown",
            params: {},
            status: "success",
            result: { stdout: "hello\n" },
            timestamp: 1050,
        });

        const joined = withItsCall(heldCall, resultWithoutCall);

        expect(joined.id).toBe("call-1");
        expect(joined.tool).toBe("Bash");
        expect(joined.toolName).toBe("Bash");
        expect(joined.params).toEqual({ command: "echo hello" });
        expect(joined.status).toBe("success");
        expect(joined.result).toEqual({ stdout: "hello\n" });
        expect(joined.summary).toBe("Run echo hello");
        expect(joined.timestamp).toBe(1000);
    });

    it("joins call name and params onto a result without call with failed status", () => {
        const heldCall = makeToolNode({
            id: "call-2",
            tool: "Read",
            toolName: "Read",
            params: { file: "missing.txt" },
            status: "running",
            summary: "Read missing.txt",
            timestamp: 2000,
        });
        const resultWithoutCall = makeToolNode({
            id: "call-2",
            toolName: "Unknown",
            params: {},
            status: "failed",
            result: { error: "File not found" },
            timestamp: 2100,
        });

        const joined = withItsCall(heldCall, resultWithoutCall);

        expect(joined.toolName).toBe("Read");
        expect(joined.params).toEqual({ file: "missing.txt" });
        expect(joined.status).toBe("failed");
        expect(joined.result).toEqual({ error: "File not found" });
        expect(joined.timestamp).toBe(2000);
    });

    it("joins when toolName is known but params is empty", () => {
        const heldCall = makeToolNode({
            id: "call-empty-params",
            tool: "Bash",
            toolName: "Bash",
            params: { command: "ls -la" },
            status: "running",
            summary: "Run ls -la",
        });
        const resultWithKnownNameEmptyParams = makeToolNode({
            id: "call-empty-params",
            toolName: "Bash",
            params: {},
            status: "success",
            result: { stdout: "file.txt" },
        });

        const joined = withItsCall(heldCall, resultWithKnownNameEmptyParams);
        expect(joined.params).toEqual({ command: "ls -la" });
        expect(joined.result).toEqual({ stdout: "file.txt" });
    });

    it("joins when toolName is Unknown even if params is non-empty", () => {
        const heldCall = makeToolNode({
            id: "call-unknown-name",
            tool: "Read",
            toolName: "Read",
            params: { file: "test.ts" },
            status: "running",
            summary: "Read test.ts",
        });
        const resultWithUnknownName = makeToolNode({
            id: "call-unknown-name",
            toolName: "Unknown",
            params: { raw: "something" },
            status: "success",
            result: { content: "contents" },
        });

        const joined = withItsCall(heldCall, resultWithUnknownName);
        expect(joined.toolName).toBe("Read");
        expect(joined.params).toEqual({ file: "test.ts" });
    });

    it("falls back to result timestamp when call timestamp is undefined", () => {
        const heldCall = makeToolNode({
            id: "call-3",
            toolName: "Bash",
            params: { cmd: "ls" },
            timestamp: undefined,
        });
        const resultWithoutCall = makeToolNode({
            id: "call-3",
            toolName: "Unknown",
            params: {},
            status: "success",
            timestamp: 3500,
        });

        const joined = withItsCall(heldCall, resultWithoutCall);
        expect(joined.timestamp).toBe(3500);
    });

    it("computes exact tool icon, name, and detail summary for an open question awaiting_answer", () => {
        const heldCall = makeToolNode({
            id: "q-1",
            tool: "Read",
            toolName: "Read",
            params: { file_path: "/path/to/file.ts" },
            status: "awaiting_answer",
            summary: "Waiting for user answer",
        });
        const resultWithoutCall = makeToolNode({
            id: "q-1",
            toolName: "Unknown",
            params: {},
            status: "success",
            result: { content: "ok" },
        });

        const joined = withItsCall(heldCall, resultWithoutCall);
        // ToolDescriptor for Read has icon "📖", toolName "Read", detail "/path/to/file.ts"
        expect(joined.summary).toBe("📖 Read /path/to/file.ts");
    });

    it("returns update unmodified when update is already a named call with params", () => {
        const heldCall = makeToolNode({ id: "c1", toolName: "Read", params: { a: 1 } });
        const namedUpdate = makeToolNode({ id: "c1", toolName: "Grep", params: { pattern: "foo" }, status: "success" });

        expect(withItsCall(heldCall, namedUpdate)).toBe(namedUpdate);
    });

    it("returns update unmodified when update status is not success or failed", () => {
        const heldCall = makeToolNode({ id: "c1", toolName: "Read", params: { a: 1 } });
        const runningUpdate = makeToolNode({ id: "c1", toolName: "Unknown", params: {}, status: "running" });

        expect(withItsCall(heldCall, runningUpdate)).toBe(runningUpdate);
    });

    it("returns update unmodified when held has toolName Unknown", () => {
        const heldCall = makeToolNode({ id: "c1", toolName: "Unknown", params: {} });
        const resultWithoutCall = makeToolNode({ id: "c1", toolName: "Unknown", params: {}, status: "success" });

        expect(withItsCall(heldCall, resultWithoutCall)).toBe(resultWithoutCall);
    });
});

describe("nameFoundCalls unit tests", () => {
    it("returns identical state reference when calls is empty or has no matches", () => {
        const state = initialState();
        expect(nameFoundCalls(state, [])).toBe(state);

        const call1 = makeToolNode({ id: "non-existent" });
        expect(nameFoundCalls(state, [call1])).toBe(state);
    });

    it("skips non-tool nodes in state when call id matches", () => {
        const userNode: UserMessageNode = { type: "user_message", id: "u1", message: "hello", timestamp: 100 };
        const state: AgentDocumentState = {
            ...initialState(),
            nodes: [userNode],
            nodeIdSet: new Set(["u1"]),
            nodeIndexById: new Map([["u1", 0]]),
        };

        const callNode = makeToolNode({ id: "u1", toolName: "Bash", params: { cmd: "ls" } });
        expect(nameFoundCalls(state, [callNode])).toBe(state);
    });

    it("names rows not at index 0, names multiple calls in one go, and leaves input state unmodified", () => {
        const node0 = makeToolNode({ id: "row-0", toolName: "Read", params: { path: "a" }, status: "success" });
        const nameless1 = makeToolNode({ id: "row-1", toolName: "Unknown", params: {}, status: "success", result: { stdout: "one" } });
        const userMid: UserMessageNode = { type: "user_message", id: "u-mid", message: "middle", timestamp: 120 };
        const nameless2 = makeToolNode({ id: "row-2", toolName: "Unknown", params: {}, status: "failed", result: { error: "two" } });

        const originalNodes = [node0, nameless1, userMid, nameless2];
        const state: AgentDocumentState = {
            ...initialState(),
            nodes: originalNodes,
            nodeIdSet: new Set(["row-0", "row-1", "u-mid", "row-2"]),
            nodeIndexById: new Map([
                ["row-0", 0],
                ["row-1", 1],
                ["u-mid", 2],
                ["row-2", 3],
            ]),
        };

        const call1 = makeToolNode({ id: "row-1", tool: "Bash", toolName: "Bash", params: { command: "cmd1" }, status: "running", summary: "Bash 1" });
        const call2 = makeToolNode({ id: "row-2", tool: "Grep", toolName: "Grep", params: { pattern: "pat2" }, status: "running", summary: "Grep 2" });

        const updated = nameFoundCalls(state, [call1, call2]);

        // Returns new state and does not mutate the given state or its nodes array
        expect(updated).not.toBe(state);
        expect(updated.nodes).not.toBe(state.nodes);
        expect((state.nodes[1] as any).callAbove).toBeUndefined();
        expect((state.nodes[3] as any).callAbove).toBeUndefined();

        // Row 0 and userMid are unchanged
        expect(updated.nodes[0]).toBe(node0);
        expect(updated.nodes[2]).toBe(userMid);

        // Row 1 (at index 1) is named
        const updated1 = updated.nodes[1] as ToolNode;
        expect(updated1.toolName).toBe("Bash");
        expect(updated1.params).toEqual({ command: "cmd1" });
        expect(updated1.callAbove).toBe(true);

        // Row 2 (at index 3) is also named in the same pass
        const updated2 = updated.nodes[3] as ToolNode;
        expect(updated2.toolName).toBe("Grep");
        expect(updated2.params).toEqual({ pattern: "pat2" });
        expect(updated2.callAbove).toBe(true);
    });
});

describe("rejoinSplitToolCalls unit tests", () => {
    it("returns same state and older references when nothing can be joined", () => {
        const state = initialState();
        const older: DocumentNode[] = [makeToolNode({ id: "finished", status: "success" })];

        const r = rejoinSplitToolCalls(state, older);
        expect(r.state).toBe(state);
        expect(r.older).toBe(older);
    });

    it("leaves a row in the document that has its own name, params, and no callAbove alone, returning same objects", () => {
        const selfContainedResult = makeToolNode({
            id: "call-full",
            toolName: "Read",
            params: { path: "standalone.ts" },
            status: "success",
            result: { content: "full" },
            callAbove: undefined,
        });
        const state: AgentDocumentState = {
            ...initialState(),
            nodes: [selfContainedResult],
            nodeIdSet: new Set(["call-full"]),
            nodeIndexById: new Map([["call-full", 0]]),
        };

        const olderCall = makeToolNode({ id: "call-full", status: "running", toolName: "Read" });
        const older = [olderCall];

        const r = rejoinSplitToolCalls(state, older);
        expect(r.state).toBe(state);
        expect(r.older).toBe(older);
    });

    it("leaves already finished calls (success/failed) in older alone", () => {
        const heldResult = makeToolNode({ id: "call-1", toolName: "Unknown", params: {}, status: "success", callAbove: true });
        const state: AgentDocumentState = {
            ...initialState(),
            nodes: [heldResult],
            nodeIdSet: new Set(["call-1"]),
            nodeIndexById: new Map([["call-1", 0]]),
        };

        const finishedSuccess = makeToolNode({ id: "call-1", status: "success" });
        const r = rejoinSplitToolCalls(state, [finishedSuccess]);

        expect(r.state).toBe(state);
        expect(r.older[0]).toBe(finishedSuccess);
    });

    it("leaves non-tool nodes in older alone", () => {
        const state = initialState();
        const userNode: UserMessageNode = { type: "user_message", id: "u1", message: "prompt", timestamp: 100 };

        const r = rejoinSplitToolCalls(state, [userNode]);
        expect(r.state).toBe(state);
        expect(r.older[0]).toBe(userNode);
    });

    it("rejoins for each of the three unfinished statuses: running, pending_approval, awaiting_answer", () => {
        const statuses = ["running", "pending_approval", "awaiting_answer"] as const;

        for (const st of statuses) {
            const heldResult = makeToolNode({
                id: `call-${st}`,
                toolName: "Unknown",
                params: {},
                status: "success",
                result: { ok: true },
                callAbove: true,
            });
            const state: AgentDocumentState = {
                ...initialState(),
                nodes: [heldResult],
                nodeIdSet: new Set([`call-${st}`]),
                nodeIndexById: new Map([[`call-${st}`, 0]]),
            };

            const unfinishedCall = makeToolNode({
                id: `call-${st}`,
                tool: "Read",
                toolName: "Read",
                params: { path: "f.ts" },
                status: st,
                summary: `Read f.ts (${st})`,
            });

            const r = rejoinSplitToolCalls(state, [unfinishedCall]);

            expect(r.state.nodes).toHaveLength(0);
            expect(r.older).toHaveLength(1);
            const joined = r.older[0] as ToolNode;
            expect(joined.id).toBe(`call-${st}`);
            expect(joined.toolName).toBe("Read");
            expect(joined.status).toBe("success");
            expect(joined.result).toEqual({ ok: true });
        }
    });

    it("rejoins two split calls on one page and keeps every node index and id set in sync", () => {
        const intermediateNode: UserMessageNode = { type: "user_message", id: "u-mid", message: "middle user text", timestamp: 150 };
        const resultA = makeToolNode({ id: "call-a", toolName: "Unknown", params: {}, status: "success", result: { stdout: "result a" }, callAbove: true });
        const resultB = makeToolNode({ id: "call-b", toolName: "Unknown", params: {}, status: "failed", result: { error: "error b" }, callAbove: true });
        const tailNode: DocumentNode = makeToolNode({ id: "tail", status: "success" });

        const state: AgentDocumentState = {
            ...initialState(),
            nodes: [resultA, intermediateNode, resultB, tailNode],
            nodeIdSet: new Set(["call-a", "u-mid", "call-b", "tail"]),
            nodeIndexById: new Map([
                ["call-a", 0],
                ["u-mid", 1],
                ["call-b", 2],
                ["tail", 3],
            ]),
        };

        const olderCallA = makeToolNode({ id: "call-a", toolName: "Bash", params: { cmd: "a" }, status: "running" });
        const olderCallB = makeToolNode({ id: "call-b", toolName: "Grep", params: { pat: "b" }, status: "pending_approval" });
        const olderUnrelated = makeToolNode({ id: "unrelated", status: "running" });

        const r = rejoinSplitToolCalls(state, [olderCallA, olderCallB, olderUnrelated]);

        // State has resultA and resultB removed; intermediateNode and tailNode remain
        expect(r.state.nodes).toHaveLength(2);
        expect(r.state.nodes[0].id).toBe("u-mid");
        expect(r.state.nodes[1].id).toBe("tail");

        // Nodes, nodeIdSet, and nodeIndexById agree with each other for EVERY node
        expect(r.state.nodeIdSet).toEqual(new Set(["u-mid", "tail"]));
        expect(r.state.nodeIndexById).toEqual(
            new Map([
                ["u-mid", 0],
                ["tail", 1],
            ])
        );
        for (let i = 0; i < r.state.nodes.length; i++) {
            const node = r.state.nodes[i];
            expect(r.state.nodeIdSet.has(node.id)).toBe(true);
            expect(r.state.nodeIndexById.get(node.id)).toBe(i);
        }

        // Both calls in older are rejoined
        expect(r.older).toHaveLength(3);
        const [joinedA, joinedB, unchanged] = r.older as ToolNode[];
        expect(joinedA.id).toBe("call-a");
        expect(joinedA.toolName).toBe("Bash");
        expect(joinedA.status).toBe("success");
        expect(joinedA.result).toEqual({ stdout: "result a" });

        expect(joinedB.id).toBe("call-b");
        expect(joinedB.toolName).toBe("Grep");
        expect(joinedB.status).toBe("failed");
        expect(joinedB.result).toEqual({ error: "error b" });

        expect(unchanged).toBe(olderUnrelated);
    });
});
