// @vitest-environment jsdom
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const resyncRpc = vi.hoisted(() => vi.fn());
vi.mock("@/app/store/rpc-api", () => ({ RpcApi: { ControllerResyncCommand: resyncRpc } }));

import { TERM_START_SLOW_MS, TermStartWatch, type TermStartProblem } from "./term-start";
import { TermViewModel } from "./termViewModel";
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
        expect(report).not.toHaveBeenCalled();
    });

    it("keeps a failure shown when a reconnect finds the shell left ended", async () => {
        const term = aTerminal(report);
        resyncRpc.mockRejectedValueOnce(new Error("failed to spawn command: no such file"));
        await term.resyncController("init");
        resyncRpc.mockRejectedValueOnce(new Error("resync_controller: controller already exited (respawn suppressed)"));

        await term.resyncController("page reconnected", { norespawn: true });

        expect(last()).toMatchObject({ kind: "failed" });
    });

    it("still says why a start failed when a reconnect was sent while it was waiting", async () => {
        const term = aTerminal(report);
        const start = aRequest();
        const reconnect = aRequest();
        resyncRpc.mockReturnValueOnce(start.reply).mockReturnValueOnce(reconnect.reply);
        const first = term.resyncController("init");
        const second = term.resyncController("page reconnected", { norespawn: true });

        start.fail(new Error("failed to spawn command: no such file"));
        await first;
        reconnect.fail(new Error("resync_controller: controller already exited (respawn suppressed)"));
        await second;

        expect(last()).toEqual({ kind: "failed", message: "failed to spawn command: no such file" });
    });

    it("stops saying it hasn't started once a reconnect is answered, though the start's own reply never comes", async () => {
        const term = aTerminal(report);
        resyncRpc.mockReturnValueOnce(aRequest().reply).mockResolvedValueOnce(undefined);
        void term.resyncController("init");

        await term.resyncController("page reconnected", { norespawn: true });
        await vi.advanceTimersByTimeAsync(TERM_START_SLOW_MS * 2);

        expect(last()).toBeNull();
    });

    it("still says why when a start fails after a reconnect was answered", async () => {
        const term = aTerminal(report);
        const start = aRequest();
        resyncRpc.mockReturnValueOnce(start.reply).mockResolvedValueOnce(undefined);
        const first = term.resyncController("init");
        await term.resyncController("page reconnected", { norespawn: true });

        start.fail(new Error("failed to spawn command: no such file"));
        await first;

        expect(last()).toEqual({ kind: "failed", message: "failed to spawn command: no such file" });
    });

    it("clears a failure when the header's restart works", async () => {
        const term = aTerminal(report);
        resyncRpc.mockRejectedValueOnce(new Error("failed to spawn command: no such file"));
        await term.resyncController("init");
        resyncRpc.mockResolvedValueOnce(undefined);
        const model = Object.assign(Object.create(TermViewModel.prototype), {
            blockId: "starting-block",
            termRef: { current: term },
            isRestarting: () => false,
            triggerRestartAtom: () => {},
        }) as TermViewModel;

        model.forceRestartController();
        await vi.advanceTimersByTimeAsync(0);

        expect(last()).toBeNull();
        expect(resyncRpc.mock.calls[1][1]).toMatchObject({ forcerestart: true });
    });

    /** The pane's model with its shell in `status`, and Enter pressed in its terminal. */
    async function pressEnter(term: TermWrap, status: string) {
        const model = Object.assign(Object.create(TermViewModel.prototype), {
            blockId: "starting-block",
            termRef: { current: term },
            shellProcStatus: () => status,
        }) as TermViewModel;
        const event = new KeyboardEvent("keydown", { key: "Enter", code: "Enter", cancelable: true });
        const toShell = model.handleTerminalKeydown(event);
        await vi.advanceTimersByTimeAsync(0);
        return { toShell, prevented: event.defaultPrevented };
    }

    it("retries on Enter after a failed start, the Retry button being out of the keyboard's reach", async () => {
        const term = aTerminal(report);
        resyncRpc.mockRejectedValueOnce(new Error("connection is not available"));
        await term.resyncController("init");
        resyncRpc.mockResolvedValueOnce(undefined);

        expect(await pressEnter(term, "init")).toEqual({ toShell: false, prevented: true });

        expect(resyncRpc.mock.calls[1][1]).not.toHaveProperty("forcerestart");
        expect(last()).toBeNull();
    });

    it("leaves Enter to a shell that is running, whatever the notice says", async () => {
        const term = aTerminal(report);
        resyncRpc.mockRejectedValueOnce(new Error("request timed out"));
        await term.resyncController("page reconnected");

        expect((await pressEnter(term, "running")).toShell).toBe(true);
        expect(resyncRpc).toHaveBeenCalledTimes(1);
    });

    it("leaves Enter alone while a start is only slow to answer", async () => {
        const term = aTerminal(report);
        resyncRpc.mockReturnValueOnce(aRequest().reply);
        void term.resyncController("init");
        await vi.advanceTimersByTimeAsync(TERM_START_SLOW_MS);

        expect((await pressEnter(term, "init")).toShell).toBe(true);
        expect(resyncRpc).toHaveBeenCalledTimes(1);
    });

    it("says it hasn't started when no answer comes in time, until one does", async () => {
        const term = aTerminal(report);
        const request = aRequest();
        resyncRpc.mockReturnValueOnce(request.reply);

        const asked = term.resyncController("init");
        await vi.advanceTimersByTimeAsync(TERM_START_SLOW_MS - 1);
        expect(report).not.toHaveBeenCalled();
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
