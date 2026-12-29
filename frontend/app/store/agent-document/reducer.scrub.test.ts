// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The scrub of orphaned in-progress nodes (`scrubOrphanedInProgress`, reached through the
 * `ScrubOrphanedInProgress`, `SessionEnd`, `HistoryLoaded` and `HistoryRestored` commands),
 * beyond reducer.test.ts: a running shell, several nodes scrubbed in one pass, what a
 * scrubbed node keeps, and the edges of an older page that is merged in front of other nodes.
 */

import { describe, expect, it } from "vitest";
import type { DocumentNode, ShellNode, ToolNode } from "../../agent-model/types";
import { parseHistoryLines } from "../../view/agent/parseHistoryLines";
import { update } from "./reducer";
import { AgentDocumentState, initialState, ReducerResult } from "./types";

const md = (id: string, content = id): DocumentNode => ({ type: "markdown", id, content, timestamp: 0 });

const thinking = (id: string, metadata: Record<string, unknown> = {}): DocumentNode => ({
    type: "markdown",
    id,
    content: `${id} content`,
    timestamp: 0,
    metadata: { thinking: true, ...metadata },
});

const tool = (id: string, over: Partial<ToolNode> = {}): ToolNode => ({
    type: "tool",
    id,
    tool: "Bash",
    params: { command: "echo hi" },
    status: "running",
    collapsed: false,
    summary: "🔧 Bash echo hi",
    ...over,
});

const question = (id: string, over: Partial<ToolNode> = {}): ToolNode =>
    tool(id, {
        status: "awaiting_answer",
        question: { type: "ask_user_question", tool_use_id: id, questions: [] },
        summary: "❓ Waiting for your answer",
        ...over,
    });

const shell = (id: string, over: Partial<ShellNode> = {}): ShellNode => ({
    type: "shell",
    id,
    cmd: "npm run dev",
    title: "dev server",
    cwd: "/work/app",
    status: "running",
    spawnedAt: 100,
    log: { chunks: [{ kind: "stdout", content: "ready", timestamp: 150 }], open: true },
    ...over,
});

const seed = (nodes: DocumentNode[]): AgentDocumentState => ({
    ...initialState(),
    nodes,
    nodeIdSet: new Set(nodes.map((n) => n.id)),
    nodeIndexById: new Map(nodes.map((n, i) => [n.id, i])),
});

const scrub = (nodes: DocumentNode[], at = 9999, scope?: "tools-only") =>
    update(seed(nodes), { type: "ScrubOrphanedInProgress", at, scope });

type Scrubbed = Extract<ReducerResult["events"][number], { type: "orphans-scrubbed" }>;

const scrubbedEvent = (events: ReducerResult["events"]): Scrubbed | undefined =>
    events.find((e): e is Scrubbed => e.type === "orphans-scrubbed");

