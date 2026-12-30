// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** What looking back for a call costs: which lines are read, and which of them are parsed. */

import { describe, expect, it, vi } from "vitest";
import { parseHistoryLines } from "../parseHistoryLines";
import { findEarlierCalls, isUnnamedRow } from "./call-lookback";

const call = (id: string, over: Record<string, unknown> = {}) =>
    JSON.stringify({ type: "assistant", message: { role: "assistant", content: [{ type: "tool_use", id, name: "Read", input: { file_path: "/a.ts" } }] }, ...over });
const filler = (n: number, over: Record<string, unknown> = {}) =>
    Array.from({ length: n }, (_, i) => JSON.stringify({ type: "user", message: { content: `m${i}` }, ...over }));

const over = (lines: string[]) => {
    const read = vi.fn(async (before: number, max: number) => {
        const from = Math.max(0, before - max);
        return { lines: lines.slice(from, before), from };
    });
    const parse = vi.fn((some: string[]) => parseHistoryLines(some, "claude-stream-json").nodes);
    return { read, parse, find: (ids: string[]) => findEarlierCalls(ids, lines.length, read, parse) };
};

describe("findEarlierCalls", () => {
    it("reads 200 lines and parses one when the call is just above", async () => {
        const t = over([...filler(500), call("t1")]);

        expect((await t.find(["t1"])).map((n) => n.toolName)).toEqual(["Read"]);
        expect(t.read.mock.calls).toEqual([[501, 200]]);
        expect(t.parse.mock.calls).toEqual([[[call("t1")]]]);
    });

    it("parses only its own line for a call 5,000 lines up", async () => {
        const t = over([call("t1"), ...filler(5000)]);

        expect((await t.find(["t1"])).map((n) => n.id)).toEqual(["t1"]);
        expect(t.parse.mock.calls).toEqual([[[call("t1")]]]);
    });

    it("parses none of a subagent's lines, which name only its parent call", async () => {
        const t = over([call("task"), ...filler(400, { parent_tool_use_id: "task" })]);

        expect((await t.find(["task"])).map((n) => n.id)).toEqual(["task"]);
        expect(t.parse.mock.calls).toEqual([[[call("task")]]]);
    });

    it("looks no further than 10,000 lines, and parses nothing on the way", async () => {
        const t = over([call("t1"), ...filler(10_500)]);

        expect(await t.find(["t1"])).toEqual([]);
        expect(t.read.mock.calls.reduce((n, [, max]) => n + max, 0)).toBe(10_000);
        expect(t.parse).not.toHaveBeenCalled();
    });

    it("looks for a built id in the first read only, parsed whole", async () => {
        const t = over(filler(500));

        expect(await t.find(["agy-c-3"])).toEqual([]);
        expect(t.read.mock.calls).toEqual([[500, 200]]);
        expect(t.parse.mock.calls[0][0]).toHaveLength(200);
    });
});

describe("isUnnamedRow", () => {
    it("knows a nameless row of every translator", () => {
        const gemini = parseHistoryLines([JSON.stringify({ type: "tool_result", tool_id: "x", status: "success", output: "o" })], "gemini-json").nodes;
        const claude = parseHistoryLines(
            [JSON.stringify({ type: "user", message: { role: "user", content: [{ type: "tool_result", tool_use_id: "y", content: "ok" }] } })],
            "claude-stream-json"
        ).nodes;

        expect([...gemini, ...claude].map(isUnnamedRow)).toEqual([true, true]);
    });
});
