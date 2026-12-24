// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** A run that asks about the step AgentMux stopped in is answered where the run is shown. */

import { cleanup, fireEvent, render, screen, waitFor } from "@solidjs/testing-library";
import { afterEach, describe, expect, it, vi } from "vitest";

const resolve = vi.fn();
const runsList = vi.fn();
vi.mock("@/app/store/rpc-api", () => ({
    RpcApi: {
        ResolveDroneRunCommand: (_c: unknown, req: unknown) => resolve(req),
        RunsListCommand: () => runsList(),
    },
}));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
vi.mock("@/app/store/mps", () => ({ onMuxEvent: () => () => {} }));

import { DroneRunAnswer, skipOutput } from "./drone-run-answer";
import { DroneRunsModel } from "./drone-runs-model";

const emptyPage = { runs: [], next_runs: [], has_more: false, paused_all: null, dropped: [], now_ms: 1 };

function mount(): DroneRunsModel {
    resolve.mockResolvedValue({ run_id: "dr1", action: "run_again" });
    runsList.mockResolvedValue(emptyPage);
    const runs = new DroneRunsModel();
    render(() => <DroneRunAnswer runs={runs} runId="dr1" />);
    return runs;
}

afterEach(() => {
    cleanup();
    resolve.mockReset();
    runsList.mockReset();
});

describe("answering a run that asks what to do with its step", () => {
    it("is the person's to answer: agents have the Drone tool, under their own name", () => {
        mount();
        expect(document.querySelector(".drone-runs-answer[data-operator-only][data-operator-item]")).not.toBeNull();
    });

    it("runs the step again, then reads the runs again", async () => {
        mount();
        fireEvent.click(screen.getByRole("button", { name: "Run the step again" }));
        await waitFor(() => expect(resolve).toHaveBeenCalledWith({ run_id: "dr1", action: "run_again" }));
        await waitFor(() => expect(runsList).toHaveBeenCalled());
    });

    it("cancels the run", async () => {
        mount();
        fireEvent.click(screen.getByRole("button", { name: "Cancel the run" }));
        await waitFor(() => expect(resolve).toHaveBeenCalledWith({ run_id: "dr1", action: "cancel" }));
    });

    it("asks what the step is taken to have said before it skips", async () => {
        mount();
        fireEvent.click(screen.getByRole("button", { name: "Skip the step" }));
        expect(resolve).not.toHaveBeenCalled();
        fireEvent.input(screen.getByRole("textbox"), { target: { value: "nothing to report" } });
        fireEvent.click(screen.getByRole("button", { name: "Skip and carry on" }));
        await waitFor(() => expect(resolve).toHaveBeenCalledWith({ run_id: "dr1", action: "skip", output: "nothing to report" }));
    });

    it("leaves the skip form without answering", () => {
        mount();
        fireEvent.click(screen.getByRole("button", { name: "Skip the step" }));
        fireEvent.click(screen.getByRole("button", { name: "Back" }));
        expect(screen.queryByRole("textbox")).toBeNull();
        expect(screen.getByRole("button", { name: "Run the step again" })).toBeInTheDocument();
        expect(resolve).not.toHaveBeenCalled();
    });

    it("says why an answer was refused", async () => {
        mount();
        resolve.mockRejectedValue(new Error("resolvedronerun: run dr1 is not waiting for an answer"));
        fireEvent.click(screen.getByRole("button", { name: "Run the step again" }));
        await waitFor(() => expect(screen.getByRole("alert")).toHaveTextContent("run dr1 is not waiting for an answer"));
        expect(screen.getByRole("alert").textContent).not.toContain("resolvedronerun");
    });

    it("hands an object or a list over as one, and anything else as typed", () => {
        expect(skipOutput('{"ok":true}')).toEqual({ ok: true });
        expect(skipOutput("[1,2]")).toEqual([1, 2]);
        expect(skipOutput("42")).toBe("42");
        expect(skipOutput("not { json")).toBe("not { json");
        expect(skipOutput("")).toBe("");
    });
});