describe("a running shell", () => {
    it("is stopped, with the time of the scrub and its log closed", () => {
        const r = scrub([shell("dev")], 4242);

        const s = r.state.nodes[0] as ShellNode;
        expect(s.status).toBe("stopped");
        expect(s.exitedAt).toBe(4242);
        expect(s.log.open).toBe(false);
    });

    it("keeps everything else about it, including what its log printed", () => {
        const r = scrub([shell("dev", { exitCode: undefined })]);

        expect(r.state.nodes[0]).toEqual({
            type: "shell",
            id: "dev",
            cmd: "npm run dev",
            title: "dev server",
            cwd: "/work/app",
            status: "stopped",
            exitCode: undefined,
            spawnedAt: 100,
            exitedAt: 9999,
            log: { chunks: [{ kind: "stdout", content: "ready", timestamp: 150 }], open: false },
        });
    });

    it("counts with the stopped tools, but is not reported as a resolved tool", () => {
        const r = scrub([shell("dev")]);

        expect(r.events).toEqual([
            { type: "orphans-scrubbed", markdownCanceled: 0, toolsCanceled: 1, resolvedToolNodes: [] },
        ]);
    });

    it("is counted next to a running tool, which is the only one reported", () => {
        const r = scrub([tool("t1"), shell("dev")]);

        expect(r.events).toEqual([
            {
                type: "orphans-scrubbed",
                markdownCanceled: 0,
                toolsCanceled: 2,
                resolvedToolNodes: [{ id: "t1", status: "canceled", toolName: "Bash" }],
            },
        ]);
    });

    it.each(["exited-ok", "exited-err", "stopped"] as const)("is left alone once it is %s", (status) => {
        const s0 = seed([shell("dev", { status, exitedAt: 120, log: { chunks: [], open: false } })]);

        const r = update(s0, { type: "ScrubOrphanedInProgress", at: 9999 });

        expect(r.state).toBe(s0);
        expect(r.events).toEqual([]);
    });

    it("is left running by a tools-only pass", () => {
        const s0 = seed([shell("dev")]);

        const r = update(s0, { type: "ScrubOrphanedInProgress", at: 9999, scope: "tools-only" });

        expect(r.state).toBe(s0);
    });

    it("is stopped when a session ends", () => {
        const r = update(seed([md("m1"), shell("dev")]), { type: "SessionEnd", at: 7000 });

        expect((r.state.nodes[1] as ShellNode).status).toBe("stopped");
        expect((r.state.nodes[1] as ShellNode).exitedAt).toBe(7000);
        expect(scrubbedEvent(r.events)).toMatchObject({ toolsCanceled: 1 });
    });

    it("is stopped when a snapshot with it running is restored", () => {
        const r = update(initialState(), { type: "HistoryRestored", fromSnapshot: true, nodes: [shell("dev")] });

        expect((r.state.nodes[0] as ShellNode).status).toBe("stopped");
    });

    it("is stopped in the middle of the document too", () => {
        const r = scrub([md("a"), shell("dev"), md("b")]);

        expect((r.state.nodes[1] as ShellNode).status).toBe("stopped");
        expect(r.state.nodes[0]).toEqual(md("a"));
        expect(r.state.nodes[2]).toEqual(md("b"));
    });
});

describe("several nodes scrubbed in one pass", () => {
    it("cancels every running tool, not only the last, and reports them in order", () => {
        const r = scrub([tool("t1"), md("m"), tool("t2")]);

        expect((r.state.nodes[0] as ToolNode).status).toBe("canceled");
        expect((r.state.nodes[2] as ToolNode).status).toBe("canceled");
        expect(scrubbedEvent(r.events)).toEqual({
            type: "orphans-scrubbed",
            markdownCanceled: 0,
            toolsCanceled: 2,
            resolvedToolNodes: [
                { id: "t1", status: "canceled", toolName: "Bash" },
                { id: "t2", status: "canceled", toolName: "Bash" },
            ],
        });
    });

    it("cancels only the running tools it is given, when it is given some", () => {
        const s0 = seed([tool("t1"), tool("t2"), tool("t3")]);
        const r = update(s0, { type: "ScrubOrphanedInProgress", at: 9999, scope: "tools-only", only: ["t2", "gone"] });
        expect(r.state.nodes.map((n) => (n as ToolNode).status)).toEqual(["running", "canceled", "running"]);
        expect(r.events).toEqual([expect.objectContaining({ type: "orphans-scrubbed", toolsCanceled: 1 })]);
    });

    it("keeps a canceled tool canceled when an answered question is resolved after it", () => {
        const r = scrub([tool("t1"), question("q1"), md("after")]);

        expect((r.state.nodes[0] as ToolNode).status).toBe("canceled");
        expect((r.state.nodes[1] as ToolNode).status).toBe("success");
    });

    it("keeps a resolved question when a shell is stopped after it", () => {
        const r = scrub([question("q1"), shell("dev"), md("after")]);

        expect((r.state.nodes[0] as ToolNode).status).toBe("success");
        expect((r.state.nodes[1] as ShellNode).status).toBe("stopped");
    });

    it("does everything at once: a tool, a question, a shell and the thinking tail", () => {
        const r = scrub([tool("t1"), question("q1"), shell("dev"), md("m"), thinking("tail")], 5);

        expect(r.state.nodes.map((n) => (n as { status?: string }).status)).toEqual([
            "canceled",
            "success",
            "stopped",
            undefined,
            undefined,
        ]);
        expect((r.state.nodes[4] as { metadata: Record<string, unknown> }).metadata).toEqual({
            thinking: false,
            canceled: true,
            canceledAt: 5,
        });
        expect(scrubbedEvent(r.events)).toEqual({
            type: "orphans-scrubbed",
            markdownCanceled: 1,
            toolsCanceled: 3,
            resolvedToolNodes: [
                { id: "t1", status: "canceled", toolName: "Bash" },
                { id: "q1", status: "success", toolName: "Bash" },
            ],
        });
    });

    it("leaves the nodes it did not change as they were", () => {
        const keep = md("keep");
        const done = tool("done", { status: "success" });
        const r = scrub([keep, tool("t1"), done]);

        expect(r.state.nodes[0]).toBe(keep);
        expect(r.state.nodes[2]).toBe(done);
    });

    it("leaves the document it was given as it was", () => {
        const before = seed([tool("t1"), shell("dev"), thinking("th")]);
        const nodes = before.nodes.slice();

        const r = update(before, { type: "ScrubOrphanedInProgress", at: 9999 });

        expect(r.state.nodes).not.toBe(before.nodes);
        expect(before.nodes).toEqual(nodes);
        expect(before.nodes.every((n, i) => n === nodes[i])).toBe(true);
    });
});

