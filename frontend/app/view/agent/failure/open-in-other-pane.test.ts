// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { beforeEach, describe, expect, it, vi } from "vitest";

const moveHere = vi.hoisted(() => vi.fn());
const closeHolderPane = vi.hoisted(() => vi.fn());
const sendRefused = vi.hoisted(() => vi.fn());
const readToEnd = vi.hoisted(() => vi.fn());
vi.mock("../stream-side-channels", () => ({ readTranscriptToEnd: readToEnd }));
vi.mock("@/app/store/rpc-api", () => ({ RpcApi: { AgentMoveHereCommand: moveHere } }));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
vi.mock("@/app/util/reveal-block", () => ({ revealBlock: vi.fn() }));
vi.mock("./refused-send", () => ({ refusedSendOf: () => undefined, sendRefused }));
vi.mock("./open-here", async (orig) => ({ ...(await orig<typeof import("./open-here")>()), closeHolderPane }));

import { update } from "@/app/store/agent-pane-state/reducer";
import { streaming } from "@/app/store/agent-pane-state/reducer-test-fixtures";
import { parseTurnLedger } from "@/app/store/agent-pane-state/turn-ledger";
import { workingFromPhase, type AgentPaneCommand, type AgentPaneState } from "@/app/store/agent-pane-state/types";
import { requestOpenHere, takeOpenHere } from "./open-here";
import { openInOtherPaneActions } from "./open-in-other-pane";

/** This pane as it shows the turn of the pane that has the agent: running, in a tool. */
const showingTheTurn = (): AgentPaneState => {
    const s = streaming();
    return { ...s, currentTool: "Bash", turnPhase: { ...s.turnPhase, toolsActive: 1 } as AgentPaneState["turnPhase"] };
};

const actions = (state: AgentPaneState = showingTheTurn()) => {
    const log = vi.fn();
    const model = { state, dispatchPane: (command: AgentPaneCommand) => void (model.state = update(model.state, command).state) };
    return { log, model, ...openInOtherPaneActions({ blockId: "blk-me", model, log, send: vi.fn() }) };
};

beforeEach(() => {
    vi.clearAllMocks();
    closeHolderPane.mockResolvedValue(true);
});

describe("Move here", () => {
    it("leaves the pane that held the agent open when it was not Open here", async () => {
        moveHere.mockResolvedValue({ from_block: "blk-old" });
        await actions().onMoveHere();
        expect(closeHolderPane).not.toHaveBeenCalled();
    });

    it("closes the pane that held the agent after Open here, and says which", async () => {
        moveHere.mockResolvedValue({ from_block: "blk-old" });
        requestOpenHere("blk-me");
        expect(takeOpenHere("blk-me")).toBe(true);
        const a = actions();
        await a.onMoveHere();
        await vi.waitFor(() => expect(closeHolderPane).toHaveBeenCalledWith("blk-old"));
        await vi.waitFor(() => expect(a.log).toHaveBeenCalledWith("agent", "Open here — closed blk-old"));
    });

    it("says the pane stays when it is in another window", async () => {
        moveHere.mockResolvedValue({ from_block: "blk-far" });
        closeHolderPane.mockResolvedValue(false);
        requestOpenHere("blk-me");
        takeOpenHere("blk-me");
        const a = actions();
        await a.onMoveHere();
        await vi.waitFor(() => expect(a.log).toHaveBeenCalledWith("agent", "Open here — blk-far is in another window and stays open"));
    });

    it("closes nothing when nobody else held the agent", async () => {
        moveHere.mockResolvedValue({});
        requestOpenHere("blk-me");
        takeOpenHere("blk-me");
        await actions().onMoveHere();
        expect(closeHolderPane).not.toHaveBeenCalled();
    });

    it("closes nothing when the move fails", async () => {
        moveHere.mockRejectedValue(new Error("stuck"));
        requestOpenHere("blk-me");
        takeOpenHere("blk-me");
        await expect(actions().onMoveHere()).rejects.toThrow("stuck");
        expect(closeHolderPane).not.toHaveBeenCalled();
    });

    // A turn that is cut off writes no end into the conversation this pane follows.
    it("shows the other pane's turn as over once srv has moved the agent, and only then sends what was refused", async () => {
        let moved!: (r: object) => void;
        moveHere.mockReturnValue(new Promise((resolve) => (moved = resolve)));
        const a = actions();
        const working = () => workingFromPhase(a.model.state.turnPhase);
        let atSend: boolean | undefined;
        sendRefused.mockImplementation(() => void (atSend = working()));
        const move = a.onMoveHere();
        await Promise.resolve();
        expect([working(), atSend]).toEqual([true, undefined]);
        moved({ from_block: "blk-old" });
        await move;
        expect([atSend, working(), a.model.state.currentTool]).toEqual([false, false, null]);
    });

    // The old turn can end by itself while srv waits for it. This pane reads that end by a poll, or with its own first line.
    it.each([["a good end", false], ["an error", true]])("keeps its own new turn running when the turn there ended with %s", async (_, failed) => {
        moveHere.mockResolvedValue({ from_block: "blk-old" });
        const a = actions();
        let read = false;
        const readTheEndThere = () => {
            if (!read) a.model.dispatchPane({ type: "TurnEnd", stats: null, ...(failed ? { failed: true } : {}) });
            read = true;
        };
        readToEnd.mockImplementation(async () => readTheEndThere());
        sendRefused.mockImplementation(async () => a.model.dispatchPane({ type: "TurnStart", at: Date.now() }));
        await a.onMoveHere();
        readTheEndThere();
        expect(readToEnd).toHaveBeenCalledWith("blk-me");
        expect(workingFromPhase(a.model.state.turnPhase)).toBe(true);
    });

    it("leaves a turn that has started in this pane meanwhile running", async () => {
        moveHere.mockResolvedValue({ from_block: "blk-old" });
        const own = { ...showingTheTurn(), turnLedger: parseTurnLedger({ turn_id: 1, started_at_ms: 1, active: true }) };
        const a = actions(own);
        await a.onMoveHere();
        expect(a.model.state).toBe(own);
    });

    it("changes nothing here when the move fails", async () => {
        moveHere.mockRejectedValue(new Error("stuck"));
        const before = showingTheTurn();
        const a = actions(before);
        await expect(a.onMoveHere()).rejects.toThrow("stuck");
        expect(a.model.state).toBe(before);
        expect(sendRefused).not.toHaveBeenCalled();
    });
});
