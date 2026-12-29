// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * A command's output reaches the pane by its own way, not with the model's words, so the last of it can come after the turn
 * was stopped: a stopped command says how it ended. The queue and the pane's real reducer together: that output is shown in
 * its row and starts no turn, or the pane says "Working…" for an agent that waits for the person, whose next message is
 * then held back.
 */

import { beforeEach, describe, expect, it, vi } from "vitest";
import { update } from "@/app/store/agent-pane-state/reducer";
import { initialState, type AgentPaneCommand, type AgentPaneState } from "@/app/store/agent-pane-state/types";
import type { DocumentNode } from "../../agent-model/types";
import { createStreamFlushQueue } from "./stream-flush-queue";

vi.mock("@/app/store/rpc-api", () => ({ RpcApi: { DockNodeStatusCommand: vi.fn().mockResolvedValue(undefined) } }));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));

let state: AgentPaneState;
let shown: string[];
const pane = (command: AgentPaneCommand) => { state = update(state, command).state; };
const model = {
    blockId: "block-1",
    get state() { return state; },
    dispatchPane: pane,
    dispatchDoc: (command: { type: string; chunk?: { content: string } }) => {
        if (command.type === "ToolChunkAppend") shown.push(command.chunk!.content);
    },
};
const call = { type: "tool", id: "toolu_1", tool: "Bash", toolName: "Bash", status: "running", params: { command: "task dev" } } as unknown as DocumentNode;

/** What the wrapper of the command sends. */
function output(content: string) {
    const queue = createStreamFlushQueue(model as never);
    queue.pushToolChunk("toolu_1", { kind: "stdout", content, timestamp: 1 } as never);
    queue.flushNow();
}

/** A turn that waits for a command. */
function turnWithACommand() {
    pane({ type: "TurnStart", at: 1000 });
    const queue = createStreamFlushQueue(model as never);
    queue.pushNewNode(call);
    queue.flushNow();
    expect(state.turnPhase.kind).toBe("Streaming");
}

describe("output of a command", () => {
    beforeEach(() => {
        shown = [];
        state = update(initialState("test-agent"), { type: "StreamSubscribe", at: 1000 }).state;
        pane({ type: "InitReady", at: 1000 });
    });

    it("that comes after its turn was stopped is shown and starts no turn", () => {
        turnWithACommand();
        pane({ type: "ReconcileTurnActive", at: 2000, active: false });
        expect(state.turnPhase.kind).toBe("Idle");
        output("Terminated");
        output("[exited 1]");
        expect(shown).toEqual(["Terminated", "[exited 1]"]);
        expect(state.turnPhase.kind).toBe("Idle");
    });

    it("does not say that a message sent after the stop has arrived", () => {
        turnWithACommand();
        pane({ type: "ReconcileTurnActive", at: 2000, active: false });
        pane({ type: "TurnStart", at: 2100 });
        expect(state.turnPhase.kind).toBe("Submitting");
        output("[exited 1]");
        expect(state.turnPhase.kind).toBe("Submitting");
    });

    it("keeps a turn going that waits for the command", () => {
        turnWithACommand();
        const before = state.lastEventMs!;
        vi.spyOn(Date, "now").mockReturnValue(before + 60_000);
        output("still building");
        vi.restoreAllMocks();
        expect(state.turnPhase.kind).toBe("Streaming");
        expect(state.lastEventMs).toBe(before + 60_000);
    });
});
