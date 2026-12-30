// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** Codex numbers its items from item_0 again in each turn, so a turn's command row needs the turn in its id. */

import { describe, expect, it } from "vitest";

import { parseHistoryLines } from "../parseHistoryLines";

/** One turn as srv stores it: each item line carries the key srv gave the turn. */
const turn = (key: string, command: string, output: string): string[] => {
    const item = { id: "item_0", type: "command_execution", command };
    return [
        JSON.stringify({ type: "turn.started" }),
        JSON.stringify({ agentmux_turn: key, type: "item.started", item: { ...item, status: "in_progress" } }),
        JSON.stringify({
            agentmux_turn: key,
            type: "item.completed",
            item: { ...item, aggregated_output: output, exit_code: 0, status: "completed" },
        }),
        JSON.stringify({ type: "turn.completed" }),
    ];
};

const tools = (lines: string[]) => parseHistoryLines(lines, "codex-json").nodes.filter((n) => n.type === "tool") as any[];

describe("Codex tool rows across turns", () => {
    const first = turn("aaaa", "ls", "one.txt");
    const second = turn("bbbb", "pwd", "/work");

    it("keeps both turns' commands, though each is item_0", () => {
        const rows = tools([...first, ...second]);
        expect(rows.map((r) => r.params.command)).toEqual(["ls", "pwd"]);
        expect(new Set(rows.map((r) => r.id)).size).toBe(2);
    });

    it("gives one stored line the id the whole transcript gave it, as reading a result back does", () => {
        const whole = tools([...first, ...second]).map((r) => r.id);
        expect(tools([second[2]!]).map((r) => r.id)).toEqual([whole[1]]);
    });
});
