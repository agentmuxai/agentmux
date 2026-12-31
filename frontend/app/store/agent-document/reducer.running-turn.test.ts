// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// A window reloaded in the middle of a turn reads the conversation again: a call that still runs has no result there,
// just like one that was cut off for good. Only srv's report of the running turn tells the two apart.

import { describe, expect, it } from "vitest";
import type { DocumentNode, ToolNode } from "../../agent-model/types";
import { update } from "./reducer";
import { type AgentDocumentCommand, type AgentDocumentState, initialState } from "./types";

const TURN_START = 5_000;

const call = (id: string, timestamp?: number): ToolNode => ({
    type: "tool",
    id,
    tool: "Bash",
    params: { command: id },
    status: "running",
    collapsed: false,
    summary: id,
    timestamp,
});
const text = (id: string): DocumentNode => ({ type: "markdown", id, content: id, timestamp: 0 });

/** The conversation as it is read after the reload: a call cut off in an earlier turn, and one of the turn that runs. */
const conversation = [call("cut-off", 1_000), text("later"), call("still-runs", 6_000), call("no-time")];
const read: AgentDocumentCommand[] = [
    { type: "HistoryRestored", fromSnapshot: true, nodes: conversation },
    { type: "HistoryLoaded", nodes: conversation },
];
const runs: AgentDocumentCommand = { type: "TurnReported", since: TURN_START };
const over: AgentDocumentCommand = { type: "TurnReported", since: null };

const after = (...commands: AgentDocumentCommand[]) => commands.reduce((s, c) => update(s, c).state, initialState());
const row = (s: AgentDocumentState, id: string) => s.nodes.find((n) => n.id === id) as ToolNode;
const statuses = (s: AgentDocumentState) => ["cut-off", "still-runs", "no-time"].map((id) => row(s, id).status);

describe.each(read)("a conversation read again by $type while its turn runs", (history) => {
    it.each([
        ["the report comes after it", [history, runs]],
        ["the report was there first", [runs, history]],
    ])("keeps the turn's own call running, and takes its output: %s", (_order, commands) => {
        const s = after(...commands);
        expect(statuses(s)).toEqual(["canceled", "running", "canceled"]);

        const printed = after(...commands, {
            type: "ToolChunkAppend",
            toolId: "still-runs",
            chunk: { kind: "stdout", content: "line 7", timestamp: 7_000 },
        });
        expect(row(printed, "still-runs").log).toMatchObject({ open: true, chunks: [{ content: "line 7" }] });
    });

    it("shows the output that came before the report", () => {
        const chunk = { kind: "stdout" as const, content: "line 6", timestamp: 6_500 };
        const s = after(history, { type: "ToolChunkAppend", toolId: "still-runs", chunk }, runs);
        expect(row(s, "still-runs").log).toMatchObject({ open: true, chunks: [{ content: "line 6" }] });
    });

    it("closes the call when the turn ended before the reload, or ends without its result", () => {
        for (const s of [after(history), after(over, history), after(history, over), after(history, runs, over)]) {
            expect(statuses(s)).toEqual(["canceled", "canceled", "canceled"]);
            expect(row(s, "still-runs").log?.open ?? false).toBe(false);
        }
    });

    it("closes it when the turn that runs is a later one", () => {
        const s = after(history, runs, { type: "TurnReported", since: 9_000 });
        expect(statuses(s)).toEqual(["canceled", "canceled", "canceled"]);
    });

    it("leaves a call alone that has its result, or that the person cleared", () => {
        const done: ToolNode = { ...call("still-runs", 6_000), status: "success" };
        const finished = after(history, runs, { type: "StreamFlush", newNodes: [], updatedNodes: [done] }, over);
        expect(row(finished, "still-runs").status).toBe("success");

        const cleared = after(history, runs, { type: "ForceCancelToolNode", nodeId: "still-runs" }, over, runs);
        expect(row(cleared, "still-runs").status).toBe("canceled");
    });
});
