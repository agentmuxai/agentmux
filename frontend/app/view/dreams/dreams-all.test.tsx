// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Memory → Dreams → Dream now → All agents: what it says before it starts, starting it, how far it got and stopping it.

import { cleanup, fireEvent, render, screen, waitFor } from "@solidjs/testing-library";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const rpc = vi.hoisted(() => ({
    DreamAllPlanCommand: vi.fn(),
    DreamAllCommand: vi.fn(),
    DreamAllStopCommand: vi.fn(),
    DreamNowCommand: vi.fn(),
}));
const settings = vi.hoisted(() => ({ on: true }));
vi.mock("@/app/store/global", async (orig) => ({
    ...(await orig<object>()),
    getSettingsKeyAtom: (key: string) => () => (key === "dreams:enabled" ? settings.on : undefined),
}));
vi.mock("@/app/store/rpc-api", () => ({ RpcApi: rpc }));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
vi.mock("@/app/store/mps", () => ({ onMuxEvent: vi.fn(() => () => {}), muxEventSubscribe: vi.fn(() => () => {}) }));

import { dollars } from "./dreams-all";
import { DreamPassControls } from "./dreams-controls";

const plan = (over: Record<string, unknown> = {}) => ({
    will_dream: 3,
    left_out: [
        { reason: "unchanged", count: 2 },
        { reason: "never", count: 1 },
    ],
    likely_reach: null,
    no_assistant: 0,
    assistant_takes: false,
    assistant_passes_left: null,
    assistant_passes_max: null,
    paid_proposals: true,
    max_cost_usd: 0.75,
    dreams_on: true,
    batch: null,
    ...over,
});

const batch = (over: Record<string, unknown> = {}) => ({
    total: 3,
    open: 2,
    queued: 1,
    waiting_for_assistant: 0,
    waiting_for_limit: 0,
    ready: 1,
    stopped: 0,
    left_at_limit: 0,
    ...over,
});

beforeEach(() => {
    settings.on = true;
    Object.values(rpc).forEach((f) => f.mockReset().mockResolvedValue(undefined));
    rpc.DreamAllPlanCommand.mockResolvedValue(plan());
});
afterEach(() => cleanup());

const chooseAll = () => {
    render(() => <DreamPassControls agents={[{ id: "a1", name: "Korp", slug: "korp" }]} secondModel={true} onQueued={() => {}} />);
    fireEvent.change(screen.getByRole("combobox", { name: "Agent to dream" }), { target: { value: "*all" } });
};

