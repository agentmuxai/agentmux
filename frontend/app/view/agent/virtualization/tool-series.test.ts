// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// A series of Browser calls as one line: what folds, what ends a series, and what the line carries.

import { describe, expect, it } from "vitest";
import type { DocumentNode, HiddenRunNode, ToolNode } from "../../../agent-model/types";
import { foldToolSeries, stepStateText } from "./tool-series";

const BROWSER = "mcp__agentmux__Browser";

const call = (id: string, params: Record<string, unknown> = { action: "snapshot" }, over: Partial<ToolNode> = {}): DocumentNode =>
    ({
        type: "tool",
        id,
        tool: "Other",
        toolName: BROWSER,
        params,
        status: "success",
        collapsed: true,
        summary: "",
        ...over,
    }) as DocumentNode;

const other = (id: string): DocumentNode =>
    ({ type: "tool", id, tool: "Bash", toolName: "Bash", params: { command: "ls" }, status: "success", collapsed: true, summary: "" }) as DocumentNode;
/** Any tool row: the repeated-call tests are about what two rows read on the line, not which tool they are. */
const tool = (id: string, toolName: string, params: Record<string, unknown> = {}, over: Partial<ToolNode> = {}): DocumentNode =>
    ({ type: "tool", id, tool: "Other", toolName, params, status: "success", collapsed: true, summary: "", ...over }) as DocumentNode;
/** The operator's example: an MCP call whose header reads "agentmux · Tasks enqueue". */
const tasks = (id: string, action = "enqueue", over: Partial<ToolNode> = {}): DocumentNode =>
    tool(id, "mcp__agentmux__Tasks", { action }, over);
const text = (id: string): DocumentNode => ({ type: "markdown", id, content: "hello" }) as DocumentNode;
const thought = (id: string): DocumentNode => ({ type: "markdown", id, content: "hmm", metadata: { thinking: true } }) as DocumentNode;

const NONE: ReadonlySet<string> = new Set();
const runs = (nodes: DocumentNode[]): HiddenRunNode[] => nodes.filter((n): n is HiddenRunNode => n.type === "hidden_run");
const ids = (nodes: DocumentNode[]): string[] => nodes.map((n) => n.id);

describe("foldToolSeries: grouping", () => {
    it("folds two or more consecutive Browser calls into one line", () => {
        const out = foldToolSeries([call("a"), call("b"), call("c")], NONE);
        expect(ids(out)).toEqual(["hidden-run:a"]);
        const run = runs(out)[0];
        expect(run.hiddenIds).toEqual(["a", "b", "c"]);
        expect(run.series?.steps.map((s) => s.id)).toEqual(["a", "b", "c"]);
        expect(run.counts).toEqual([{ kind: "tool", count: 3 }]);
    });

    it("leaves a single Browser call as an ordinary row", () => {
        const nodes = [text("t"), call("a"), text("u")];
        expect(foldToolSeries(nodes, NONE)).toBe(nodes);
    });

    it("returns the same array when nothing folds", () => {
        const nodes = [text("t"), other("x")];
        expect(foldToolSeries(nodes, NONE)).toBe(nodes);
    });

    it("ends the series at another tool", () => {
        const out = foldToolSeries([call("a"), call("b"), other("x"), call("c"), call("d")], NONE);
        expect(ids(out)).toEqual(["hidden-run:a", "x", "hidden-run:c"]);
    });

    it("ends the series at text, and a lone call after it stays a row", () => {
        const out = foldToolSeries([call("a"), call("b"), text("t"), call("c")], NONE);
        expect(ids(out)).toEqual(["hidden-run:a", "t", "c"]);
    });

    it("keeps a lone call before a break as a row", () => {
        const out = foldToolSeries([call("a"), other("x"), call("b"), call("c")], NONE);
        expect(ids(out)).toEqual(["a", "x", "hidden-run:b"]);
    });

    it("folds a thinking block between calls into the series, but not one after the last call", () => {
        const out = foldToolSeries([call("a"), thought("t1"), call("b"), thought("t2"), text("m")], NONE);
        expect(ids(out)).toEqual(["hidden-run:a", "t2", "m"]);
        const run = runs(out)[0];
        expect(run.hiddenIds).toEqual(["a", "t1", "b"]);
        expect(run.counts).toEqual([
            { kind: "tool", count: 2 },
            { kind: "thinking", count: 1 },
        ]);
    });

    it("keeps calls on different panes apart, and a call without a pane joins the pane in use", () => {
        const a = call("a", { action: "click", pane: "p1" });
        const b = call("b", { action: "click" });
        const c = call("c", { action: "click", pane: "p2" });
        const d = call("d", { action: "click", pane: "p2" });
        expect(ids(foldToolSeries([a, b, c, d], NONE))).toEqual(["hidden-run:a", "hidden-run:c"]);
        expect(ids(foldToolSeries([b, a, c], NONE))).toEqual(["hidden-run:b", "c"]);
    });

    it("takes the run's id from its first call, so it stays when calls are appended", () => {
        const first = foldToolSeries([call("a"), call("b")], NONE);
        const later = foldToolSeries([call("a"), call("b"), call("c")], NONE);
        expect(runs(first)[0].id).toBe(runs(later)[0].id);
    });

    it("does not fold other tools into a Browser series", () => {
        // Two calls that read differently stay separate rows; two that read the same fold as a repeat (below).
        expect(ids(foldToolSeries([other("x"), tool("y", "Bash", { command: "pwd" })], NONE))).toEqual(["x", "y"]);
    });
});

