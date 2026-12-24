// @vitest-environment jsdom
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { createRoot, createSignal } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const resyncRpc = vi.hoisted(() => vi.fn());
vi.mock("@/app/store/rpc-api", () => ({ RpcApi: { ControllerResyncCommand: resyncRpc } }));

import { createTermStartProblem, TERM_START_SLOW_MS, TermStartWatch, type TermStartProblem } from "./term-start";
import { TermWrap } from "./termwrap";

/** A terminal with the parts `resyncController` touches. */
function aTerminal(report: (problem: TermStartProblem | null) => void) {
    return Object.assign(Object.create(TermWrap.prototype), {
        blockId: "starting-block",
        terminal: { rows: 24, cols: 80 },
        startWatch: new TermStartWatch(report),
    }) as TermWrap;
}

/** A request answered when the test says so. */
function aRequest() {
    let answer = () => {};
    let fail = (_e: Error) => {};
    const reply = new Promise<void>((resolve, reject) => {
        answer = () => resolve();
        fail = reject;
    });
    return { reply, answer, fail };
}

describe("a terminal that doesn't start", () => {
    const report = vi.fn();
    const last = () => report.mock.calls.at(-1)?.[0];

    beforeEach(() => {
        vi.useFakeTimers();
        report.mockClear();
        resyncRpc.mockReset();
    });
    afterEach(() => vi.useRealTimers());

    it("says why the start failed, and clears it when a retry works", async () => {
        const term = aTerminal(report);
        resyncRpc.mockRejectedValueOnce(new Error("failed to spawn command: no such file"));

        await term.resyncController("init");
        expect(last()).toEqual({ kind: "failed", message: "failed to spawn command: no such file" });

        resyncRpc.mockResolvedValueOnce(undefined);
        await term.resyncController("retry");
        expect(last()).toBeNull();
        // A plain resync: it starts a shell that isn't running and leaves a running one alone.
        expect(resyncRpc.mock.calls[1][1]).not.toHaveProperty("forcerestart");
    });

    it("says nothing when a shell the person ended is left ended", async () => {
        const term = aTerminal(report);
        resyncRpc.mockRejectedValueOnce(new Error("resync_controller: controller already exited (respawn suppressed)"));

        await term.resyncController("page reconnected", { norespawn: true });
        expect(last()).toBeNull();
    });

    it("is forgotten once the shell is reported running, however it was started", () => {
        const [status, setStatus] = createSignal("done");
        const { problem, setProblem, dispose } = createRoot((dispose) => {
            const [problem, setProblem] = createTermStartProblem(status);
            return { problem, setProblem, dispose };
        });
        setProblem({ kind: "failed", message: "no such shell" });
        expect(problem()).not.toBeNull();
        setStatus("running");
        expect(problem()).toBeNull();
        dispose();
    });

    it("says it hasn't started when no answer comes in time, until one does", async () => {
        const term = aTerminal(report);
        const request = aRequest();
        resyncRpc.mockReturnValueOnce(request.reply);

        const asked = term.resyncController("init");
        await vi.advanceTimersByTimeAsync(TERM_START_SLOW_MS - 1);
        expect(last()).toBeNull();
        await vi.advanceTimersByTimeAsync(1);
        expect(last()).toEqual({ kind: "slow" });

        request.answer();
        await asked;
        expect(last()).toBeNull();
    });

    it("an answer to an older request, or to a closed terminal, says nothing", async () => {
        const watch = new TermStartWatch(report);
        const older = aRequest();
        const first = watch.run(() => older.reply).catch(() => {});
        await watch.run(() => Promise.resolve());
        report.mockClear();
        older.fail(new Error("late"));
        await first;
        expect(report).not.toHaveBeenCalled();

        const pending = aRequest();
        void watch.run(() => pending.reply);
        watch.stop();
        report.mockClear();
        await vi.advanceTimersByTimeAsync(TERM_START_SLOW_MS * 2);
        expect(report).not.toHaveBeenCalled();
    });
});