describe("Dream now for all agents", () => {
    it("says who it covers, who is left out and about what it can cost, before anything starts", async () => {
        chooseAll();
        expect(await screen.findByText("3 agents have something new to dream about.")).toBeTruthy();
        expect(screen.getByText("Left out: 2 with no change since their last pass, 1 set never to dream.")).toBeTruthy();
        expect(screen.getByText(/^Up to about \$0\.75 in paid models/)).toBeTruthy();
        expect(screen.queryByText(/assistant takes/)).toBeNull();
        expect(rpc.DreamAllCommand).not.toHaveBeenCalled();
    });

    it("says how many the limits are likely to reach, and what a connected assistant takes", async () => {
        rpc.DreamAllPlanCommand.mockResolvedValue(plan({ likely_reach: 2, assistant_takes: true }));
        chooseAll();
        expect(await screen.findByText("Today's limits are likely to reach about 2 of them.")).toBeTruthy();
        expect(screen.getByText(/takes them, with no limit\. If it doesn't, paid models do, up to about \$0\.75 a day/)).toBeTruthy();
        expect(screen.queryByText(/^Up to about \$/)).toBeNull();
    });

    it("says only the check costs money when no paid model may propose", async () => {
        rpc.DreamAllPlanCommand.mockResolvedValue(plan({ assistant_takes: true, paid_proposals: false, max_cost_usd: 0.02 }));
        chooseAll();
        expect(await screen.findByText("Your connected assistant takes them, with no limit.")).toBeTruthy();
        expect(screen.getByText("The second check costs up to about $0.02.")).toBeTruthy();
    });

    it("shows the assistant's count only when the person set a limit on it", async () => {
        rpc.DreamAllPlanCommand.mockResolvedValue(plan({ assistant_takes: true, assistant_passes_left: 4, assistant_passes_max: 6 }));
        chooseAll();
        expect(await screen.findByText("Connected assistant: 4 of its 6 passes per 24 hours are left.")).toBeTruthy();
    });

    it("says only what it can cost when the assistant does not take every pass first", async () => {
        rpc.DreamAllPlanCommand.mockResolvedValue(plan({ assistant_takes: false, paid_proposals: true }));
        chooseAll();
        expect(await screen.findByText(/^Up to about \$0\.75 in paid models/)).toBeTruthy();
        expect(screen.queryByText(/assistant takes/)).toBeNull();
    });

    it("says passes with no assistant available apart from the limits, and names no runner when none can run", async () => {
        rpc.DreamAllPlanCommand.mockResolvedValue(plan({ no_assistant: 3, paid_proposals: false, max_cost_usd: null }));
        chooseAll();
        expect(await screen.findByText("3 need a connected assistant, and none is available now.")).toBeTruthy();
        expect(screen.queryByText(/No paid model|limits are likely/)).toBeNull();
    });

    it("drops the notice of a failed read once a later one works", async () => {
        rpc.DreamAllPlanCommand.mockRejectedValueOnce(new Error("offline"));
        render(() => <DreamPassControls agents={[]} secondModel={true} onQueued={() => {}} />);
        const failed = /Couldn't work out what All agents would do/;
        expect(await screen.findByText(failed)).toBeTruthy();
        fireEvent.change(screen.getByRole("combobox", { name: "Agent to dream" }), { target: { value: "*all" } });
        await waitFor(() => expect(screen.queryByText(failed)).toBeNull());
    });

    it("Dream now queues them all, then shows how far they got, and Stop ends the waiting ones", async () => {
        rpc.DreamAllCommand.mockResolvedValue({ count: 3 });
        chooseAll();
        await screen.findByText("3 agents have something new to dream about.");
        rpc.DreamAllPlanCommand.mockResolvedValue(plan({ will_dream: 0, left_out: [{ reason: "open", count: 3 }], batch: batch() }));
        fireEvent.click(screen.getByRole("button", { name: "Dream now" }));
        await waitFor(() => expect(rpc.DreamAllCommand).toHaveBeenCalledTimes(1));
        expect(await screen.findByText("Dreaming for all agents: 1 of 3 done.")).toBeTruthy();
        expect(screen.getByRole("progressbar", { name: "Passes of All agents done" }).getAttribute("aria-valuenow")).toBe("1");
        expect(screen.getByText("Stop ends the passes that haven't started. One being worked on finishes.")).toBeTruthy();
        // While they run and nothing more can start, the progress says it all.
        expect(screen.queryByText("No agent has anything new to dream about.")).toBeNull();

        rpc.DreamAllPlanCommand.mockResolvedValue(plan({ batch: batch({ open: 1, queued: 0, stopped: 1, ready: 1 }) }));
        const stop = screen.getByRole("button", { name: "Stop" }) as HTMLButtonElement;
        await waitFor(() => expect(stop.disabled).toBe(false));
        fireEvent.click(stop);
        await waitFor(() => expect(rpc.DreamAllStopCommand).toHaveBeenCalledTimes(1));
        await waitFor(() => expect(screen.queryByRole("button", { name: "Stop" })).toBeNull());
    });

    it("keeps saying why nothing moves while Dreams are off, once", async () => {
        settings.on = false;
        rpc.DreamAllPlanCommand.mockResolvedValue(plan({ dreams_on: false, batch: batch({ open: 3, queued: 3, ready: 0 }) }));
        chooseAll();
        expect(await screen.findByText("Dreaming for all agents: 0 of 3 done.")).toBeTruthy();
        expect(screen.getAllByText("Dreams are off: the passes wait until you turn them on.")).toHaveLength(1);
    });

    it("counts what was left at a limit in the next plan", async () => {
        rpc.DreamAllPlanCommand.mockResolvedValue(plan({ batch: batch({ open: 0, queued: 0, ready: 0, left_at_limit: 3 }) }));
        chooseAll();
        expect(await screen.findByText("3 agents have something new to dream about.")).toBeTruthy();
        expect(screen.getByText("3 passes were left at today's limit. Choose All agents again tomorrow.")).toBeTruthy();
        expect(screen.getByText("All agents: 0 of 3 done.")).toBeTruthy();
    });

    it("rounds a sum of money up to the cent", () => {
        expect([dollars(1), dollars(0.001), dollars(0.75), dollars(0.251)]).toEqual(["$1.00", "$0.01", "$0.75", "$0.26"]);
    });
});