describe("foldToolSeries: repeated calls", () => {
    it("folds two or more consecutive calls that read the same into one line with their count", () => {
        const out = foldToolSeries([tasks("a"), tasks("b"), tasks("c")], NONE);
        expect(ids(out)).toEqual(["hidden-run:a"]);
        const run = runs(out)[0];
        expect(run.hiddenIds).toEqual(["a", "b", "c"]);
        expect(run.counts).toEqual([{ kind: "tool", count: 3 }]);
        expect(run.failed).toBe(0);
        expect(run.series?.site).toBeNull();
        // The line takes the repeated call's own header, and its steps differ only in which row and how it ended.
        expect(run.series?.header).toMatchObject({ label: "agentmux · Tasks", detail: "enqueue", range: null });
        expect(run.series?.steps.map((s) => s.id)).toEqual(["a", "b", "c"]);
        expect(run.series?.steps.map((s) => s.label)).toEqual(["", "", ""]);
    });

    it("folds any tool's identical rows, not only a family's MCP calls", () => {
        expect(ids(foldToolSeries([other("x"), other("y")], NONE))).toEqual(["hidden-run:x"]);
    });

    it("keeps a lone call an ordinary row", () => {
        const nodes = [text("t"), tasks("a"), text("u")];
        expect(foldToolSeries(nodes, NONE)).toBe(nodes);
    });

    it("ends the group at a call that reads differently", () => {
        expect(ids(foldToolSeries([tasks("a"), tasks("b"), tasks("c", "update")], NONE))).toEqual(["hidden-run:a", "c"]);
    });

    it("ends the group at another row, and a matching call after it starts a new one", () => {
        const out = foldToolSeries([tasks("a"), tasks("b"), text("t"), tasks("c"), tasks("d")], NONE);
        expect(ids(out)).toEqual(["hidden-run:a", "t", "hidden-run:c"]);
    });

    it("does not fold a call the provider gated: its decision panel stays on its own row", () => {
        const nodes = [tasks("a"), tasks("b", "enqueue", { status: "pending_approval" }), tasks("c")];
        expect(foldToolSeries(nodes, NONE)).toBe(nodes);
    });

    it("does not fold an answered question, which renders as the person's message", () => {
        const nodes = [tool("q1", "AskUserQuestion", {}), tool("q2", "AskUserQuestion", {})];
        expect(foldToolSeries(nodes, NONE)).toBe(nodes);
    });

    it("counts failed calls on the line's attention, even when a later one succeeded", () => {
        const run = runs(foldToolSeries([tasks("a", "enqueue", { status: "failed" }), tasks("b"), tasks("c")], NONE))[0];
        expect(run.failed).toBe(1);
        expect(run.series?.attention).toBe("failed");
        expect(run.series?.steps.map((s) => s.status)).toEqual(["failed", "success", "success"]);
    });

    it("keeps a running step's state, so the line can say the group is running", () => {
        const run = runs(foldToolSeries([tasks("a"), tasks("b", "enqueue", { status: "running" })], NONE))[0];
        expect(run.series?.steps.at(-1)?.status).toBe("running");
    });

    it("prefers a Browser series for Browser calls on one pane, and folds identical calls on different panes as a repeat", () => {
        const samePane = foldToolSeries([call("a", { action: "snapshot", pane: "p1" }), call("b", { action: "snapshot", pane: "p1" })], NONE);
        expect(runs(samePane)[0].series?.header).toBeUndefined();
        const otherPanes = foldToolSeries([call("a", { action: "snapshot", pane: "p1" }), call("b", { action: "snapshot", pane: "p2" })], NONE);
        expect(runs(otherPanes)[0].series?.header).toMatchObject({ detail: "snapshot" });
    });

    it("keeps the group's id from its first call as rows are appended, and a new line when a row's state changes", () => {
        const a = tasks("a");
        const b = tasks("b");
        const one = foldToolSeries([a, b], NONE)[0];
        expect(foldToolSeries([a, b], NONE)[0]).toBe(one);
        expect(foldToolSeries([a, b, tasks("c")], NONE)[0]).not.toBe(one);
        expect(runs(foldToolSeries([a, b, tasks("c")], NONE))[0].id).toBe(runs([one])[0].id);
    });

    it("opens when its own id is pinned, its rows following it", () => {
        const nodes = [tasks("a"), tasks("b"), text("t")];
        expect(runs(foldToolSeries(nodes, NONE))[0].open).toBe(false);
        const out = foldToolSeries(nodes, new Set(["hidden-run:a"]));
        expect(runs(out)[0].open).toBe(true);
        expect(ids(out)).toEqual(["hidden-run:a", "a", "b", "t"]);
    });

    it("stays open when one of its calls is pinned, so a pinned row does not disappear into the group", () => {
        // The person opened row a; an identical call b arrives right after it (a retry of the same command).
        const nodes = [tasks("a"), tasks("b"), text("t")];
        expect(runs(foldToolSeries(nodes, NONE))[0].open).toBe(false);
        const out = foldToolSeries(nodes, new Set(["a"]));
        expect(runs(out)[0].open).toBe(true);
        expect(ids(out)).toEqual(["hidden-run:a", "a", "b", "t"]);
        // The second call being the pinned one opens it too: its output is what the person is reading.
        expect(runs(foldToolSeries(nodes, new Set(["b"])))[0].open).toBe(true);
    });
});

