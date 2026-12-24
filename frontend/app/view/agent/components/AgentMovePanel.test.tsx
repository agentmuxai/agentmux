// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The Move to computer view of My Agents' row panel: the computers on the LAN to choose from, one button that asks the person there,
 * and for an agent that went, the way back. The calls are the window's own (`agent.move-to-computer`, `agent.bring-back`).
 */
import type { LanInstance } from "@/types/rpc/LanInstance";
import { cleanup, fireEvent, render, screen, waitFor } from "@solidjs/testing-library";
import { createSignal } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const h = vi.hoisted(() => ({ move: vi.fn(), back: vi.fn(), status: vi.fn(), notify: vi.fn() }));
vi.mock("@/app/store/rpc-api", () => ({
    RpcApi: {
        AgentMoveToComputerCommand: (...a: unknown[]) => h.move(...a),
        AgentBringBackCommand: (...a: unknown[]) => h.back(...a),
        AgentMoveStatusCommand: (...a: unknown[]) => h.status(...a),
    },
}));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
vi.mock("@/app/store/misc-utils", () => ({ getHostName: () => "narko" }));
const [peers, setPeers] = createSignal<LanInstance[]>([]);
vi.mock("@/app/store/global", () => ({ lanInstancesAtom: () => peers(), pushNotification: (n: unknown) => h.notify(n) }));

import { AgentMovePanel } from "./AgentMovePanel";

const peer = (hostname: string): LanInstance => ({ instance_id: `id-${hostname}`, hostname, channel: "stable", os: "linux", install: "" }) as LanInstance;
const mount = (handover?: { to: string; state: string } | null, onClose = vi.fn()) =>
    render(() => <AgentMovePanel agentId="uid-x" agentName="Alpha" handover={handover as never} onClose={onClose} />);
const ask = () => screen.getByTestId("agent-move-ask") as HTMLButtonElement;

