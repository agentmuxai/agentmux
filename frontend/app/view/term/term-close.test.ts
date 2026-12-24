// @vitest-environment jsdom
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { afterEach, describe, expect, it, vi } from "vitest";

import { TermWrap } from "./termwrap";

/** A terminal with the parts `init` and `dispose` touch, and its replay held open until `finishReplay`. */
function aTerminal() {
    let finishReplay = () => {};
    const replay = new Promise<void>((resolve) => (finishReplay = resolve));
    const none = () => ({ dispose: () => {} });
    const spies = {
        replayed: vi.fn(() => replay),
        saved: vi.fn(),
        sized: vi.fn(),
        started: vi.fn(async () => {}),
    };
    const wrap = Object.assign(Object.create(TermWrap.prototype), {
        blockId: "closed-block",
        connectElem: document.createElement("div"),
        terminal: { rows: 24, cols: 80, options: {}, open: () => {}, onData: none, onKey: none, onSelectionChange: none, dispose: () => {} },
        toDispose: [],
        resizeAfterHold: { cancel: () => {} },
        ptySizeTimer: null,
        wedgeTimer: null,
        idleTimer: null,
        thawTimeoutId: null,
        thawStep2TimeoutId: null,
        disposed: false,
        repaintOnCanvasResize: () => {},
        releaseWebglContext: () => {},
        customFit: () => {},
        flushHeldData: () => {},
        loadInitialTerminalData: spies.replayed,
        processAndCacheData: spies.saved,
        sendTermSize: spies.sized,
        resyncController: spies.started,
        startWatch: { stop: () => {} },
        stopFollowingResync: () => {},
    }) as TermWrap;
    return { wrap, spies, finishReplay };
}

describe("a closed terminal", () => {
    afterEach(() => vi.useRealTimers());

    it("stops its idle save, so nothing keeps it", () => {
        vi.useFakeTimers();
        const { wrap, spies } = aTerminal();
        (wrap as any).runProcessIdleTimeout();
        vi.advanceTimersByTime(5000);
        expect(spies.saved).toHaveBeenCalledTimes(1);

        wrap.dispose();
        vi.advanceTimersByTime(20_000);

        expect(spies.saved).toHaveBeenCalledTimes(1);
        expect(vi.getTimerCount()).toBe(0);
    });

    it("closed during the replay gets no size, shell or watchdog", async () => {
        const { wrap, spies, finishReplay } = aTerminal();
        const started = wrap.init();
        await vi.waitFor(() => expect(spies.replayed).toHaveBeenCalled());

        wrap.dispose();
        finishReplay();
        await started;

        expect(spies.started).not.toHaveBeenCalled();
        expect(spies.sized).not.toHaveBeenCalled();
        expect((wrap as any).wedgeTimer).toBeNull();
    });

    it("closed while the font loads replays nothing", async () => {
        const { wrap, spies, finishReplay } = aTerminal();
        const started = wrap.init();

        wrap.dispose();
        finishReplay();
        await started;

        expect(spies.replayed).not.toHaveBeenCalled();
        expect(spies.started).not.toHaveBeenCalled();
    });
});