describe("what a scrubbed node keeps", () => {
    it("a thinking tail keeps its content and its other metadata", () => {
        const r = scrub([md("m"), thinking("t", { model: "opus", seconds: 12 })], 321);

        expect(r.state.nodes[1]).toEqual({
            type: "markdown",
            id: "t",
            content: "t content",
            timestamp: 0,
            metadata: { thinking: false, canceled: true, canceledAt: 321, model: "opus", seconds: 12 },
        });
    });

    it("a running tool with no log is left with none", () => {
        const r = scrub([tool("t1")]);

        const t = r.state.nodes[0] as ToolNode;
        expect(t.status).toBe("canceled");
        expect(t.log).toBeUndefined();
    });

    it("a running tool keeps the chunks its log had, closed", () => {
        const withLog: ToolNode = {
            ...tool("t1"),
            log: { chunks: [{ kind: "stdout", content: "half", timestamp: 1 }], open: true },
        };

        const r = scrub([withLog]);

        expect((r.state.nodes[0] as ToolNode).log).toEqual({
            chunks: [{ kind: "stdout", content: "half", timestamp: 1 }],
            open: false,
        });
    });

    it("a resolved question keeps everything but its status, question and summary", () => {
        const r = scrub([question("q1", { params: { command: "ask" } }), md("after")]);

        expect(r.state.nodes[0]).toEqual({
            type: "tool",
            id: "q1",
            tool: "Bash",
            params: { command: "ask" },
            status: "success",
            collapsed: false,
            question: undefined,
            summary: "❓ Question answered",
        });
    });

    it("a tool is reported by its toolName when it has one, else by its tool", () => {
        const r = scrub([
            tool("named", { tool: "Other", toolName: "Bash" }),
            tool("plain", { tool: "Read" }),
            question("q-named", { tool: "Other", toolName: "AskUserQuestion" }),
            question("q-plain", { tool: "Other" }),
            md("after"),
        ]);

        expect(scrubbedEvent(r.events)?.resolvedToolNodes).toEqual([
            { id: "named", status: "canceled", toolName: "Bash" },
            { id: "plain", status: "canceled", toolName: "Read" },
            { id: "q-named", status: "success", toolName: "AskUserQuestion" },
            { id: "q-plain", status: "success", toolName: "Other" },
        ]);
    });

    it("an empty document has nothing to scrub", () => {
        const s0 = seed([]);

        const r = update(s0, { type: "ScrubOrphanedInProgress", at: 1 });

        expect(r.state).toBe(s0);
        expect(r.events).toEqual([]);
    });

    it("a thinking node that is not the tail keeps thinking, whatever follows it", () => {
        const s0 = seed([thinking("t"), shell("done", { status: "exited-ok" })]);

        const r = update(s0, { type: "ScrubOrphanedInProgress", at: 1 });

        expect(r.state).toBe(s0);
    });

    it("a lone thinking node is its own tail", () => {
        const r = scrub([thinking("t")], 8);

        expect((r.state.nodes[0] as { metadata: Record<string, unknown> }).metadata).toMatchObject({
            thinking: false,
            canceled: true,
            canceledAt: 8,
        });
    });

    it("a tail question that is the only node is left answerable", () => {
        const s0 = seed([question("q1")]);

        const r = update(s0, { type: "ScrubOrphanedInProgress", at: 1 });

        expect(r.state).toBe(s0);
    });
});

