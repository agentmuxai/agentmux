// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Answering a run that stopped mid-step: the person runs the step again, skips it with what it is taken to have said,
// or cancels the run.

import { cleanup, fireEvent, render, waitFor } from "@solidjs/testing-library";
import { afterEach, describe, expect, it, vi } from "vitest";

const resolve = vi.fn((_req: unknown) => Promise.resolve({ run_id: "r1", action: "" }));

vi.mock("@/app/store/rpc-api", () => ({
    RpcApi: { ResolveDroneRunCommand: (_client: unknown, req: unknown) => resolve(req) },
}));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));

import { DroneRunAnswer } from "./drone-run-answer";

afterEach(() => {
    cleanup();
    resolve.mockClear();
    resolve.mockResolvedValue({ run_id: "r1", action: "" });
});

function mount() {
    const answered = vi.fn();
    const view = render(() => <DroneRunAnswer runId="r1" onAnswered={answered} />);
    const button = (name: string) => [...view.container.querySelectorAll("button")].find((b) => b.textContent?.trim() === name)!;
    return { ...view, answered, press: (name: string) => fireEvent.click(button(name)), button };
}

describe("answering a run that waits", () => {
    it("asks in place before running the step again, and says it may repeat", async () => {
        const a = mount();
        a.press("Run the step again");
        const panel = a.container.querySelector(".ui-confirm-panel")!;
        expect(panel.textContent).toContain("repeats that");
        expect(resolve).not.toHaveBeenCalled();
        a.press("Run again");
        await waitFor(() => expect(resolve).toHaveBeenCalledWith({ run_id: "r1", action: "run_again" }));
        await waitFor(() => expect(a.answered).toHaveBeenCalled());
    });

    it("skips the step with what the person says it said", async () => {
        const a = mount();
        a.press("Skip the step");
        const box = a.container.querySelector("textarea")!;
        fireEvent.input(box, { target: { value: "the file was already sent" } });
        a.press("Skip and carry on");
        await waitFor(() => expect(resolve).toHaveBeenCalledWith({ run_id: "r1", action: "skip", output: "the file was already sent" }));
    });

    it("cancels the run only once confirmed", async () => {
        const a = mount();
        a.press("Cancel the run");
        expect(resolve).not.toHaveBeenCalled();
        a.press("Keep it waiting");
        expect(a.container.querySelector(".ui-confirm-panel")).toBeNull();
        a.press("Cancel the run");
        const panel = a.container.querySelector(".ui-confirm-panel")!;
        fireEvent.click([...panel.querySelectorAll("button")].find((b) => b.textContent?.trim() === "Cancel the run")!);
        await waitFor(() => expect(resolve).toHaveBeenCalledWith({ run_id: "r1", action: "cancel" }));
    });

    it("says why an answer was refused and keeps the choices", async () => {
        resolve.mockRejectedValue(new Error("resolvedronerun: run r1 is not waiting for an answer"));
        const a = mount();
        a.press("Run the step again");
        a.press("Run again");
        await waitFor(() => expect(a.container.querySelector("[role=alert]")?.textContent).toContain("run r1 is not waiting for an answer"));
        expect(a.button("Skip the step")).toBeTruthy();
        expect(a.answered).not.toHaveBeenCalled();
    });
});
