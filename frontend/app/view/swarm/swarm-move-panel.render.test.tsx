// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The Swarm's "Move N agents to…" panel, through the real component: the computers to choose from, one ask for the selected agents
 * of this computer, and a failure that stops the rest. The calls are the window's own (`agent.move-to-computer`).
 */
import type { LanInstance } from "@/types/rpc/LanInstance";
import { cleanup, fireEvent, render, screen, waitFor } from "@solidjs/testing-library";
import { createSignal } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const h = vi.hoisted(() => ({ move: vi.fn(), status: vi.fn() }));
vi.mock("@/app/store/rpc-api", () => ({
    RpcApi: { AgentMoveToComputerCommand: (...a: unknown[]) => h.move(...a), AgentMoveStatusCommand: (...a: unknown[]) => h.status(...a) },
}));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
vi.mock("@/app/store/misc-utils", () => ({ getHostName: () => "narko" }));
const [peers, setPeers] = createSignal<LanInstance[]>([]);
const META_OF: Record<string, Record<string, string>> = {
    b1: { agentId: "a1" },
    b2: { agentId: "a2" },
    // A launch from a template: the pane is bound to its own instance, and `agentId` is the template's.
    b3: { agentId: "template", agentInstanceId: "a3" },
    b4: { agentId: "template", agentInstanceId: "a4" },
};
vi.mock("@/app/store/global", () => ({
    lanInstancesAtom: () => peers(),
    MOS: { getMuxObjectAtom: (oref: string) => () => ({ meta: META_OF[oref.replace("block:", "")] }) },
}));

import { MoveRunPanel, SwarmMovePanel } from "./swarm-move-panel";
import { dismissMoveRun, moveRun } from "./swarm-move-run";
import type { FleetTargetInfo } from "./swarm-fleet-targets";
import type { SwarmViewModel } from "./swarm-model";

const peer = (hostname: string): LanInstance => ({ instance_id: `id-${hostname}`, hostname, channel: "stable", os: "linux", install: "" }) as LanInstance;
const info = (key: string, name: string, remote = false): FleetTargetInfo => ({
    key,
    name,
    where: null,
    badge: null,
    platform: null,
    remote,
    otherMachine: remote,
    stale: false,
    actionable: true,
    messageable: true,
});

function modelOf(selected: string[], ...targets: FleetTargetInfo[]): SwarmViewModel {
    return {
        selectedBlockIdsAtom: () => new Set(selected),
        fleetTargets: () => new Map(targets.map((t) => [t.key, t])),
    } as unknown as SwarmViewModel;
}
// The panel that chooses, and the run panel the list mounts apart from it.
function mount(model: SwarmViewModel, onClose = vi.fn()) {
    const panel = render(() => <SwarmMovePanel model={model} onClose={onClose} />);
    render(() => <MoveRunPanel />);
    return panel;
}
const ask = () => screen.getByTestId("swarm-move-ask") as HTMLButtonElement;
const three = () => modelOf(["b1", "b2", "b3"], info("b1", "One"), info("b2", "Two"), info("b3", "Three"));