describe("an older page merged in front of nodes already in the document", () => {
    // useHistoryPagination.loadOlder: the page's last node is not the document's tail.
    const olderPage = (existing: DocumentNode[], page: DocumentNode[]) =>
        update(seed(existing), { type: "HistoryLoaded", nodes: page });

    it("leaves a single thinking node alone when one node is already there", () => {
        const r = olderPage([md("live")], [thinking("old-think")]);

        expect((r.state.nodes[0] as { metadata: Record<string, unknown> }).metadata).toEqual({ thinking: true });
        expect(scrubbedEvent(r.events)).toBeUndefined();
    });

    it("leaves a thinking node at the start of the page alone", () => {
        const r = olderPage([md("live")], [thinking("old-think"), md("old-text")]);

        expect((r.state.nodes[0] as { metadata: Record<string, unknown> }).metadata).toEqual({ thinking: true });
        expect(scrubbedEvent(r.events)).toBeUndefined();
    });

    it("resolves a question that ends the page: the conversation continued past it", () => {
        const r = olderPage([md("live")], [question("old-q")]);

        const q = r.state.nodes[0] as ToolNode;
        expect(q.status).toBe("success");
        expect(q.question).toBeUndefined();
        expect(scrubbedEvent(r.events)).toEqual({
            type: "orphans-scrubbed",
            markdownCanceled: 0,
            toolsCanceled: 1,
            resolvedToolNodes: [{ id: "old-q", status: "success", toolName: "Bash" }],
        });
    });

    it("resolves a question at the start of the page", () => {
        const r = olderPage([md("live")], [question("old-q"), md("old-text")]);

        expect((r.state.nodes[0] as ToolNode).status).toBe("success");
    });

    it("still stops a running shell in the page", () => {
        const r = olderPage([md("live")], [shell("old-dev")]);

        expect((r.state.nodes[0] as ShellNode).status).toBe("stopped");
    });

    it("scrubs a thinking tail when the document was empty: the page is the whole document", () => {
        const r = update(initialState(), { type: "HistoryLoaded", nodes: [md("a"), thinking("t")] });

        expect((r.state.nodes[1] as { metadata: Record<string, unknown> }).metadata).toMatchObject({
            thinking: false,
            canceled: true,
        });
    });

    it("scrubs the tail of a restored snapshot even when live nodes are already there", () => {
        const r = update(seed([md("live")]), {
            type: "HistoryRestored",
            fromSnapshot: true,
            nodes: [md("a"), thinking("snap-think")],
        });

        const t = r.state.nodes.find((n) => n.id === "snap-think") as { metadata: Record<string, unknown> };
        expect(t.metadata).toMatchObject({ thinking: false, canceled: true });
    });

    it("leaves a question that ends a restored snapshot answerable", () => {
        const r = update(seed([md("live")]), {
            type: "HistoryRestored",
            fromSnapshot: true,
            nodes: [md("a"), question("q1")],
        });

        const q = r.state.nodes.find((n) => n.id === "q1") as ToolNode;
        expect(q.status).toBe("awaiting_answer");
    });
});

