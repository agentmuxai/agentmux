// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Answering a run that stopped mid-step: the person runs the step again, skips it with what it is taken to have said,
// or cancels the run.

import { cleanup, fireEvent, render, waitFor } from "@solidjs/testing-library";
import { createSignal } from "solid-js";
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

const stopped = (step: string) => `block ${step} was running when the run stopped and it has effects, so it may already have done its work`;

function mount() {
    const answered = vi.fn();
    const [reason, setReason] = createSignal(stopped("send"));
    const view = render(() => <DroneRunAnswer runId="r1" reason={reason()} onAnswered={answered} />);
    const button = (name: string) => [...view.container.querySelectorAll("button")].find((b) => b.textContent?.trim() === name)!;
    return { ...view, answered, setReason, press: (name: string) => fireEvent.click(button(name)), button };
}

describe("answering a run that waits", () => {
    it("asks in place before running the step again, and says it may repeat", async () => {
        const a = mount();
        a.press("Run the step again");
        const panel = a.container.querySelector(".ui-confirm-panel")!;
        expect(panel.textContent).toContain("repeats that");
        expect(resolve).not.toHaveBeenCalled();
        a.press("Run again");
        await waitFor(() => expect(resolve).toHaveBeenCalledWith({ run_id: "r1", action: "run_again", block_id: "send" }));
        await waitFor(() => expect(a.answered).toHaveBeenCalled());
    });

    it("skips the step with what the person says it said", async () => {
        const a = mount();
        a.press("Skip the step");
        const box = a.container.querySelector("textarea")!;
        fireEvent.input(box, { target: { value: "the file was already sent" } });
        a.press("Skip and carry on");
        await waitFor(() => expect(resolve).toHaveBeenCalledWith({ run_id: "r1", action: "skip", block_id: "send", output: "the file was already sent" }));
    });

    // Over whatever choices the panel offers, so that another one cannot be left out.
    it("makes every answer the person's to confirm", () => {
        const a = mount();
        const choices = () => [...a.container.querySelectorAll(".drone-run-answer-choices button")].map((b) => b.textContent!.trim());
        const offered = choices();
        expect(offered).toEqual(["Run the step again", "Skip the step", "Cancel the run"]);
        for (const choice of offered) {
            a.press(choice);
            const controls = [...a.container.querySelectorAll("button, textarea, input, select")];
            expect(controls.length).toBeGreaterThan(1);
            const open = controls.filter((el) => !el.closest("[data-operator-only]")).map((el) => el.outerHTML);
            expect(open, choice).toEqual([]);
            a.press("Keep it waiting");
        }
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
        await waitFor(() => expect(resolve).toHaveBeenCalledWith({ run_id: "r1", action: "cancel", block_id: "send" }));
    });

    it("says why an answer was refused and keeps the choices", async () => {
        resolve.mockRejectedValue(new Error("resolvedronerun: run r1 is not waiting for an answer"));
        const a = mount();
        a.press("Run the step again");
        a.press("Run again");
        await waitFor(() => expect(a.container.querySelector("[role=alert]")?.textContent).toContain("run r1 is not waiting for an answer"));
        expect(a.button("Skip the step")).toBeTruthy();
        // The run is read again, so a question that moved on is shown.
        expect(a.answered).toHaveBeenCalled();
    });

    it("drops a choice made for one step when the run asks about another", () => {
        const a = mount();
        expect(a.container.textContent).toContain("Waiting on step send");
        a.press("Run the step again");
        a.setReason(stopped("post"));
        expect(a.container.querySelector(".ui-confirm-panel")).toBeNull();
        expect(a.container.textContent).toContain("Waiting on step post");
        expect(resolve).not.toHaveBeenCalled();
    });

    it("offers no answer for a step until it knows which one is waiting", () => {
        const a = mount();
        a.setReason("");
        expect((a.button("Run the step again") as HTMLButtonElement).disabled).toBe(true);
        expect((a.button("Skip the step") as HTMLButtonElement).disabled).toBe(true);
        expect((a.button("Cancel the run") as HTMLButtonElement).disabled).toBe(false);
    });
});