describe("SwarmMovePanel", () => {
    beforeEach(() => {
        h.move.mockReset();
        h.status.mockReset().mockResolvedValue({ answer: {} });
        setPeers([peer("narko"), peer("charlie"), peer("starpower")]);
    });
    afterEach(async () => {
        vi.useRealTimers();
        cleanup();
        await waitFor(() => expect(moveRun()?.busy).not.toBe(true));
        dismissMoveRun();
    });

    it("counts the agents in its title and offers the other computers, asking for none until one is chosen", () => {
        mount(three());
        expect(screen.getByTestId("swarm-move-panel").textContent).toContain("Move 3 agents to another computer");
        expect(screen.getAllByTestId("swarm-move-computer").map((b) => b.textContent)).toEqual(["charlie", "starpower"]);
        expect(ask().disabled).toBe(true);
    });

    it("says what it leaves out, an agent on another computer", () => {
        mount(modelOf(["b1", "far"], info("b1", "One"), info("far", "Far", true)));
        expect(screen.getByTestId("swarm-move-skipped").textContent).toContain("Far (runs on another computer)");
        expect(screen.getByTestId("swarm-move-panel").textContent).toContain("Move 1 agent to another computer");
    });

    it("moves each agent by its id, one after another, and lists where each went", async () => {
        h.move.mockResolvedValue({ answer: { status: "moved", note: "" } });
        mount(three());
        fireEvent.click(screen.getAllByTestId("swarm-move-computer")[0]);
        expect(ask().textContent).toBe("Ask charlie");
        fireEvent.click(ask());
        await waitFor(() => expect(screen.getByTestId("swarm-move-rows").querySelectorAll("[data-state=moved]")).toHaveLength(3));
        expect(h.move.mock.calls.map((c) => c[1])).toEqual([
            { agent: "a1", host: "charlie" },
            { agent: "a2", host: "charlie" },
            { agent: "a3", host: "charlie" },
        ]);
        expect(h.move.mock.calls[0][2]).toEqual({ timeout: 5400000 });
    });

    it("moves a pane launched from a template by its own instance, each instance on its own", async () => {
        h.move.mockResolvedValue({ answer: { note: "" } });
        mount(modelOf(["b3", "b4"], info("b3", "Three"), info("b4", "Four")));
        fireEvent.click(screen.getAllByTestId("swarm-move-computer")[0]);
        fireEvent.click(ask());
        await waitFor(() => expect(h.move).toHaveBeenCalledTimes(2));
        expect(h.move.mock.calls.map((c) => c[1].agent)).toEqual(["a3", "a4"]);
    });

    it("keeps a run and its results when the toolbar's panel goes, as it does when the selection is cleared", async () => {
        let finish: (v: unknown) => void = () => {};
        h.move.mockImplementationOnce(() => new Promise((resolve) => (finish = resolve))).mockResolvedValue({ answer: { note: "" } });
        const panel = mount(three());
        fireEvent.click(screen.getAllByTestId("swarm-move-computer")[0]);
        fireEvent.click(ask());
        await waitFor(() => expect(screen.getByTestId("swarm-move-busy").textContent).toContain("Waiting for the person at charlie"));
        panel.unmount();
        expect(screen.queryByTestId("swarm-move-panel")).toBeNull();
        expect(screen.getByTestId("swarm-move-rows").querySelector("[data-state=asking]")).not.toBeNull();
        finish({ answer: { note: "" } });
        await waitFor(() => expect(screen.getByTestId("swarm-move-rows").querySelectorAll("[data-state=moved]")).toHaveLength(3));
        expect(screen.queryByTestId("swarm-move-busy")).toBeNull();
        fireEvent.click(screen.getByLabelText("Dismiss"));
        expect(screen.queryByTestId("swarm-move-run")).toBeNull();
    });

    it("says how far the agent that goes now is, and starts again with the question for the next", async () => {
        const finish: Array<(v: unknown) => void> = [];
        h.move.mockImplementation(() => new Promise((resolve) => finish.push(resolve)));
        h.status.mockResolvedValue({ answer: { moving: { stage: "sending", percent: 40 } } });
        mount(three());
        vi.useFakeTimers();
        fireEvent.click(screen.getAllByTestId("swarm-move-computer")[0]);
        fireEvent.click(ask());
        await vi.advanceTimersByTimeAsync(5_000);
        expect(h.status).toHaveBeenLastCalledWith({}, { agent: "a1" });
        expect(screen.getByTestId("swarm-move-busy").textContent).toContain("Sending to charlie: 40% done. One stays stopped");
        finish[0]({ answer: { note: "" } });
        await vi.advanceTimersByTimeAsync(0);
        expect(screen.getByTestId("swarm-move-busy").textContent).toContain("Waiting for the person at charlie");
        h.move.mockResolvedValue({ answer: { note: "" } });
        finish[1]({ answer: { note: "" } });
        await vi.advanceTimersByTimeAsync(0);
        vi.useRealTimers();
        await waitFor(() => expect(screen.queryByTestId("swarm-move-busy")).toBeNull());
    });

    it("stops at a refusal and lists the agents it did not start", async () => {
        h.move.mockResolvedValueOnce({ answer: { note: "" } }).mockRejectedValueOnce(new Error("charlie refused")).mockResolvedValue({ answer: {} });
        mount(three());
        fireEvent.click(screen.getAllByTestId("swarm-move-computer")[0]);
        fireEvent.click(ask());
        await waitFor(() => expect(screen.getByTestId("swarm-move-rows").querySelector("[data-state=not-started]")).not.toBeNull());
        const states = [...screen.getByTestId("swarm-move-rows").querySelectorAll("[data-state]")].map((r) => r.getAttribute("data-state"));
        expect(states).toEqual(["moved", "failed", "not-started"]);
        expect(screen.getByTestId("swarm-move-rows").textContent).toContain("charlie refused");
        expect(h.move).toHaveBeenCalledTimes(2);
    });

    it("says there is nowhere to move them while this is the only computer, and closes", () => {
        setPeers([peer("narko")]);
        const onClose = vi.fn();
        mount(three(), onClose);
        expect(screen.getByTestId("swarm-move-none").textContent).toContain("No other computer");
        fireEvent.click(screen.getByLabelText("Close"));
        expect(onClose).toHaveBeenCalled();
    });
});
