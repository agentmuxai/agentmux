// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** The automatic pick waits only while the question can't be read and someone is here to scroll to it. What "can be
 *  read" means is measured in a real browser (question-panel-readable.layout.test.ts); here it is faked. */

import { cleanup, render } from "@solidjs/testing-library";
import { createSignal } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { setLastInputForTests } from "@/app/store/last-input";
import { resetQuestionTimersForTests } from "@/app/store/question-timer";
import type { ToolNode } from "../../../agent-model/types";

const see = vi.hoisted(() => ({ readable: true }));
vi.mock("./question-panel-readable", () => ({ fitQuestion: () => see.readable }));

import { AgentQuestionPanel } from "./AgentQuestionPanel";

const question = (): ToolNode => ({
    type: "tool",
    id: "q1",
    tool: "Other",
    params: {},
    status: "awaiting_answer",
    collapsed: false,
    summary: "❓ Waiting for your answer",
    question: {
        type: "ask_user_question",
        tool_use_id: "q1",
        questions: [{ question: "Pick a color", header: "Test", multiSelect: false, options: [{ label: "Red" }, { label: "Blue" }] }],
    },
});

const mount = (mayAutoAnswer?: () => boolean) => {
    const onAnswer = vi.fn();
    const [pending] = createSignal<ToolNode[]>([question()]);
    const { container } = render(() => (
        <AgentQuestionPanel pending={pending} onAnswer={onAnswer} onCancel={vi.fn()} mayAutoAnswer={mayAutoAnswer} />
    ));
    const countdown = () => container.querySelector(".agent-question-panel-countdown");
    const why = () => container.querySelector(".agent-question-panel-waits")?.textContent ?? null;
    const scroll = () => container.querySelector(".agent-question-panel")?.dispatchEvent(new Event("scroll"));
    return { onAnswer, countdown, why, scroll };
};

const WHY = "Scroll to read the question; the recommended answer waits.";
/** The person last used this window now, or too long ago to count. */
const here = () => setLastInputForTests(0);
const gone = () => setLastInputForTests(10 * 60_000);

describe("the automatic pick and what can be read", () => {
    beforeEach(() => {
        vi.useFakeTimers();
        see.readable = true;
        here();
    });

    afterEach(() => {
        cleanup();
        resetQuestionTimersForTests();
        vi.useRealTimers();
    });

    it("waits, and says why, while someone here can't read the question", async () => {
        see.readable = false;
        const m = mount();
        await vi.advanceTimersByTimeAsync(90_000);

        expect(m.onAnswer).not.toHaveBeenCalled();
        expect(m.countdown()).toBeNull();
        expect(m.why()).toBe(WHY);
    });

    it("picks on time when nobody is here to read it", async () => {
        see.readable = false;
        gone();
        const m = mount();
        await vi.advanceTimersByTimeAsync(1_000);

        expect(m.why()).toBeNull();
        expect(m.countdown()).not.toBeNull();
        await vi.advanceTimersByTimeAsync(30_000);
        expect(m.onAnswer).toHaveBeenCalledTimes(1);
    });

    it("goes ahead once the person who was here has left the window alone for two minutes", async () => {
        see.readable = false;
        const m = mount();
        await vi.advanceTimersByTimeAsync(119_000);
        expect(m.countdown()).toBeNull();

        await vi.advanceTimersByTimeAsync(2_000);
        expect(m.countdown()).not.toBeNull();
        await vi.advanceTimersByTimeAsync(30_000);
        expect(m.onAnswer).toHaveBeenCalledTimes(1);
    });

    it("stops counting down when someone comes back to a question they can't read", async () => {
        see.readable = false;
        gone();
        const m = mount();
        await vi.advanceTimersByTimeAsync(10_000);

        here();
        await vi.advanceTimersByTimeAsync(60_000);
        expect(m.onAnswer).not.toHaveBeenCalled();
        expect(m.why()).toBe(WHY);
    });

    it("starts a full countdown once it can be read", async () => {
        see.readable = false;
        const m = mount();
        await vi.advanceTimersByTimeAsync(60_000);

        see.readable = true;
        await vi.advanceTimersByTimeAsync(1_000);
        expect(m.why()).toBeNull();
        expect(m.countdown()).not.toBeNull();
        await vi.advanceTimersByTimeAsync(28_000);
        expect(m.onAnswer).not.toHaveBeenCalled();
        await vi.advanceTimersByTimeAsync(2_000);
        expect(m.onAnswer).toHaveBeenCalledTimes(1);
    });

    it("picks nothing at zero that it can no longer show someone here", async () => {
        const m = mount();
        await vi.advanceTimersByTimeAsync(20_000);
        here();
        see.readable = false; // the pane was squeezed
        await vi.advanceTimersByTimeAsync(60_000);

        expect(m.onAnswer).not.toHaveBeenCalled();
        expect(m.countdown()).toBeNull();
    });

    /** Keeps the person here for `minutes`, scrolling the card as they go. */
    const stayFor = async (m: ReturnType<typeof mount>, minutes: number) => {
        for (let i = 0; i < minutes * 6; i++) {
            here();
            m.scroll();
            await vi.advanceTimersByTimeAsync(10_000);
        }
    };

    it("waits five minutes at most, then counts down as usual and picks what still can't be read", async () => {
        see.readable = false;
        const m = mount();
        await stayFor(m, 4.5);
        expect(m.why()).toBe(WHY);
        expect(m.countdown()).toBeNull();

        await stayFor(m, 0.5);
        here();
        await vi.advanceTimersByTimeAsync(1_000);
        expect(m.why()).toBeNull();
        expect(m.countdown()).not.toBeNull();
        expect(m.onAnswer).not.toHaveBeenCalled();
        await vi.advanceTimersByTimeAsync(30_000);
        expect(m.onAnswer).toHaveBeenCalledTimes(1);
    });

    it("counts the five minutes once per question, over every wait and however often the card is scrolled", async () => {
        see.readable = false;
        const m = mount();
        await stayFor(m, 3);

        see.readable = true; // it can be read for a while, and the countdown runs
        await vi.advanceTimersByTimeAsync(10_000);
        expect(m.countdown()).not.toBeNull();

        see.readable = false;
        await stayFor(m, 1.5);
        expect(m.why()).toBe(WHY);

        await stayFor(m, 0.5);
        here();
        await vi.advanceTimersByTimeAsync(1_000);
        expect(m.why()).toBeNull();
        expect(m.countdown()).not.toBeNull();
    });

    it("says nothing about waiting on a question that is never answered for the person", async () => {
        see.readable = false;
        const m = mount(() => false);
        await vi.advanceTimersByTimeAsync(5_000);

        expect(m.why()).toBeNull();
        expect(m.countdown()).toBeNull();
    });
});
