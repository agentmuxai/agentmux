// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Memory → Metrics: the swarm row and a row per agent from srv's snapshots, the window switch, Refresh, the sort, and the
// links to an agent's Personal memory and to the Dreams list. Opening it only reads.

import { cleanup, fireEvent, render, screen, waitFor } from "@solidjs/testing-library";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const rpc = vi.hoisted(() => ({ DreamsMetricsCommand: vi.fn() }));
const open = vi.hoisted(() => ({ openMemory: vi.fn() }));
vi.mock("@/app/store/rpc-api", () => ({ RpcApi: rpc }));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
vi.mock("@/app/store/section-panes", () => open);

import { DreamMetricsManager } from "./dream-metrics-manager";

function snap(agent: string, over: Record<string, number> = {}) {
    return {
        agent_id: agent, day: 100, notes: 0, bytes: 0, est_tokens: 0, dup_within: 0, dup_across: 0, stale: 0, refused_ops: 0,
        passes_applied: 0, passes_partly: 0, passes_refused: 0, passes_held: 0, passes_failed: 0, input_tokens: 0,
        output_tokens: 0, taken_at_ms: 1_700_000_000_000, ...over,
    };
}

function reply(days = 30) {
    return {
        answer: {
            today: 100,
            days,
            taken_at_ms: 1_700_000_000_000,
            agents: [{ id: "a", name: "Elm" }, { id: "b", name: "Birch" }],
            snapshots: [
                snap("a", { notes: 5, bytes: 2048, est_tokens: 512, dup_within: 1, dup_across: 2, stale: 1, refused_ops: 2, passes_applied: 3, input_tokens: 100, output_tokens: 40 }),
                snap("b", { notes: 9, passes_failed: 1 }),
            ],
        },
    };
}

beforeEach(() => {
    rpc.DreamsMetricsCommand.mockReset().mockResolvedValue(reply());
    open.openMemory.mockReset().mockResolvedValue(undefined);
});
afterEach(() => cleanup());

const names = () => Array.from(document.querySelectorAll(".metrics-row:not(.metrics-head) .metrics-name")).map((n) => n.textContent);

describe("Memory → Metrics", () => {
    it("reads the last thirty days when it opens, without asking for a new count", async () => {
        render(() => <DreamMetricsManager />);
        await screen.findByText("Elm");
        expect(rpc.DreamsMetricsCommand).toHaveBeenCalledTimes(1);
        expect(rpc.DreamsMetricsCommand).toHaveBeenCalledWith({}, { days: 30, refresh: false });
    });

    it("shows the swarm first, then each agent by name, with their counts", async () => {
        render(() => <DreamMetricsManager />);
        await screen.findByText("Elm");
        expect(names()).toEqual(["All agents", "Birch", "Elm"]);
        // Elm's row and the swarm's, which Birch adds nothing to.
        expect(screen.getAllByText(/2\.0 KB, about 512 tokens/)).toHaveLength(2);
        expect(screen.getAllByText("1 within, 2 across")).toHaveLength(2);
        expect(screen.getAllByText("100 in, 40 out")).toHaveLength(2);
        expect(screen.getAllByText(/3 Applied/i)).toHaveLength(2);
    });

    it("draws a sparkline for the notes, the duplicates and the stale notes of every row", async () => {
        render(() => <DreamMetricsManager />);
        await screen.findByText("Elm");
        expect(document.querySelectorAll(".metrics-row:not(.metrics-head)")).toHaveLength(3);
        expect(document.querySelectorAll(".metrics-spark")).toHaveLength(9);
    });

    it("reads the window again when it is changed, and counts again on Refresh", async () => {
        render(() => <DreamMetricsManager />);
        await screen.findByText("Elm");
        rpc.DreamsMetricsCommand.mockResolvedValue(reply(7));
        fireEvent.click(screen.getByRole("radio", { name: "7 days" }));
        await waitFor(() => expect(rpc.DreamsMetricsCommand).toHaveBeenLastCalledWith({}, { days: 7, refresh: false }));
        // Refresh is busy until the answer of the window change is in.
        await new Promise((r) => setTimeout(r, 0));
        fireEvent.click(screen.getByRole("button", { name: "Refresh" }));
        await waitFor(() => expect(rpc.DreamsMetricsCommand).toHaveBeenLastCalledWith({}, { days: 7, refresh: true }));
    });

    it("sorts by a column, biggest first, and the other way on a second press", async () => {
        render(() => <DreamMetricsManager />);
        await screen.findByText("Elm");
        fireEvent.click(screen.getByRole("button", { name: /^Notes/ }));
        expect(names()).toEqual(["All agents", "Birch", "Elm"]);
        fireEvent.click(screen.getByRole("button", { name: /^Notes/ }));
        expect(names()).toEqual(["All agents", "Elm", "Birch"]);
        fireEvent.click(screen.getByRole("button", { name: /^Agent/ }));
        expect(names()).toEqual(["All agents", "Birch", "Elm"]);
    });

    it("opens an agent's Personal memory and the Dreams list from its row", async () => {
        render(() => <DreamMetricsManager />);
        await screen.findByText("Elm");
        fireEvent.click(screen.getAllByTitle("Open this agent's Personal memory")[1]);
        expect(open.openMemory).toHaveBeenCalledWith("personal", { agentId: "a" });
        fireEvent.click(screen.getAllByTitle("Open the list of Dreams passes")[0]);
        expect(open.openMemory).toHaveBeenLastCalledWith("dreams");
    });

    it("says so when nothing is counted yet, and when the count fails", async () => {
        rpc.DreamsMetricsCommand.mockResolvedValue({ answer: { today: 100, days: 30, taken_at_ms: null, agents: [], snapshots: [] } });
        render(() => <DreamMetricsManager />);
        await screen.findByText(/Nothing counted yet/);
        cleanup();
        rpc.DreamsMetricsCommand.mockRejectedValue(new Error("boom"));
        render(() => <DreamMetricsManager />);
        await screen.findByText(/Couldn't load the metrics/);
    });
});