describe("a session that ends with a scrub", () => {
    it("SessionEnd scrubs the tail question's neighbours but leaves the tail question", () => {
        const r = update(seed([tool("t1"), question("q-tail")]), { type: "SessionEnd", at: 9 });

        expect((r.state.nodes[0] as ToolNode).status).toBe("canceled");
        expect((r.state.nodes[1] as ToolNode).status).toBe("awaiting_answer");
    });

    it("SessionEnd, unlike a tools-only pass, also cancels the thinking tail", () => {
        const r = update(seed([thinking("t")]), { type: "SessionEnd", at: 9 });

        expect((r.state.nodes[0] as { metadata: Record<string, unknown> }).metadata).toMatchObject({ canceled: true });
    });
});

describe("an open question that messages and notes came after", () => {
    const later = [
        { type: "user_message", id: "u", message: "from another agent", timestamp: 1 },
        { type: "system_note", id: "n", text: "AgentMux was upgraded" },
        { type: "jekt_message", id: "j", from: "a", to: "b", message: "hi" },
    ] as unknown as DocumentNode[];

    it("stays open at a reload: none of them is the agent going on", () => {
        const r = update(seed([]), { type: "HistoryRestored", fromSnapshot: true, nodes: [question("q1"), ...later] });

        expect((r.state.nodes[0] as ToolNode).status).toBe("awaiting_answer");
    });

    it("is answered once the agent's own words follow", () => {
        const r = update(seed([]), { type: "HistoryRestored", fromSnapshot: true, nodes: [question("q1"), ...later, md("reply")] });

        expect((r.state.nodes[0] as ToolNode).status).toBe("success");
    });
});

describe("an open question that other tool rows came after", () => {
    // Calls made with the question in one message, or a subagent's, go on while it waits.
    const others = [tool("t-beside", { status: "success" }), tool("t-running"), shell("dev", { status: "exited-ok" })];
    const agentMuxLines = [md("stderr-1-abcd"), md("interrupted-5"), md("system_notification_7_abc123")];

    const expectOpen = (r: ReducerResult, id = "q1") => {
        const q = r.state.nodes.find((n) => n.id === id) as ToolNode;
        expect(q.status).toBe("awaiting_answer");
        expect(q.question).toBeDefined();
    };

    it("stays open at a tab switch or a reload", () => {
        expectOpen(update(seed([]), { type: "HistoryRestored", fromSnapshot: true, nodes: [question("q1"), ...others] }));
        expectOpen(update(seed([]), { type: "HistoryLoaded", nodes: [question("q1"), ...others] }));
    });

    it("stays open when it is on an older page and only tool rows are below it", () => {
        expectOpen(update(seed(others), { type: "HistoryLoaded", nodes: [question("q1")] }));
    });

    it("stays open when AgentMux's own lines came after it", () => {
        expectOpen(scrub([question("q1"), ...others, ...agentMuxLines]));
    });

    it("is answered once the agent's text or thinking follows the tool rows", () => {
        for (const own of [md("reply"), thinking("thought")]) {
            const r = scrub([question("q1"), ...others, own]);
            expect((r.state.nodes[0] as ToolNode).status).toBe("success");
        }
    });

    it("is answered by its own result, whatever stands after it", () => {
        const q = question("q1", { params: { questions: [] } });
        const result = tool("q1", { status: "success", params: {}, tool: "Other", toolName: "Unknown" });
        const r = update(seed([...others, result]), { type: "HistoryLoaded", nodes: [q] });

        expect(r.state.nodes.find((n) => n.id === "q1")).toMatchObject({ status: "success" });
    });
});

