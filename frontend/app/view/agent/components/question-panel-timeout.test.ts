// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
// @vitest-environment jsdom

import { createRoot, createSignal } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const readableMock = vi.hoisted(() => ({
    fitQuestion: vi.fn(() => true),
}));

vi.mock("./question-panel-readable", () => ({
    fitQuestion: readableMock.fitQuestion,
}));

vi.mock("@/app/store/global", () => ({
    MOS: {
        getMuxObjectAtom: vi.fn(() => () => ({ meta: {} })),
    },
}));

vi.mock("@/app/store/services", () => ({
    ObjectService: {
        UpdateObjectMeta: vi.fn().mockResolvedValue(undefined),
    },
}));

const timerSpies = vi.hoisted(() => ({
    startQuestionTimer: vi.fn(),
    endQuestionTimer: vi.fn(),
    holdQuestionTimer: vi.fn(),
    releaseQuestionTimer: vi.fn(),
    reconcileQuestionTimer: vi.fn(),
}));

vi.mock("@/app/store/question-timer", async (importOriginal) => {
    const actual = await importOriginal<typeof import("@/app/store/question-timer")>();
    return {
        ...actual,
        startQuestionTimer: vi.fn((...args: Parameters<typeof actual.startQuestionTimer>) => {
            timerSpies.startQuestionTimer(...args);
            return actual.startQuestionTimer(...args);
        }),
        endQuestionTimer: vi.fn((...args: Parameters<typeof actual.endQuestionTimer>) => {
            timerSpies.endQuestionTimer(...args);
            return actual.endQuestionTimer(...args);
        }),
        holdQuestionTimer: vi.fn((...args: Parameters<typeof actual.holdQuestionTimer>) => {
            timerSpies.holdQuestionTimer(...args);
            return actual.holdQuestionTimer(...args);
        }),
        releaseQuestionTimer: vi.fn((...args: Parameters<typeof actual.releaseQuestionTimer>) => {
            timerSpies.releaseQuestionTimer(...args);
            return actual.releaseQuestionTimer(...args);
        }),
        reconcileQuestionTimer: vi.fn((...args: Parameters<typeof actual.reconcileQuestionTimer>) => {
            timerSpies.reconcileQuestionTimer(...args);
            return actual.reconcileQuestionTimer(...args);
        }),
    };
});

import { setLastInputForTests } from "@/app/store/last-input";
import { questionTimer, resetQuestionTimersForTests } from "@/app/store/question-timer";
import type { AskUserQuestionRequest } from "../../../agent-model/types";
import type { QuestionAnswers } from "./question-panel-answers";
import type { RecommendedActions } from "./question-panel-recommended";
import type { QuestionState } from "./question-panel-state";
import { useQuestionTimeout } from "./question-panel-timeout";

const flushMicrotasks = () => new Promise<void>((resolve) => queueMicrotask(resolve));

