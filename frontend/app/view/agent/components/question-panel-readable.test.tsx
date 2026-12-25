// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** The automatic pick runs only while the question can be read. What "can be read" means is measured in a real
 *  browser (question-panel-readable.layout.test.ts); here it is faked. */

import { cleanup, render } from "@solidjs/testing-library";
import { createSignal } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { resetQuestionTimersForTests } from "@/app/store/question-timer";
import type { ToolNode } from "../../../agent-model/types";

const see = vi.hoisted(() => ({ readable: true }));
vi.mock("./question-panel-readable", () => ({ questionReadable: () => see.readable }));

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

const mount = () => {
    const onAnswer = vi.fn();
    const [pending] = createSignal<ToolNode[]>([question()]);
    const { container } = render(() => <AgentQuestionPanel pending={pending} onAnswer={onAnswer} onCancel={vi.fn()} />);
    const countdown = () => container.querySelector(".agent-question-panel-countdown");
    return { onAnswer, countdown };
};

describe("the automatic pick and what can be read", () => {
    beforeEach(() => {
        vi.useFakeTimers();
        see.readable = true;
    });

    afterEach(() => {
        cleanup();
        resetQuestionTimersForTests();
        vi.useRealTimers();
    });

    it("shows no countdown and picks nothing while the question can't be read", async () => {
        see.readable = false;
        const m = mount();
        await vi.advanceTimersByTimeAsync(120_000);

        expect(m.onAnswer).not.toHaveBeenCalled();
        expect(m.countdown()).toBeNull();
    });

    it("starts a full countdown once it can be read", async () => {
        see.readable = false;
        const m = mount();
        await vi.advanceTimersByTimeAsync(60_000);

        see.readable = true;
        await vi.advanceTimersByTimeAsync(1_000);
        expect(m.countdown()).not.toBeNull();
        await vi.advanceTimersByTimeAsync(28_000);
        expect(m.onAnswer).not.toHaveBeenCalled();
        await vi.advanceTimersByTimeAsync(2_000);
        expect(m.onAnswer).toHaveBeenCalledTimes(1);
    });

    it("asks once more at zero, and picks nothing it can no longer show", async () => {
        const m = mount();
        await vi.advanceTimersByTimeAsync(20_000);
        see.readable = false; // the pane was squeezed, and nothing has told the panel yet
        await vi.advanceTimersByTimeAsync(60_000);

        expect(m.onAnswer).not.toHaveBeenCalled();
        expect(m.countdown()).toBeNull();
    });
});