describe("foldToolSeries: the line", () => {
    it("names the site from the latest call that has a URL", () => {
        const out = foldToolSeries(
            [
                call("a", { action: "open", url: "https://github.com/login" }),
                call("b"),
                call("c", { action: "navigate", url: "https://docs.github.com/x" }),
            ],
            NONE
        );
        expect(runs(out)[0].series?.site).toBe("docs.github.com");
        expect(runs(foldToolSeries([call("a"), call("b")], NONE))[0].series?.site).toBeNull();
    });

    it("follows the latest call as the series runs", () => {
        const before = foldToolSeries([call("a"), call("b", { action: "click", ref: "e5" }, { status: "running" })], NONE);
        const last = (r: DocumentNode[]) => runs(r)[0].series!.steps.at(-1)!;
        expect(last(before)).toMatchObject({ id: "b", label: "click · e5", status: "running", waiting: false });
        expect(stepStateText(last(before))).toBe("running…");

        const done = foldToolSeries([call("a"), call("b", { action: "click", ref: "e5" }), call("c", { action: "wait" })], NONE);
        expect(runs(done)[0].id).toBe(runs(before)[0].id);
        expect(last(done).id).toBe("c");
        expect(runs(done)[0].series!.steps).toHaveLength(3);
    });

    it("surfaces a failed step on the line, even when a later step succeeded", () => {
        const run = runs(foldToolSeries([call("a", {}, { status: "failed" }), call("b"), call("c")], NONE))[0];
        expect(run.series?.attention).toBe("failed");
        expect(run.failed).toBe(1);
    });

    it("surfaces a call waiting on the person, ahead of a failure", () => {
        const waiting = call("b", { action: "click", ref: "e1" }, {
            result: { content: "Waiting for the person: Click Send (request r-1, pane p1)." },
        } as Partial<ToolNode>);
        const run = runs(foldToolSeries([call("a", {}, { status: "failed" }), waiting, text("t")], NONE))[0];
        expect(run.series?.attention).toBe("waiting");
        const last = run.series!.steps.at(-1)!;
        expect(last.waiting).toBe(true);
        expect(stepStateText(last)).toBe("waiting for you");
    });

    it("reads a waiting answer given as a list of text blocks", () => {
        const waiting = call("b", {}, { result: { content: [{ type: "text", text: "Waiting for the person: x" }] } } as Partial<ToolNode>);
        expect(runs(foldToolSeries([call("a"), waiting], NONE))[0].series?.attention).toBe("waiting");
    });

    it("lets an old waiting answer go once the agent has moved on", () => {
        const waiting = call("b", {}, { result: { content: "Waiting for the person: x" } } as Partial<ToolNode>);
        const user = { type: "user_message", id: "u", content: "ok" } as unknown as DocumentNode;
        for (const after of [other("x"), user]) {
            const out = foldToolSeries([call("a"), waiting, after], NONE);
            expect(runs(out)[0].series?.attention).toBeNull();
        }
    });

    it("shows a gated call as waiting and opens the run so its decision panel is on screen", () => {
        const out = foldToolSeries([call("a"), call("b", { action: "click" }, { status: "pending_approval" }), text("t")], NONE);
        const run = runs(out)[0];
        expect(run.series?.attention).toBe("waiting");
        expect(run.open).toBe(true);
        expect(ids(out)).toEqual(["hidden-run:a", "a", "b", "t"]);
    });
});