describe("AgentMovePanel", () => {
    beforeEach(() => {
        h.move.mockReset();
        h.back.mockReset();
        h.status.mockReset().mockResolvedValue({ answer: {} });
        h.notify.mockReset();
        setPeers([peer("narko"), peer("charlie"), peer("starpower")]);
    });
    afterEach(() => {
        cleanup();
        vi.useRealTimers();
    });

    it("offers the other computers and asks for none until one is chosen", () => {
        mount();
        expect(screen.getAllByTestId("agent-move-computer").map((b) => b.textContent)).toEqual(["charlie", "starpower"]);
        expect(ask().disabled).toBe(true);
        expect(ask().textContent).toBe("Choose a computer");
    });

    it("says there is nowhere to move it while this is the only computer", () => {
        setPeers([peer("narko")]);
        mount();
        expect(screen.getByTestId("agent-move-none").textContent).toContain("No other computer");
        expect(screen.queryByTestId("agent-move-computer")).toBeNull();
    });

    it("names the person it asks, then moves the agent by its id to that computer and says where it went", async () => {
        h.move.mockResolvedValue({ answer: { status: "moved", note: "start it there." } });
        mount();
        fireEvent.click(screen.getAllByTestId("agent-move-computer")[0]);
        expect(screen.getByTestId("agent-move-consent-note").textContent).toContain("The person at charlie is asked to allow it");
        expect(ask().textContent).toBe("Ask charlie");
        fireEvent.click(ask());
        await waitFor(() => expect(screen.getByTestId("agent-move-done").textContent).toBe("Moved to charlie. start it there."));
        expect(h.move).toHaveBeenCalledWith({}, { agent: "uid-x", host: "charlie" }, { timeout: 5400000 });
        expect(h.notify.mock.calls[0][0]).toMatchObject({ type: "info" });
        expect(screen.queryByTestId("agent-move-ask")).toBeNull();
    });

    it("shows the refusal in the panel and in a notification, and lets the person ask again", async () => {
        h.move.mockRejectedValue(new Error("charlie refused: the person there said no"));
        mount();
        fireEvent.click(screen.getAllByTestId("agent-move-computer")[0]);
        fireEvent.click(ask());
        await waitFor(() => expect(screen.getByTestId("agent-move-error").textContent).toContain("the person there said no"));
        expect(h.notify.mock.calls[0][0]).toMatchObject({ type: "error", title: "Moving Alpha failed" });
        expect(ask().disabled).toBe(false);
    });

    it("waits while the person decides, and does not let the same move go twice", async () => {
        let release: (v: unknown) => void = () => {};
        h.move.mockReturnValue(new Promise((r) => (release = r)));
        mount();
        fireEvent.click(screen.getAllByTestId("agent-move-computer")[1]);
        fireEvent.click(ask());
        await waitFor(() => expect(screen.getByTestId("agent-move-busy").textContent).toContain("person at starpower"));
        expect(ask().disabled).toBe(true);
        expect((screen.getByTestId("agent-move-close") as HTMLButtonElement).disabled).toBe(true);
        release({ answer: {} });
        await waitFor(() => expect(screen.getByTestId("agent-move-done")).toBeTruthy());
    });

    it("says how far a long move is, that the agent stays stopped, and why it waits when it does", async () => {
        vi.useFakeTimers();
        let release: (v: unknown) => void = () => {};
        h.move.mockReturnValue(new Promise((r) => (release = r)));
        const busy = () => screen.getByTestId("agent-move-busy").textContent;
        mount();
        fireEvent.click(screen.getAllByTestId("agent-move-computer")[0]);
        fireEvent.click(ask());

        h.status.mockResolvedValue({ answer: { moving: { stage: "asking" } } });
        await vi.advanceTimersByTimeAsync(5_000);
        expect(h.status).toHaveBeenCalledWith({}, { agent: "uid-x" });
        expect(busy()).toContain("Waiting for the person at charlie");

        h.status.mockResolvedValue({ answer: { moving: { stage: "sending", percent: 25 } } });
        await vi.advanceTimersByTimeAsync(5_000);
        expect(busy()).toContain("Sending to charlie: 25% done.");
        expect(busy()).toContain("Alpha stays stopped");
        expect(busy()).not.toContain("keep up");

        h.status.mockResolvedValue({ answer: { moving: { stage: "sending", percent: 25, waits_secs: 90 } } });
        await vi.advanceTimersByTimeAsync(5_000);
        expect(busy()).toContain("so that charlie can keep up");

        // One question that gets no answer changes nothing; none is asked once the move has ended.
        h.status.mockRejectedValue(new Error("no answer"));
        await vi.advanceTimersByTimeAsync(5_000);
        expect(busy()).toContain("25% done");
        release({ answer: {} });
        await vi.advanceTimersByTimeAsync(0);
        const asked = h.status.mock.calls.length;
        await vi.advanceTimersByTimeAsync(20_000);
        expect(h.status).toHaveBeenCalledTimes(asked);
        expect(screen.getByTestId("agent-move-done")).toBeTruthy();
    });

    it("brings back an agent that was only handed over, without force", async () => {
        h.back.mockResolvedValue({ answer: { brought_back: true } });
        mount({ to: "a file", state: "handed_over" });
        expect(screen.queryByTestId("agent-move-computers")).toBeNull();
        fireEvent.click(screen.getByTestId("agent-move-bring-back"));
        await waitFor(() => expect(screen.getByTestId("agent-move-done").textContent).toContain("Brought back"));
        expect(h.back).toHaveBeenCalledWith({}, { agent: "uid-x", force: false }, { timeout: 120000 });
    });

    it("offers Bring back anyway for a handed-over agent only after the plain bring back was refused", async () => {
        h.back.mockRejectedValueOnce(new Error("that computer did not confirm the move ended: bring_back with force: true only if it is not there."));
        mount({ to: "charlie", state: "handed_over" });
        expect(screen.queryByTestId("agent-move-bring-back-force")).toBeNull();
        fireEvent.click(screen.getByTestId("agent-move-bring-back"));
        await waitFor(() => expect(screen.getByTestId("agent-move-error")).toBeTruthy());
        expect(screen.getByTestId("agent-move-force-note").textContent).toContain("cannot be reached");
        h.back.mockResolvedValueOnce({ answer: { brought_back: true } });
        fireEvent.click(screen.getByTestId("agent-move-bring-back-force"));
        await waitFor(() => expect(h.back).toHaveBeenLastCalledWith({}, { agent: "uid-x", force: true }, { timeout: 120000 }));
    });

    it("does not offer force when the bring back only failed to get an answer", async () => {
        h.back.mockRejectedValueOnce(new Error("the request timed out"));
        mount({ to: "charlie", state: "handed_over" });
        fireEvent.click(screen.getByTestId("agent-move-bring-back"));
        await waitFor(() => expect(screen.getByTestId("agent-move-error")).toBeTruthy());
        expect(screen.queryByTestId("agent-move-bring-back-force")).toBeNull();
    });

    it("offers Resume, not force, after a move that stopped, and resumes to that computer", async () => {
        h.move.mockRejectedValueOnce(new Error("charlie could not be reached for the commit"));
        const [handover, setHandover] = createSignal<{ to: string; state: string } | null>(null);
        render(() => <AgentMovePanel agentId="uid-x" agentName="Alpha" handover={handover() as never} onClose={vi.fn()} />);
        fireEvent.click(screen.getAllByTestId("agent-move-computer")[0]);
        fireEvent.click(ask());
        await waitFor(() => expect(screen.getByTestId("agent-move-error")).toBeTruthy());
        setHandover({ to: "charlie", state: "handed_over" });
        expect(screen.queryByTestId("agent-move-bring-back-force")).toBeNull();
        h.move.mockResolvedValueOnce({ answer: { status: "moved" } });
        fireEvent.click(screen.getByTestId("agent-move-resume"));
        await waitFor(() => expect(screen.getByTestId("agent-move-done").textContent).toContain("Moved to charlie."));
        expect(h.move).toHaveBeenLastCalledWith({}, { agent: "uid-x", host: "charlie", resume: true }, { timeout: 5400000 });
    });

    it("brings back a moved agent only through a button that says it may be running there", async () => {
        h.back.mockResolvedValue({ answer: { brought_back: true } });
        mount({ to: "charlie", state: "moved" });
        expect(screen.getByTestId("agent-move-bring-back-note").textContent).toContain("moved to charlie");
        expect(screen.queryByTestId("agent-move-bring-back")).toBeNull();
        const force = screen.getByTestId("agent-move-bring-back-force");
        expect(force.textContent).toBe("Bring back anyway");
        fireEvent.click(force);
        await waitFor(() => expect(h.back).toHaveBeenCalledWith({}, { agent: "uid-x", force: true }, { timeout: 120000 }));
    });

    it("closes", () => {
        const onClose = vi.fn();
        mount(null, onClose);
        fireEvent.click(screen.getByTestId("agent-move-close"));
        expect(onClose).toHaveBeenCalled();
    });

    it("has no Close where the panel is the pane's own content", () => {
        render(() => <AgentMovePanel agentId="uid-x" agentName="Alpha" handover={{ to: "charlie", state: "moved", at_ms: 1 }} />);
        expect(screen.queryByTestId("agent-move-close")).toBeNull();
        expect(screen.getByTestId("agent-move-bring-back-force")).toBeTruthy();
    });
});