describe("question-panel-timeout", () => {
    let mockResizeObserver: {
        observe: ReturnType<typeof vi.fn>;
        disconnect: ReturnType<typeof vi.fn>;
        unobserve: ReturnType<typeof vi.fn>;
    };
    let lastROCallback: ResizeObserverCallback | undefined;

    beforeEach(() => {
        vi.useRealTimers();
        vi.useFakeTimers();
        resetQuestionTimersForTests();
        vi.clearAllMocks();
        readableMock.fitQuestion.mockReturnValue(true);
        setLastInputForTests(10_000); // 10s ago, attended by default
        lastROCallback = undefined;

        mockResizeObserver = {
            observe: vi.fn(),
            disconnect: vi.fn(),
            unobserve: vi.fn(),
        };
        class MockRO {
            constructor(cb: ResizeObserverCallback) {
                lastROCallback = cb;
            }
            observe = mockResizeObserver.observe;
            disconnect = mockResizeObserver.disconnect;
            unobserve = mockResizeObserver.unobserve;
        }
        vi.stubGlobal("ResizeObserver", MockRO);
    });

    afterEach(() => {
        resetQuestionTimersForTests();
        vi.useRealTimers();
        vi.unstubAllGlobals();
    });

    function setup(overrides: {
        id?: string | null;
        mayAutoAnswer?: (id: string) => boolean;
        autoTimeoutMs?: number;
        blockId?: string;
        dataShort?: boolean;
        withParent?: boolean;
        noEl?: boolean;
    } = {}) {
        const [req, setReq] = createSignal<AskUserQuestionRequest | null>(
            overrides.id !== null
                ? ({ tool_use_id: overrides.id ?? "q1", questions: [] } as unknown as AskUserQuestionRequest)
                : null
        );

        let rootEl: HTMLElement | undefined = undefined;
        if (!overrides.noEl) {
            rootEl = document.createElement("div");
            if (overrides.dataShort) rootEl.setAttribute("data-short", "");
            if (overrides.withParent) {
                const parent = document.createElement("div");
                parent.appendChild(rootEl);
            }
        }

        const state: QuestionState = {
            props: {
                pending: () => [],
                mayAutoAnswer: overrides.mayAutoAnswer,
                onCancel: vi.fn(),
                blockId: overrides.blockId,
            } as unknown as QuestionState["props"],
            head: () => null,
            queueDepth: () => 1,
            request: req,
            autoTimeoutMs: () => overrides.autoTimeoutMs ?? 30_000,
            state: () => [],
            setState: vi.fn(),
            timerKey: overrides.blockId ?? "test-timer-key",
            publish: overrides.blockId !== undefined,
            countdown: () => null,
            rootEl,
        };

        const answers: QuestionAnswers = {
            submit: vi.fn(),
        } as unknown as QuestionAnswers;

        const recommended: RecommendedActions = {
            applyRecommendedDefaults: vi.fn(() => ({ selected: ["rec-opt"] })),
        } as unknown as RecommendedActions;

        return { state, answers, recommended, setReq, rootEl };
    }

    it("starts countdown timer for head question and submits defaults upon expiration", async () => {
        let timeout!: ReturnType<typeof useQuestionTimeout>;
        const env = setup({ id: "q-test-1", autoTimeoutMs: 30_000 });

        const dispose = createRoot((d) => {
            timeout = useQuestionTimeout(env.state, env.answers, env.recommended);
            return d;
        });

        await flushMicrotasks();

        expect(timeout.waits()).toBe(false);
        expect(timeout.short()).toBe(false);
        expect(timerSpies.startQuestionTimer).toHaveBeenCalledWith(
            "test-timer-key",
            expect.objectContaining({ durationMs: 30_000, publish: false })
        );

        const timer = questionTimer("test-timer-key");
        expect(timer?.kind).toBe("counting");

        // Advance timers by durationMs
        await vi.advanceTimersByTimeAsync(30_000);

        expect(env.answers.submit).toHaveBeenCalledWith({ selected: ["rec-opt"] }, 30_000);
        dispose();
    });

    it("restarts countdown when head question swaps to a new question", async () => {
        let timeout!: ReturnType<typeof useQuestionTimeout>;
        const env = setup({ id: "q1", autoTimeoutMs: 20_000 });

        const dispose = createRoot((d) => {
            timeout = useQuestionTimeout(env.state, env.answers, env.recommended);
            return d;
        });

        await flushMicrotasks();
        expect(timerSpies.startQuestionTimer).toHaveBeenCalledTimes(1);

        // Advance time partially
        await vi.advanceTimersByTimeAsync(10_000);
        expect(env.answers.submit).not.toHaveBeenCalled();

        // Swap to question 2
        env.setReq({ tool_use_id: "q2", questions: [] } as unknown as AskUserQuestionRequest);
        await flushMicrotasks();

        expect(timerSpies.startQuestionTimer).toHaveBeenCalledTimes(2);

        // Advancing another 10_000 ms (total 20s from start) does not expire q2 (q2 has fresh 20s)
        await vi.advanceTimersByTimeAsync(10_000);
        expect(env.answers.submit).not.toHaveBeenCalled();

        // Advancing remaining 10_000 ms expires q2
        await vi.advanceTimersByTimeAsync(10_000);
        expect(env.answers.submit).toHaveBeenCalledTimes(1);

        dispose();
    });

    it("respects mayAutoAnswer gate returning false by ending timer", async () => {
        let timeout!: ReturnType<typeof useQuestionTimeout>;
        const env = setup({
            id: "q-manual",
            mayAutoAnswer: (id) => id !== "q-manual",
            autoTimeoutMs: 30_000,
        });

        const dispose = createRoot((d) => {
            timeout = useQuestionTimeout(env.state, env.answers, env.recommended);
            return d;
        });

        await flushMicrotasks();

        expect(timeout.waits()).toBe(false);
        expect(timerSpies.startQuestionTimer).not.toHaveBeenCalled();
        expect(timerSpies.endQuestionTimer).toHaveBeenCalledWith("test-timer-key", { publish: false });

        await vi.advanceTimersByTimeAsync(40_000);
        expect(env.answers.submit).not.toHaveBeenCalled();

        dispose();
    });

    it("holds countdown when window is unread and someone is here", async () => {
        readableMock.fitQuestion.mockReturnValue(false); // unread
        setLastInputForTests(30_000); // 30s ago (< 120_000 ms, person is here)

        let timeout!: ReturnType<typeof useQuestionTimeout>;
        const env = setup({ id: "q-hold", autoTimeoutMs: 30_000 });

        const dispose = createRoot((d) => {
            timeout = useQuestionTimeout(env.state, env.answers, env.recommended);
            return d;
        });

        await flushMicrotasks();

        expect(timeout.waits()).toBe(true);
        expect(timerSpies.holdQuestionTimer).toHaveBeenCalledWith("q-hold", true);
        expect(timerSpies.endQuestionTimer).toHaveBeenCalledWith("test-timer-key", { publish: false });
        expect(questionTimer("test-timer-key")).toBeNull();

        // Advance time: timer is held, submit must not fire
        await vi.advanceTimersByTimeAsync(60_000);
        expect(env.answers.submit).not.toHaveBeenCalled();

        // Now panel becomes readable and user scrolls
        timerSpies.startQuestionTimer.mockClear();
        readableMock.fitQuestion.mockReturnValue(true);
        env.rootEl!.dispatchEvent(new Event("scroll"));
        await flushMicrotasks();

        expect(timeout.waits()).toBe(false);
        expect(timerSpies.startQuestionTimer).toHaveBeenCalledWith("test-timer-key", expect.anything());

        // Now countdown runs and expires
        await vi.advanceTimersByTimeAsync(30_000);
        expect(env.answers.submit).toHaveBeenCalledTimes(1);

        dispose();
    });

    it("does not hold countdown when unread but person is unattended at exactly PERSON_HERE_MS", async () => {
        readableMock.fitQuestion.mockReturnValue(false); // unread
        setLastInputForTests(120_000); // exactly PERSON_HERE_MS (120_000 ms -> unattended)

        let timeout!: ReturnType<typeof useQuestionTimeout>;
        const env = setup({ id: "q-unattended", autoTimeoutMs: 15_000 });

        const dispose = createRoot((d) => {
            timeout = useQuestionTimeout(env.state, env.answers, env.recommended);
            return d;
        });

        await flushMicrotasks();

        // At 120_000 ms, msSinceLastInput() < PERSON_HERE_MS is false, so unread is false!
        expect(timeout.waits()).toBe(false);
        expect(timerSpies.startQuestionTimer).toHaveBeenCalled();

        await vi.advanceTimersByTimeAsync(15_000);
        expect(env.answers.submit).toHaveBeenCalledWith({ selected: ["rec-opt"] }, 15_000);

        dispose();
    });

    it("re-checks readability at zero and suppresses submission if still unread and person is here", async () => {
        let timeout!: ReturnType<typeof useQuestionTimeout>;
        const env = setup({ id: "q-recheck", autoTimeoutMs: 30_000 });

        const dispose = createRoot((d) => {
            timeout = useQuestionTimeout(env.state, env.answers, env.recommended);
            return d;
        });

        await flushMicrotasks();
        expect(timerSpies.startQuestionTimer).toHaveBeenCalled();

        // Advance 29_999 ms while panel is readable so countdown reaches the zero threshold
        await vi.advanceTimersByTimeAsync(29_999);
        expect(env.answers.submit).not.toHaveBeenCalled();

        // Just before zero, user arrives and panel becomes unread
        readableMock.fitQuestion.mockReturnValue(false);
        setLastInputForTests(5_000); // attended (< PERSON_HERE_MS)

        // Advance the final 1 ms to reach 30_000 ms expiration
        await vi.advanceTimersByTimeAsync(1);

        // look() at zero returned true (unread and attended), so submit was suppressed
        expect(env.answers.submit).not.toHaveBeenCalled();

        dispose();
    });

    it("tracks data-short attribute and falls back to false when rootEl is absent", async () => {
        let timeoutShort!: ReturnType<typeof useQuestionTimeout>;
        const envShort = setup({ id: "q-short", dataShort: true });

        const disposeShort = createRoot((d) => {
            timeoutShort = useQuestionTimeout(envShort.state, envShort.answers, envShort.recommended);
            return d;
        });

        await flushMicrotasks();
        expect(timeoutShort.short()).toBe(true);
        disposeShort();

        let timeoutNoEl!: ReturnType<typeof useQuestionTimeout>;
        const envNoEl = setup({ id: "q-no-el", noEl: true, autoTimeoutMs: 10_000 });

        const disposeNoEl = createRoot((d) => {
            timeoutNoEl = useQuestionTimeout(envNoEl.state, envNoEl.answers, envNoEl.recommended);
            return d;
        });

        await flushMicrotasks();
        // Advance to expiry so onExpire calls look() with undefined rootEl
        await vi.advanceTimersByTimeAsync(10_000);

        expect(timeoutNoEl.short()).toStrictEqual(false);
        expect(typeof timeoutNoEl.short()).toBe("boolean");
        disposeNoEl();
    });

    it("does not attach listeners or observers when mounted with null id", async () => {
        const env = setup({ id: null });
        const addEventListenerSpy = vi.spyOn(env.rootEl!, "addEventListener");

        const dispose = createRoot((d) => {
            useQuestionTimeout(env.state, env.answers, env.recommended);
            return d;
        });

        await flushMicrotasks();

        expect(addEventListenerSpy).not.toHaveBeenCalled();
        expect(mockResizeObserver.observe).not.toHaveBeenCalled();

        dispose();
    });

    it("observes rootEl and parentElement with ResizeObserver and binds passive scroll listener", async () => {
        const env = setup({ id: "q-obs", withParent: true });
        const addEventListenerSpy = vi.spyOn(env.rootEl!, "addEventListener");

        const dispose = createRoot((d) => {
            useQuestionTimeout(env.state, env.answers, env.recommended);
            return d;
        });

        await flushMicrotasks();

        expect(addEventListenerSpy).toHaveBeenCalledWith("scroll", expect.any(Function), { passive: true });
        expect(mockResizeObserver.observe).toHaveBeenCalledWith(env.rootEl);
        expect(mockResizeObserver.observe).toHaveBeenCalledWith(env.rootEl!.parentElement);

        dispose();
    });

    it("cancel() stops timer and calls onCancel with tool_use_id when request exists", () => {
        let timeout!: ReturnType<typeof useQuestionTimeout>;
        const env = setup({ id: "q-cancel-target", blockId: "block-cancel-1" });

        const dispose = createRoot((d) => {
            timeout = useQuestionTimeout(env.state, env.answers, env.recommended);
            return d;
        });

        timeout.cancel();

        expect(timerSpies.endQuestionTimer).toHaveBeenCalledWith("block-cancel-1");
        expect(env.state.props.onCancel).toHaveBeenCalledWith("q-cancel-target");

        dispose();
    });

    it("cancel() stops timer but does not call onCancel when request is null", () => {
        let timeout!: ReturnType<typeof useQuestionTimeout>;
        const env = setup({ id: null, blockId: "block-cancel-2" });

        const dispose = createRoot((d) => {
            timeout = useQuestionTimeout(env.state, env.answers, env.recommended);
            return d;
        });

        timeout.cancel();

        expect(timerSpies.endQuestionTimer).toHaveBeenCalledWith("block-cancel-2");
        expect(env.state.props.onCancel).not.toHaveBeenCalled();

        dispose();
    });

    it("cleans up timers, observers, listeners, and held state on unmount", async () => {
        // Mount while unread so holdQuestionTimer("q-cleanup", true) is active
        readableMock.fitQuestion.mockReturnValue(false);
        setLastInputForTests(10_000);

        const env = setup({ id: "q-cleanup", blockId: "block-cleanup" });
        const removeEventListenerSpy = vi.spyOn(env.rootEl!, "removeEventListener");

        const dispose = createRoot((d) => {
            useQuestionTimeout(env.state, env.answers, env.recommended);
            return d;
        });

        await flushMicrotasks();
        expect(timerSpies.holdQuestionTimer).toHaveBeenCalledWith("q-cleanup", true);

        // Clear spy before dispose so we strictly assert onCleanup's holdQuestionTimer(id, false)
        timerSpies.holdQuestionTimer.mockClear();

        dispose();

        expect(timerSpies.releaseQuestionTimer).toHaveBeenCalledWith("block-cleanup");
        expect(timerSpies.holdQuestionTimer).toHaveBeenCalledWith("q-cleanup", false);
        expect(mockResizeObserver.disconnect).toHaveBeenCalled();
        expect(removeEventListenerSpy).toHaveBeenCalledWith("scroll", expect.any(Function));
    });

    it("cleans up safely when unmounted before queueMicrotask fires", async () => {
        const env = setup({ id: "q-early-unmount" });
        const addEventListenerSpy = vi.spyOn(env.rootEl!, "addEventListener");

        const dispose = createRoot((d) => {
            useQuestionTimeout(env.state, env.answers, env.recommended);
            return d;
        });

        // Unmount synchronously before flushing microtasks
        dispose();
        await flushMicrotasks();

        // Listeners and observers should never have been added because gone === true
        expect(addEventListenerSpy).not.toHaveBeenCalled();
        expect(mockResizeObserver.observe).not.toHaveBeenCalled();
    });

    it("does not restart countdown when same question arrives as a new object", async () => {
        let timeout!: ReturnType<typeof useQuestionTimeout>;
        const env = setup({ id: "q1", autoTimeoutMs: 30_000 });

        const dispose = createRoot((d) => {
            timeout = useQuestionTimeout(env.state, env.answers, env.recommended);
            return d;
        });

        await flushMicrotasks();
        expect(timerSpies.startQuestionTimer).toHaveBeenCalledTimes(1);

        // Advance time by 10s
        await vi.advanceTimersByTimeAsync(10_000);
        expect(env.answers.submit).not.toHaveBeenCalled();

        // Pass same tool_use_id as new object reference
        env.setReq({ tool_use_id: "q1", questions: [] } as unknown as AskUserQuestionRequest);
        await flushMicrotasks();

        // startQuestionTimer must NOT have been called again (createMemo cached tool_use_id)
        expect(timerSpies.startQuestionTimer).toHaveBeenCalledTimes(1);

        // Advance remaining 20s (reaches original 30s)
        await vi.advanceTimersByTimeAsync(20_000);
        expect(env.answers.submit).toHaveBeenCalledWith({ selected: ["rec-opt"] }, 30_000);

        dispose();
    });

    it("keeps waits() false when mayAutoAnswer is false even if unreadable and attended", async () => {
        readableMock.fitQuestion.mockReturnValue(false);
        setLastInputForTests(10_000); // attended

        let timeout!: ReturnType<typeof useQuestionTimeout>;
        const env = setup({
            id: "q-no-auto",
            mayAutoAnswer: () => false,
        });

        const dispose = createRoot((d) => {
            timeout = useQuestionTimeout(env.state, env.answers, env.recommended);
            return d;
        });

        await flushMicrotasks();

        // A question that is never answered for the person has no pick to hold
        expect(timeout.waits()).toBe(false);

        dispose();
    });

    it("resumes countdown via 1s interval when unattended person leaves without scrolling or resizing", async () => {
        readableMock.fitQuestion.mockReturnValue(false);
        setLastInputForTests(10_000); // attended

        let timeout!: ReturnType<typeof useQuestionTimeout>;
        const env = setup({ id: "q-leaves", autoTimeoutMs: 10_000 });

        const dispose = createRoot((d) => {
            timeout = useQuestionTimeout(env.state, env.answers, env.recommended);
            return d;
        });

        await flushMicrotasks();
        expect(timeout.waits()).toBe(true);

        // User walks away (> PERSON_HERE_MS)
        setLastInputForTests(150_000);

        // Do NOT scroll or resize; advance 1000ms for interval
        await vi.advanceTimersByTimeAsync(1_000);

        expect(timeout.waits()).toBe(false);
        expect(timerSpies.startQuestionTimer).toHaveBeenCalled();

        await vi.advanceTimersByTimeAsync(10_000);
        expect(env.answers.submit).toHaveBeenCalledWith({ selected: ["rec-opt"] }, 10_000);

        dispose();
    });

    it("batches resize changes to next frame without calling look synchronously inside observer call", async () => {
        const env = setup({ id: "q-resize" });

        const dispose = createRoot((d) => {
            useQuestionTimeout(env.state, env.answers, env.recommended);
            return d;
        });

        await flushMicrotasks();
        readableMock.fitQuestion.mockClear();

        // Trigger ResizeObserver callback twice in the same tick
        lastROCallback!([], {} as ResizeObserver);
        lastROCallback!([], {} as ResizeObserver);

        // Synchronously, look() must NOT have run yet
        expect(readableMock.fitQuestion).not.toHaveBeenCalled();

        // Trigger animation frame
        await vi.advanceTimersByTimeAsync(16);

        // Single batched look at next frame
        expect(readableMock.fitQuestion).toHaveBeenCalledTimes(1);

        dispose();
    });

    it("stops all looks after unmount even if scroll event fires, time passes, or frame was pending", async () => {
        const clearIntervalSpy = vi.spyOn(globalThis, "clearInterval");
        const cancelAnimationFrameSpy = vi.spyOn(globalThis, "cancelAnimationFrame");

        const env = setup({ id: "q-nomore" });

        const dispose = createRoot((d) => {
            useQuestionTimeout(env.state, env.answers, env.recommended);
            return d;
        });

        await flushMicrotasks();

        // Request an animation frame via resize callback
        lastROCallback!([], {} as ResizeObserver);

        readableMock.fitQuestion.mockClear();

        dispose();

        expect(clearIntervalSpy).toHaveBeenCalled();
        expect(cancelAnimationFrameSpy).toHaveBeenCalled();

        // Dispatch scroll on rootEl
        env.rootEl!.dispatchEvent(new Event("scroll"));

        // Advance timers and animation frames
        await vi.advanceTimersByTimeAsync(3_000);

        // fitQuestion must never be called after unmount
        expect(readableMock.fitQuestion).not.toHaveBeenCalled();
    });

    it("does not reconcile timer when publish is false (blockId is undefined)", async () => {
        const env = setup({ id: "q-no-publish", blockId: undefined });

        const dispose = createRoot((d) => {
            useQuestionTimeout(env.state, env.answers, env.recommended);
            return d;
        });

        await flushMicrotasks();

        expect(timerSpies.reconcileQuestionTimer).not.toHaveBeenCalled();

        dispose();
    });

    it("reconciles published timer when publish is enabled", async () => {
        const env = setup({ id: "q-reconcile", blockId: "block-publish-1" });

        const dispose = createRoot((d) => {
            useQuestionTimeout(env.state, env.answers, env.recommended);
            return d;
        });

        await flushMicrotasks();

        expect(timerSpies.reconcileQuestionTimer).toHaveBeenCalledWith("block-publish-1");
        dispose();
    });

    it("resets waits to false when tool_use_id becomes falsy", async () => {
        // Start unread and attended so waits() is true
        readableMock.fitQuestion.mockReturnValue(false);
        setLastInputForTests(10_000);

        let timeout!: ReturnType<typeof useQuestionTimeout>;
        const env = setup({ id: "q-disappear" });

        const dispose = createRoot((d) => {
            timeout = useQuestionTimeout(env.state, env.answers, env.recommended);
            return d;
        });

        await flushMicrotasks();
        expect(timeout.waits()).toBe(true);

        // Set request to null: effect on tool_use_id sees !id and calls setWaits(false)
        env.setReq(null);
        await flushMicrotasks();

        expect(timeout.waits()).toBe(false);
        expect(timerSpies.endQuestionTimer).toHaveBeenCalledWith("test-timer-key", { publish: false });

        dispose();
    });
});