describe("an answered question whose agent then only called tools, read back after a reload", () => {
    const note = (text: string): DocumentNode => ({ type: "system_note", id: "n1", text });
    const own = (message: string, system?: true): DocumentNode => ({
        type: "user_message",
        id: "u1",
        message,
        ...(system ? { system } : {}),
    });
    const statusOf = (nodes: DocumentNode[]) => {
        const r = update(seed([]), { type: "HistoryLoaded", nodes });
        return (r.state.nodes.find((n) => n.id === "q1") as ToolNode).status;
    };
    const call = tool("t-next", { status: "success" });

    it("is answered when a call follows the note that carried the answer", () => {
        for (const text of [
            "The person picked from the options you offered: Env: Staging",
            "The person answered your question: Env: Other: mine",
            "Nobody answered your question in 30s, so a default was used: Env: Staging",
            "The user declined to answer this question.",
        ]) {
            expect(statusOf([question("q1"), note(text), call]), text).toBe("success");
        }
        expect(statusOf([question("q1"), own("[AgentMux] The person picked from the options you offered: a", true), call])).toBe("success");
    });

    it("stays open with no call after the note, or with calls after words that are not that note", () => {
        const answer = "The person picked from the options you offered: a";
        expect(statusOf([question("q1"), call, note(answer)])).toBe("awaiting_answer");
        expect(statusOf([question("q1"), note("AgentMux was upgraded."), call])).toBe("awaiting_answer");
        expect(statusOf([question("q1"), own(`[AgentMux] ${answer}`), call])).toBe("awaiting_answer");
    });

    it("is answered from the stream's own lines, by its result or by the note", () => {
        const use = (id: string, name: string, input: unknown) =>
            JSON.stringify({ type: "assistant", message: { role: "assistant", content: [{ type: "tool_use", id, name, input }] } });
        const user = (content: unknown) => JSON.stringify({ type: "user", message: { role: "user", content } });
        const result = (id: string) => user([{ type: "tool_result", tool_use_id: id, content: "ok" }]);
        const ask = use("q1", "AskUserQuestion", { questions: [{ question: "Env?", header: "Env", options: [] }] });
        const calls = [use("t1", "Bash", { command: "ls" }), result("t1")];
        const replay = (lines: string[]) => statusOf(parseHistoryLines(lines, "claude-stream-json").nodes);

        expect(replay([ask, ...calls])).toBe("awaiting_answer");
        expect(replay([ask, result("q1"), ...calls])).toBe("success");
        expect(replay([ask, user("[AgentMux] The person picked from the options you offered: Env: a"), ...calls])).toBe("success");
        // srv's redelivery, worded as it builds it: the answer on lines of its own, and the decline.
        const again = "[AgentMux] Your earlier question was answered, but the turn had already ended, so the answer is delivered here as a follow-up. Resume the task you were working on using this answer — do not wait for further input:\n\n• Env?: a";
        const declined = '[AgentMux] Your earlier question was declined, but the turn had already ended, so this is delivered here as a follow-up. Resume the task you were working on without this input — do not wait for further input. The user\'s response was: "The user declined to answer this question."';
        expect(replay([ask, user(again), ...calls])).toBe("success");
        expect(replay([ask, user(declined), ...calls])).toBe("success");
    });
});

describe("a result that lands after the pane was mounted again mid-call", () => {
    it("keeps the call's command: the new pane's parser never saw the call, so its row has none", () => {
        const restored = update(seed([]), { type: "HistoryRestored", fromSnapshot: true, nodes: [tool("t1")] });

        const done = tool("t1", { status: "success", params: {}, summary: "🔧 Bash", tool: "Other", toolName: "Unknown" });
        const r = update(restored.state, { type: "StreamFlush", newNodes: [], updatedNodes: [done] });

        const row = r.state.nodes[0] as ToolNode;
        expect(row).toMatchObject({ status: "success", params: { command: "echo hi" }, summary: "🔧 Bash echo hi" });
    });
});
