// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { createRoot, createSignal } from "solid-js";
import { describe, expect, it, vi } from "vitest";
import type { AskUserQuestionRequest } from "../../../agent-model/types";
import { useQuestionAnswers } from "./question-panel-answers";
import type { QState } from "./question-panel-model";
import type { QuestionState } from "./question-panel-state";

function makeRequest(
    questions: Array<{ question: string; header: string; multiSelect?: boolean }> = [
        { question: "Choose one option:", header: "Choice" },
    ],
    tool_use_id = "tool-q1",
): AskUserQuestionRequest {
    return {
        type: "ask_user_question",
        tool_use_id,
        questions: questions.map((q) => ({
            question: q.question,
            header: q.header,
            multiSelect: q.multiSelect ?? false,
            options: [
                { label: "Option A", description: "First option" },
                { label: "Option B", description: "Second option" },
                { label: "Option C", description: "Third option" },
            ],
        })),
    };
}

function setupAnswers(initialRequest: AskUserQuestionRequest | null = null, onAnswer = vi.fn()) {
    let api!: ReturnType<typeof useQuestionAnswers>;
    let setReq!: (r: AskUserQuestionRequest | null) => void;
    let getReq!: () => AskUserQuestionRequest | null;
    let getSt!: () => QState[];
    let setSt!: (s: QState[] | ((prev: QState[]) => QState[])) => void;

    const dispose = createRoot((d) => {
        const [request, setRequest] = createSignal<AskUserQuestionRequest | null>(initialRequest);
        const [state, setState] = createSignal<QState[]>(
            initialRequest ? initialRequest.questions.map(() => ({ selected: [], other: "" })) : [],
        );
        setReq = setRequest;
        getReq = request;
        getSt = state;
        setSt = setState;

        const fakeState = {
            request,
            state,
            setState,
            props: { onAnswer },
        } as unknown as QuestionState;

        api = useQuestionAnswers(fakeState);
        return d;
    });

    return {
        ...api,
        request: getReq,
        setRequest: setReq,
        state: getSt,
        setState: setSt,
        onAnswer,
        dispose,
    };
}

