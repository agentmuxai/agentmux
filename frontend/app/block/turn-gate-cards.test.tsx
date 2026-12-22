// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * An agent that a message AgentMux could not prove reached is shown to the person as one card in its own pane, with the
 * calls it was refused and the three answers, given to srv through `turn.gate.answer`
 * (docs/specs/SPEC_SENSITIVE_JEKT_TURN_GATE_2026_11_26.md §5).
 */

import { cleanup, fireEvent, render, screen } from "@solidjs/testing-library";
import { createSignal } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const answerCmd = vi.fn();
vi.mock("@/app/store/rpc-api", () => ({
    RpcApi: { TurnGateAnswerCommand: (...a: unknown[]) => answerCmd(...a) },
}));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
let onEvent: ((data: unknown) => void) | null = null;
vi.mock("@/app/store/mps", () => ({ onMuxEvent: (_: string, f: (d: unknown) => void) => (onEvent = f) }));
const waits: string[] = [];
vi.mock("@/app/notification/waiting-for-you", () => ({
    startWaitingForYou: (block: string) => waits.push(block),
    endWaitingForYou: () => {},
}));
const panes = new Map<string, ReturnType<typeof createSignal<object | undefined>>>();
const pane = (id: string) => {
    if (!panes.has(id)) panes.set(id, createSignal<object | undefined>({ oid: id }));
    return panes.get(id)!;
};
let gateSetting = "enforce";
vi.mock("@/app/store/global", () => ({
    MOS: { getMuxObjectAtom: (key: string) => pane(key.replace("block:", ""))[0] },
    getSettingsKeyAtom: () => () => gateSetting,
}));

import { __resetPaneRequests, paneRequests } from "@/app/store/pane-requests";
import { PaneRequestDock } from "@/app/view/agent/pane-requests/PaneRequestDock";
import type { TurnGateView } from "@/types/rpc/TurnGateView";
import { __resetTurnGateState, isTurnGateMarked } from "@/app/store/turn-gate-state";
import { __resetTurnGateCards, startTurnGateCards } from "./turn-gate-cards";

const MARKED: TurnGateView = { block_id: "worker", from: "someone", trust: "network-claimed", calls: [], status: "marked" };
const WITH_CALL: TurnGateView = {
    ...MARKED,
    calls: [{ id: "c1", row: "Agents.delete", summary: "/api/v1/agent/delete agent_id=korp", count: 2 }],
};

const cards = (blockId = "worker") => paneRequests.of(blockId).filter((r) => r.source === "turn-gate");

beforeEach(() => {
    gateSetting = "enforce";
    __resetTurnGateState();
    __resetTurnGateCards();
    __resetPaneRequests();
    panes.clear();
    waits.length = 0;
    answerCmd.mockReset();
    answerCmd.mockResolvedValue({ outcome: "answered" });
    startTurnGateCards();
});

afterEach(() => cleanup());

describe("an agent that needs the person", () => {
    it("has one operator-only card in its own pane from the moment it is marked, whatever it was refused", () => {
        render(() => <PaneRequestDock blockId="worker" />);
        onEvent!(MARKED);
        onEvent!(MARKED);
        expect(cards()).toHaveLength(1);
        expect(cards()[0].operatorOnly).toBe(true);
        expect(cards("another")).toHaveLength(0);
        expect(screen.getByTestId("turn-gate-from").textContent).toContain("someone");
        expect(screen.getByTestId("turn-gate-from").textContent).toContain("network-claimed");
        expect(screen.getByText("Nothing has been refused yet.")).toBeTruthy();
        expect(screen.getByRole("button", { name: "Clear the mark" })).toBeTruthy();
        expect(screen.getByTestId("pane-request-dock").hasAttribute("data-operator-only")).toBe(true);
        expect(waits).toEqual(["worker"]);
    });

    it("lists a refused call as it comes, in AgentMux's words, in the same card", () => {
        render(() => <PaneRequestDock blockId="worker" />);
        onEvent!(MARKED);
        onEvent!(WITH_CALL);
        expect(cards()).toHaveLength(1);
        expect(screen.getAllByTestId("turn-gate-call")).toHaveLength(1);
        expect(screen.getByText("Agents.delete")).toBeTruthy();
        expect(screen.getByText("/api/v1/agent/delete agent_id=korp")).toBeTruthy();
        expect(screen.getByText("asked 2 times")).toBeTruthy();
    });

    it.each([
        ["Allow this call", { block_id: "worker", answer: "allow", call_id: "c1" }],
        ["Don't allow", { block_id: "worker", answer: "deny", call_id: "c1" }],
        ["Clear the mark", { block_id: "worker", answer: "clear", call_id: "" }],
    ])("%s goes to srv as the person's answer", async (label, data) => {
        render(() => <PaneRequestDock blockId="worker" />);
        onEvent!(WITH_CALL);
        fireEvent.click(screen.getByRole("button", { name: label }));
        await vi.waitFor(() => expect(answerCmd).toHaveBeenCalledWith({}, data));
    });

    it("stays when an answer fails, and says why", async () => {
        render(() => <PaneRequestDock blockId="worker" />);
        onEvent!(WITH_CALL);
        answerCmd.mockRejectedValueOnce(new Error("FORBIDDEN: not the window"));
        fireEvent.click(screen.getByRole("button", { name: "Clear the mark" }));
        expect(await screen.findByText("FORBIDDEN: not the window")).toBeTruthy();
        expect(cards()).toHaveLength(1);
    });

    it("loses its card when srv says it no longer needs the person", () => {
        render(() => <PaneRequestDock blockId="worker" />);
        onEvent!(WITH_CALL);
        onEvent!({ ...MARKED, status: "cleared" });
        expect(cards()).toHaveLength(0);
        expect(answerCmd).not.toHaveBeenCalled();
    });

    it("shows nothing for a panel that names no pane", () => {
        onEvent!({ ...MARKED, block_id: "" });
        expect(paneRequests.of("")).toHaveLength(0);
    });
});

describe("under shadow", () => {
    it("says the agent is marked for the Swarm and draws no card, and forgets it when the mark is lifted", () => {
        gateSetting = "shadow";
        onEvent!(MARKED);
        expect(isTurnGateMarked("worker")).toBe(true);
        expect(cards()).toHaveLength(0);
        expect(waits).toEqual([]);
        onEvent!({ ...MARKED, status: "cleared" });
        expect(isTurnGateMarked("worker")).toBe(false);
    });
});