describe("foldToolSeries: opening", () => {
    it("is closed until the run's own id is pinned, then follows the line with its rows", () => {
        const nodes = [call("a"), call("b"), text("t")];
        expect(runs(foldToolSeries(nodes, NONE))[0].open).toBe(false);
        const out = foldToolSeries(nodes, new Set(["hidden-run:a"]));
        expect(runs(out)[0].open).toBe(true);
        expect(ids(out)).toEqual(["hidden-run:a", "a", "b", "t"]);
    });

    it("keeps the line's identity while the rows are unchanged, and makes a new one when one changes", () => {
        const a = call("a");
        const b = call("b", {}, { status: "running" });
        const one = foldToolSeries([a, b], NONE)[0];
        expect(foldToolSeries([a, b], NONE)[0]).toBe(one);
        const done = call("b", {}, { status: "success" });
        expect(foldToolSeries([a, done], NONE)[0]).not.toBe(one);
    });

    it("opens a Browser series when one of its calls is pinned, its rows following it", () => {
        const out = foldToolSeries([call("a"), call("b"), text("t")], new Set(["a"]));
        expect(runs(out)[0].open).toBe(true);
        expect(ids(out)).toEqual(["hidden-run:a", "a", "b", "t"]);
    });
});

describe("foldToolSeries: an open hidden run", () => {
    const hidden = (id: string, rows: DocumentNode[]): HiddenRunNode =>
        ({ type: "hidden_run", id, counts: [], failed: 0, open: true, hiddenIds: rows.map((r) => r.id) }) as HiddenRunNode;

    it("keeps the rows it shows again as they are, so ids stay unique and a revealed row stays a row", () => {
        const rows = [call("a"), call("b")];
        const nodes = [hidden("hidden-run:a", rows), ...rows, call("c"), call("d")];
        const out = foldToolSeries(nodes, NONE);
        expect(ids(out)).toEqual(["hidden-run:a", "a", "b", "hidden-run:c"]);
        expect(new Set(ids(out)).size).toBe(ids(out).length);
    });

    it("leaves a document with only an open hidden run as it is", () => {
        const rows = [other("x"), call("a")];
        const nodes = [hidden("hidden-run:x", rows), ...rows];
        expect(foldToolSeries(nodes, NONE)).toBe(nodes);
    });
});
