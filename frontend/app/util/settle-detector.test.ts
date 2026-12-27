// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** Unit tests for scheduleOnSettle quiet detection, hard cap fallback, and cancellation. */

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { scheduleOnSettle } from "./settle-detector";

describe("scheduleOnSettle", () => {
    let origPerformanceObserver: typeof PerformanceObserver | undefined;
    let origRequestAnimationFrame: typeof requestAnimationFrame;
    let origCancelAnimationFrame: typeof cancelAnimationFrame;
    let rafCallbacks: ((time: number) => void)[];
    let currentTime: number;

    beforeEach(() => {
        vi.useFakeTimers();
        currentTime = 1000;
        vi.spyOn(performance, "now").mockImplementation(() => currentTime);

        rafCallbacks = [];
        origRequestAnimationFrame = globalThis.requestAnimationFrame;
        origCancelAnimationFrame = globalThis.cancelAnimationFrame;
        globalThis.requestAnimationFrame = vi.fn((cb: FrameRequestCallback) => {
            rafCallbacks.push(cb);
            return rafCallbacks.length;
        });
        globalThis.cancelAnimationFrame = vi.fn();

        origPerformanceObserver = globalThis.PerformanceObserver;
    });

    afterEach(() => {
        vi.useRealTimers();
        vi.restoreAllMocks();
        globalThis.requestAnimationFrame = origRequestAnimationFrame;
        globalThis.cancelAnimationFrame = origCancelAnimationFrame;
        globalThis.PerformanceObserver = origPerformanceObserver;
    });

    function flushRaf() {
        const cbs = [...rafCallbacks];
        rafCallbacks = [];
        for (const cb of cbs) cb(currentTime);
    }

    describe("when PerformanceObserver is unavailable or throws", () => {
        it("falls back to hard cap timer and fires onSettled after maxMs with hitCap=true", () => {
            delete (globalThis as Record<string, unknown>).PerformanceObserver;

            const onSettled = vi.fn();
            scheduleOnSettle(onSettled, { maxMs: 500 });

            expect(onSettled).not.toHaveBeenCalled();

            vi.advanceTimersByTime(499);
            expect(onSettled).not.toHaveBeenCalled();

            vi.advanceTimersByTime(1);
            expect(onSettled).toHaveBeenCalledWith({ hitCap: true, elapsedMs: 500 });
        });

        it("uses default 800ms maxMs when opts is omitted in fallback mode", () => {
            delete (globalThis as Record<string, unknown>).PerformanceObserver;

            const onSettled = vi.fn();
            scheduleOnSettle(onSettled);

            vi.advanceTimersByTime(799);
            expect(onSettled).not.toHaveBeenCalled();

            vi.advanceTimersByTime(1);
            expect(onSettled).toHaveBeenCalledWith({ hitCap: true, elapsedMs: 800 });
        });

        it("does not call onSettled if cancelled before fallback timeout expires", () => {
            delete (globalThis as Record<string, unknown>).PerformanceObserver;

            const onSettled = vi.fn();
            const cancel = scheduleOnSettle(onSettled, { maxMs: 400 });

            expect(vi.getTimerCount()).toBe(1);
            vi.advanceTimersByTime(200);
            cancel();
            expect(vi.getTimerCount()).toBe(0);

            vi.advanceTimersByTime(300);
            expect(onSettled).not.toHaveBeenCalled();
        });

        it("falls back to hard cap timer when observer.observe throws", () => {
            class ThrowingObserver {
                observe() {
                    throw new Error("longtask not supported");
                }
                disconnect() {}
            }
            // @ts-expect-error mock observer
            globalThis.PerformanceObserver = ThrowingObserver;

            const onSettled = vi.fn();
            scheduleOnSettle(onSettled, { maxMs: 300 });

            vi.advanceTimersByTime(300);
            expect(onSettled).toHaveBeenCalledWith({ hitCap: true, elapsedMs: 300 });
        });
    });

    describe("when PerformanceObserver is available", () => {
        let observerCallback: (list: PerformanceObserverEntryList) => void;
        let disconnectMock: ReturnType<typeof vi.fn>;
        let observeMock: ReturnType<typeof vi.fn>;

        beforeEach(() => {
            disconnectMock = vi.fn();
            observeMock = vi.fn();
            class MockObserver {
                constructor(cb: (list: PerformanceObserverEntryList) => void) {
                    observerCallback = cb;
                }
                observe = observeMock;
                disconnect = disconnectMock;
            }
            // @ts-expect-error mock PerformanceObserver
            globalThis.PerformanceObserver = MockObserver;
        });

        it("observes longtask entryTypes and settles when quiet for settleMs", () => {
            const onSettled = vi.fn();
            scheduleOnSettle(onSettled, { settleMs: 80, maxMs: 800 });

            expect(observeMock).toHaveBeenCalledWith({ entryTypes: ["longtask"] });

            // Initial frame before settleMs: not settled
            currentTime += 40;
            flushRaf();
            expect(onSettled).not.toHaveBeenCalled();

            // Advance past settleMs (80ms)
            currentTime += 40; // now 80ms since lastBusyAt
            flushRaf();
            expect(onSettled).toHaveBeenCalledWith({ hitCap: false, elapsedMs: 80 });
            expect(disconnectMock).toHaveBeenCalled();
        });

        it("uses default 80ms settleMs and 800ms maxMs when options omitted", () => {
            const onSettled = vi.fn();
            scheduleOnSettle(onSettled);

            currentTime += 80;
            flushRaf();
            expect(onSettled).toHaveBeenCalledWith({ hitCap: false, elapsedMs: 80 });
        });

        it("delays settling when longtask with duration > 50 occurs", () => {
            const onSettled = vi.fn();
            scheduleOnSettle(onSettled, { settleMs: 80, maxMs: 800 });

            // At 60ms, a longtask of 60ms arrives
            currentTime = 1060;
            observerCallback({
                getEntries: () => [{ duration: 60 } as PerformanceEntry],
            } as PerformanceObserverEntryList);

            // Tick at 1070ms (only 10ms since busy): not settled
            currentTime = 1070;
            flushRaf();
            expect(onSettled).not.toHaveBeenCalled();

            // Ignore entries with duration <= 50 (e.g. exactly 50 does not reset lastBusyAt)
            currentTime = 1100;
            observerCallback({
                getEntries: () => [{ duration: 50 } as PerformanceEntry],
            } as PerformanceObserverEntryList);

            // Tick at 1140ms (80ms since busy at 1060ms): settled
            currentTime = 1140;
            flushRaf();
            expect(onSettled).toHaveBeenCalledWith({ hitCap: false, elapsedMs: 140 });
        });

        it("fires with hitCap=true when maxMs is exceeded before settle window is reached", () => {
            const onSettled = vi.fn();
            scheduleOnSettle(onSettled, { settleMs: 100, maxMs: 500 });

            // Keep triggering longtasks so quiet window is never reached
            currentTime = 1450;
            observerCallback({
                getEntries: () => [{ duration: 80 } as PerformanceEntry],
            } as PerformanceObserverEntryList);

            // Time hits maxMs (500ms elapsed)
            currentTime = 1500;
            flushRaf();
            expect(onSettled).toHaveBeenCalledWith({ hitCap: true, elapsedMs: 500 });
            expect(disconnectMock).toHaveBeenCalled();
        });

        it("stops ticking and disconnects observer when cancelled", () => {
            const onSettled = vi.fn();
            const cancel = scheduleOnSettle(onSettled, { settleMs: 80, maxMs: 800 });

            currentTime += 40;
            cancel();
            expect(disconnectMock).toHaveBeenCalled();

            currentTime += 100;
            flushRaf();
            expect(onSettled).not.toHaveBeenCalled();
        });
    });
});