describe("useQuestionAnswers", () => {
    describe("one choice (single-select)", () => {
        it("picking another replaces it; picking clears Other; typing Other clears choice; emptying Other does not bring choice back", () => {
            const h = setupAnswers(makeRequest([{ question: "Select one:", header: "Pick" }]));

            // Initially empty
            expect(h.state()[0]).toEqual({ selected: [], other: "" });

            // Pick first option
            h.toggleOption(0, "Option A", false);
            expect(h.state()[0]).toEqual({ selected: ["Option A"], other: "" });

            // A second click on the same choice keeps it
            h.toggleOption(0, "Option A", false);
            expect(h.state()[0]).toEqual({ selected: ["Option A"], other: "" });

            // Picking another replaces it
            h.toggleOption(0, "Option B", false);
            expect(h.state()[0]).toEqual({ selected: ["Option B"], other: "" });

            // A single space typed in "Other" already clears the choice
            h.setOther(0, " ", false);
            expect(h.state()[0]).toEqual({ selected: [], other: " " });

            // Typing "Other" clears the radio choice
            h.toggleOption(0, "Option A", false);
            h.setOther(0, "Custom text", false);
            expect(h.state()[0]).toEqual({ selected: [], other: "Custom text" });

            // "Other" is kept in state exactly as typed, spaces around it included
            h.setOther(0, "  padded single  ", false);
            expect(h.state()[0]).toEqual({ selected: [], other: "  padded single  " });

            // Picking an option clears any "Other" text
            h.toggleOption(0, "Option A", false);
            expect(h.state()[0]).toEqual({ selected: ["Option A"], other: "" });

            // Typing "Other" clears choice again
            h.setOther(0, "Another note", false);
            expect(h.state()[0]).toEqual({ selected: [], other: "Another note" });

            // Emptying "Other" does not bring the choice back
            h.setOther(0, "", false);
            expect(h.state()[0]).toEqual({ selected: [], other: "" });

            // Emptying "Other" when a choice is already selected does not clear the choice
            h.toggleOption(0, "Option B", false);
            expect(h.state()[0]).toEqual({ selected: ["Option B"], other: "" });
            h.setOther(0, "", false);
            expect(h.state()[0]).toEqual({ selected: ["Option B"], other: "" });

            h.dispose();
        });
    });

    describe("several choices (multi-select)", () => {
        it("second click takes one off, order is order of clicks, Other and choices stand together", () => {
            const h = setupAnswers(makeRequest([{ question: "Select several:", header: "Multi", multiSelect: true }]));

            // First click adds Option A
            h.toggleOption(0, "Option A", true);
            expect(h.state()[0]).toEqual({ selected: ["Option A"], other: "" });

            // Click Option C next: order is order of clicks
            h.toggleOption(0, "Option C", true);
            expect(h.state()[0]).toEqual({ selected: ["Option A", "Option C"], other: "" });

            // Click Option B next
            h.toggleOption(0, "Option B", true);
            expect(h.state()[0]).toEqual({ selected: ["Option A", "Option C", "Option B"], other: "" });

            // Second click on Option C takes it off
            h.toggleOption(0, "Option C", true);
            expect(h.state()[0]).toEqual({ selected: ["Option A", "Option B"], other: "" });

            // "Other" and choices stand together in multi-select, and Other is kept exactly as typed with spaces
            h.setOther(0, "  Custom addition  ", true);
            expect(h.state()[0]).toEqual({ selected: ["Option A", "Option B"], other: "  Custom addition  " });

            // Clicking another option preserves Other exactly
            h.toggleOption(0, "Option C", true);
            expect(h.state()[0]).toEqual({ selected: ["Option A", "Option B", "Option C"], other: "  Custom addition  " });

            h.dispose();
        });
    });

    describe("isolation across multiple questions", () => {
        it("the other questions on the panel are untouched by each change", () => {
            const h = setupAnswers(
                makeRequest([
                    { question: "Q0 single", header: "H0", multiSelect: false },
                    { question: "Q1 multi", header: "H1", multiSelect: true },
                    { question: "Q2 single", header: "H2", multiSelect: false },
                ]),
            );

            expect(h.state()).toEqual([
                { selected: [], other: "" },
                { selected: [], other: "" },
                { selected: [], other: "" },
            ]);

            // Mutate Q0
            h.toggleOption(0, "Option A", false);
            expect(h.state()[0]).toEqual({ selected: ["Option A"], other: "" });
            expect(h.state()[1]).toEqual({ selected: [], other: "" });
            expect(h.state()[2]).toEqual({ selected: [], other: "" });

            // Mutate Q1 choices and other
            h.toggleOption(1, "Option B", true);
            h.setOther(1, "Note 1", true);
            expect(h.state()[0]).toEqual({ selected: ["Option A"], other: "" });
            expect(h.state()[1]).toEqual({ selected: ["Option B"], other: "Note 1" });
            expect(h.state()[2]).toEqual({ selected: [], other: "" });

            // Mutate Q2 other
            h.setOther(2, "Note 2", false);
            expect(h.state()[0]).toEqual({ selected: ["Option A"], other: "" });
            expect(h.state()[1]).toEqual({ selected: ["Option B"], other: "Note 1" });
            expect(h.state()[2]).toEqual({ selected: [], other: "Note 2" });

            // Invalid index does not crash and leaves all questions untouched
            expect(() => h.toggleOption(99, "Option A", true)).not.toThrow();
            expect(() => h.toggleOption(99, "Option A", false)).not.toThrow();
            expect(() => h.toggleOption(-1, "Option A", true)).not.toThrow();
            expect(() => h.setOther(99, "Note", false)).not.toThrow();
            expect(() => h.setQ(99, { other: "Invalid" })).not.toThrow();
            expect(h.state()[0]).toEqual({ selected: ["Option A"], other: "" });
            expect(h.state()[1]).toEqual({ selected: ["Option B"], other: "Note 1" });
            expect(h.state()[2]).toEqual({ selected: [], other: "Note 2" });

            h.dispose();
        });
    });

    describe("answered criteria and submit gating", () => {
        it("answered: a choice or non-blank Other; spaces alone do not count; submit gates on all answered", () => {
            const h = setupAnswers(
                makeRequest([
                    { question: "Q0", header: "H0" },
                    { question: "Q1", header: "H1" },
                ]),
            );

            // Initially neither answered
            expect(h.questionAnswered(0)).toBe(false);
            expect(h.questionAnswered(1)).toBe(false);
            expect(h.questionAnswered(99)).toBe(false);
            expect(h.allAnswered()).toBe(false);

            // Spaces alone do not count as answered
            h.setOther(0, "   ", false);
            expect(h.questionAnswered(0)).toBe(false);
            expect(h.allAnswered()).toBe(false);

            // Submit does nothing until every question is answered
            h.submit();
            expect(h.onAnswer).not.toHaveBeenCalled();

            // Q0 answered by non-blank other (even with leading/trailing spaces)
            h.setOther(0, "  valid other  ", false);
            expect(h.questionAnswered(0)).toBe(true);
            expect(h.questionAnswered(1)).toBe(false);
            expect(h.allAnswered()).toBe(false);

            h.submit();
            expect(h.onAnswer).not.toHaveBeenCalled();

            // Q1 answered by choice
            h.toggleOption(1, "Option B", false);
            expect(h.questionAnswered(1)).toBe(true);
            expect(h.allAnswered()).toBe(true);

            // Now submit works
            h.submit();
            expect(h.onAnswer).toHaveBeenCalledTimes(1);

            h.dispose();
        });

        it("not all answered when only the first or only the last question is answered", () => {
            const h = setupAnswers(
                makeRequest([
                    { question: "Q0", header: "H0" },
                    { question: "Q1", header: "H1" },
                    { question: "Q2", header: "H2" },
                ]),
            );

            // Only last question answered: not all answered
            h.toggleOption(2, "Option A", false);
            expect(h.questionAnswered(0)).toBe(false);
            expect(h.questionAnswered(1)).toBe(false);
            expect(h.questionAnswered(2)).toBe(true);
            expect(h.allAnswered()).toBe(false);
            h.submit();
            expect(h.onAnswer).not.toHaveBeenCalled();

            // Clear Q2, answer only Q0 (first question): not all answered
            h.setQ(2, { selected: [], other: "" });
            h.toggleOption(0, "Option A", false);
            expect(h.questionAnswered(0)).toBe(true);
            expect(h.questionAnswered(1)).toBe(false);
            expect(h.questionAnswered(2)).toBe(false);
            expect(h.allAnswered()).toBe(false);
            h.submit();
            expect(h.onAnswer).not.toHaveBeenCalled();

            h.dispose();
        });

        it("submit does nothing with no question open", () => {
            const h = setupAnswers(null);

            expect(h.allAnswered()).toBe(false);
            expect(h.questionAnswered(0)).toBe(false);

            h.submit();
            expect(h.onAnswer).not.toHaveBeenCalled();

            h.dispose();
        });
    });

    describe("exact outcome format", () => {
        it("sends answers, answer_text, answers_map keyed by question text (trimmed Other after the ticks, or in place of a single choice), tool_use_id", () => {
            const req = makeRequest(
                [
                    { question: "Which environment?", header: "Env", multiSelect: false },
                    { question: "Select features:", header: "Features", multiSelect: true },
                    { question: "Justification?", header: "Why", multiSelect: false },
                    { question: "Multi without other:", header: "MultiClean", multiSelect: true },
                    { question: "Multi one picked:", header: "MultiOne", multiSelect: true },
                    { question: "Multi only other:", header: "MultiOther", multiSelect: true },
                ],
                "tool-call-7788",
            );
            const h = setupAnswers(req);

            // Q0: single choice picked
            h.toggleOption(0, "Staging", false);

            // Q1: multi choice picked + other typed
            h.toggleOption(1, "Metrics", true);
            h.toggleOption(1, "Tracing", true);
            h.setOther(1, "  Custom log sink  ", true);

            // Q2: single choice with only other typed (with whitespace to trim)
            h.setOther(2, "  Emergency rollback  ", false);

            // Q3: multi choices with no other
            h.toggleOption(3, "Option A", true);
            h.toggleOption(3, "Option B", true);

            // Q4: several choices allowed (multiSelect: true), only ONE picked, no other:
            // answers_map must hold a list with one label, not a bare label string
            h.toggleOption(4, "SinglePick", true);

            // Q5: several choices allowed, none picked, only other typed: a list too
            h.setOther(5, "  Neither  ", true);

            expect(h.allAnswered()).toBe(true);
            h.submit();

            expect(h.onAnswer).toHaveBeenCalledTimes(1);
            const outcome = h.onAnswer.mock.calls[0][0];

            expect(outcome.tool_use_id).toBe("tool-call-7788");

            // answers array
            expect(outcome.answers).toEqual([
                { header: "Env", selected: ["Staging"] },
                { header: "Features", selected: ["Metrics", "Tracing"], other: "Custom log sink" },
                { header: "Why", selected: [], other: "Emergency rollback" },
                { header: "MultiClean", selected: ["Option A", "Option B"] },
                { header: "MultiOne", selected: ["SinglePick"] },
                { header: "MultiOther", selected: [], other: "Neither" },
            ]);

            // answer_text: exact words and line breaks
            const expectedText = [
                "Env: Staging",
                "Features: Metrics, Tracing, Other: Custom log sink",
                "Why: Other: Emergency rollback",
                "MultiClean: Option A, Option B",
                "MultiOne: SinglePick",
                "MultiOther: Other: Neither",
            ].join("\n");
            expect(outcome.answer_text).toBe(expectedText);

            // answers_map keyed by question's text (not header)
            expect(outcome.answers_map).toEqual({
                "Which environment?": "Staging",
                "Select features:": ["Metrics", "Tracing", "Custom log sink"], // multiSelect: the ticks, then trimmed Other
                "Justification?": "Emergency rollback", // trimmed Other wins
                "Multi without other:": ["Option A", "Option B"], // multiSelect array
                "Multi one picked:": ["SinglePick"], // list with one label, NOT a bare label string
                "Multi only other:": ["Neither"], // list with the text alone
            });

            h.dispose();
        });
    });

    describe("autoFilledCount and autoTimeoutMs", () => {
        it("manual submit: submit() with no arguments gives autoFilledCount 0 and autoTimeoutMs is omitted", () => {
            const h = setupAnswers(makeRequest([{ question: "Q?", header: "H" }]));
            h.toggleOption(0, "Option A", false);

            // Call submit() with no arguments
            h.submit();
            expect(h.onAnswer).toHaveBeenCalledTimes(1);
            const outcome = h.onAnswer.mock.calls[0][0];

            expect(outcome.autoFilledCount).toBe(0);
            expect(outcome).not.toHaveProperty("autoTimeoutMs");
            expect(outcome.autoTimeoutMs).toBeUndefined();

            // Also explicitly with (0, 30_000)
            h.submit(0, 30_000);
            expect(h.onAnswer).toHaveBeenCalledTimes(2);
            const outcome2 = h.onAnswer.mock.calls[1][0];
            expect(outcome2.autoFilledCount).toBe(0);
            expect(outcome2).not.toHaveProperty("autoTimeoutMs");

            h.dispose();
        });

        it("timeout submit: passes both autoFilledCount and autoTimeoutMs when timed out; count of 2 or more passed as is", () => {
            const h = setupAnswers(makeRequest([{ question: "Q?", header: "H" }]));
            h.toggleOption(0, "Option A", false);

            h.submit(1, 45_000);
            expect(h.onAnswer).toHaveBeenCalledTimes(1);
            expect(h.onAnswer.mock.calls[0][0].autoFilledCount).toBe(1);
            expect(h.onAnswer.mock.calls[0][0].autoTimeoutMs).toBe(45_000);

            // Count of 2 or more is passed on as it is
            h.submit(2, 30_000);
            expect(h.onAnswer).toHaveBeenCalledTimes(2);
            expect(h.onAnswer.mock.calls[1][0].autoFilledCount).toBe(2);
            expect(h.onAnswer.mock.calls[1][0].autoTimeoutMs).toBe(30_000);

            h.submit(5, 60_000);
            expect(h.onAnswer).toHaveBeenCalledTimes(3);
            expect(h.onAnswer.mock.calls[2][0].autoFilledCount).toBe(5);
            expect(h.onAnswer.mock.calls[2][0].autoTimeoutMs).toBe(60_000);

            h.dispose();
        });

        it("timeout submit without autoTimeoutMs omits property", () => {
            const h = setupAnswers(makeRequest([{ question: "Q?", header: "H" }]));
            h.toggleOption(0, "Option A", false);

            h.submit(1, undefined);
            expect(h.onAnswer).toHaveBeenCalledTimes(1);
            const outcome = h.onAnswer.mock.calls[0][0];

            expect(outcome.autoFilledCount).toBe(1);
            expect(outcome).not.toHaveProperty("autoTimeoutMs");

            h.dispose();
        });
    });

    describe("question resets", () => {
        it("a new question starts empty, with one entry per question", () => {
            const q1 = makeRequest(
                [
                    { question: "Q1", header: "H1" },
                    { question: "Q2", header: "H2" },
                ],
                "tool-id-1",
            );
            const h = setupAnswers(q1);

            // User makes selections
            h.toggleOption(0, "Option A", false);
            h.setOther(1, "Existing note", false);
            expect(h.state()[0].selected).toEqual(["Option A"]);
            expect(h.state()[1].other).toBe("Existing note");

            // A new question arrives with 3 questions and a different tool_use_id
            const q2 = makeRequest(
                [
                    { question: "New Q0", header: "NH0" },
                    { question: "New Q1", header: "NH1" },
                    { question: "New Q2", header: "NH2" },
                ],
                "tool-id-2",
            );
            h.setRequest(q2);

            // Effect should reset working state to 3 empty entries
            expect(h.state()).toHaveLength(3);
            expect(h.state()).toEqual([
                { selected: [], other: "" },
                { selected: [], other: "" },
                { selected: [], other: "" },
            ]);

            // And clearing request empties state
            h.setRequest(null);
            expect(h.state()).toEqual([]);

            h.dispose();
        });
    });
});
